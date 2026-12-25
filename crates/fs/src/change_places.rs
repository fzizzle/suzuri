//! SUZURI: What it takes to give a file a new text without ever having half of one on the disk.
//!
//! The new text is written to a file beside it, and the two change places in one go. What was in
//! the file until that very moment can be looked at afterwards.

use crate::MTime;
use std::{
    io::{self, Read as _, Seek as _, SeekFrom, Write as _},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
};

const PREFIX: &str = ".~";
const SUFFIX: &str = ".suzuri.tmp";

/// A name for a file beside `path`, which nobody has yet. Obsidian passes over what begins with a
/// dot, and most sync programs over `.~` at the beginning or `.tmp` at the end. `label` is found
/// again by [`label_beside`].
pub fn path_beside(path: &Path, label: &str) -> PathBuf {
    static COUNT: AtomicU32 = AtomicU32::new(0);

    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let name = name.chars().take(40).collect::<String>();
    let process = std::process::id();
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    path.with_file_name(format!(
        "{PREFIX}{name}.{label}.{process:x}-{count:x}{SUFFIX}"
    ))
}

/// The label of a file that was made to change places with another one.
pub fn label_beside(name: &str) -> Option<&str> {
    let name = name.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
    let (name, _) = name.rsplit_once('.')?;
    let (_, label) = name.rsplit_once('.')?;
    Some(label)
}

/// The number of the program that made it.
pub fn process_beside(name: &str) -> Option<u32> {
    let name = name.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
    let (_, made) = name.rsplit_once('.')?;
    let (process, _) = made.split_once('-')?;
    u32::from_str_radix(process, 16).ok()
}

/// Removes the file again unless it is finished.
struct Unfinished<'a>(Option<&'a Path>);

impl Drop for Unfinished<'_> {
    fn drop(&mut self) {
        if let Some(path) = self.0
            && let Err(error) = std::fs::remove_file(path)
        {
            log::error!("could not remove {path:?}: {error}");
        }
    }
}

pub(crate) fn write_beside(
    path: &Path,
    like: Option<&Path>,
    content: &[u8],
) -> io::Result<Option<MTime>> {
    let like = match like {
        Some(like) => match Like::of(like)? {
            Some(like) => Some(like),
            None => return Ok(None),
        },
        None => None,
    };
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if like.is_some() {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = match options.open(path) {
        Ok(file) => file,
        Err(error) if like.is_none() || is_full(&error) => return Err(error),
        Err(error) => {
            log::info!("no file can be made beside {path:?}: {error}");
            return Ok(None);
        }
    };
    let mut unfinished = Unfinished(Some(path));
    if let Some(like) = &like
        && let Err(error) = like.pass_on_to(&file)
    {
        if is_full(&error) {
            return Err(error);
        }
        log::info!("{path:?} cannot be made like the file beside it: {error}");
        return Ok(None);
    }
    file.write_all(content)?;
    #[cfg(target_os = "macos")]
    if let Some(like) = &like {
        use std::os::macos::fs::FileTimesExt as _;
        if let Ok(created) = like.metadata.created() {
            file.set_times(std::fs::FileTimes::new().set_created(created))?;
        }
    }
    file.sync_all()?;
    let mtime = file.metadata()?.modified()?;
    unfinished.0 = None;
    Ok(Some(MTime(mtime)))
}

fn is_full(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded
    )
}

/// A file whose rights and extended attributes another one is to have.
#[cfg(any(target_os = "linux", target_os = "macos"))]
struct Like {
    file: std::fs::File,
    metadata: std::fs::Metadata,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl Like {
    /// None if a file with the same content would not be the same: it has another name as well,
    /// under which the old text would stay.
    fn of(path: &Path) -> io::Result<Option<Self>> {
        use std::os::unix::fs::MetadataExt as _;

        let file = std::fs::File::open(path)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(io::Error::other("this is not a file"));
        }
        // The folder decides who may change its files' places. The file decides who may write.
        rustix::fs::access(path, rustix::fs::Access::WRITE_OK)?;
        #[cfg(target_os = "macos")]
        {
            use std::os::macos::fs::MetadataExt as _;
            if metadata.st_flags() & (libc::UF_IMMUTABLE | libc::SF_IMMUTABLE) != 0 {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
        }
        Ok((metadata.nlink() == 1).then_some(Self { file, metadata }))
    }

    fn pass_on_to(&self, file: &std::fs::File) -> io::Result<()> {
        use std::os::unix::fs::MetadataExt as _;

        let (theirs, own) = (&self.metadata, file.metadata()?);
        if (theirs.uid(), theirs.gid()) != (own.uid(), own.gid()) {
            std::os::unix::fs::fchown(file, Some(theirs.uid()), Some(theirs.gid()))?;
        }
        file.set_permissions(theirs.permissions())?;
        self.pass_on_attributes_to(file)
    }

    #[cfg(target_os = "linux")]
    fn pass_on_attributes_to(&self, file: &std::fs::File) -> io::Result<()> {
        use rustix::fs::{XattrFlags, fgetxattr, fgetxattr_query, flistxattr, flistxattr_query};

        let mut names = match flistxattr_query(&self.file) {
            Ok(length) => vec![0; length],
            Err(rustix::io::Errno::NOTSUP) => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        let length = flistxattr(&self.file, &mut names[..])?;
        for name in names[..length]
            .split(|byte| *byte == 0)
            .filter(|name| !name.is_empty())
        {
            let passed_on = fgetxattr_query(&self.file, name).and_then(|length| {
                let mut value = vec![0; length];
                let length = fgetxattr(&self.file, name, &mut value[..])?;
                rustix::fs::fsetxattr(file, name, &value[..length], XattrFlags::empty())
            });
            // The system sees to these by itself, and lets nobody else.
            let is_of_the_system = name.starts_with(b"security.") || name.starts_with(b"trusted.");
            if let Err(error) = passed_on
                && !is_of_the_system
            {
                return Err(error.into());
            }
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    fn pass_on_attributes_to(&self, file: &std::fs::File) -> io::Result<()> {
        use std::os::fd::AsRawFd as _;

        // SAFETY: Both files are open, and no state is asked for.
        let result = unsafe {
            libc::fcopyfile(
                self.file.as_raw_fd(),
                file.as_raw_fd(),
                std::ptr::null_mut(),
                libc::COPYFILE_ACL | libc::COPYFILE_XATTR,
            )
        };
        if result == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

/// Elsewhere two files cannot change places.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
struct Like;

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
impl Like {
    fn of(_: &Path) -> io::Result<Option<Self>> {
        Ok(None)
    }

    fn pass_on_to(&self, _: &std::fs::File) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) fn change_places(one: &Path, other: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};

    Ok(renameat_with(CWD, one, CWD, other, RenameFlags::EXCHANGE)?)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(crate) fn change_places(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// The end of a longer text is written first, as the disk can be full: then the file is still what
/// it was.
pub(crate) fn overwrite(path: &Path, content: &[u8]) -> io::Result<MTime> {
    let mut file = std::fs::OpenOptions::new().write(true).open(path)?;
    let old_length = file.metadata()?.len();
    let (start, end) = content.split_at(content.len().min(old_length as usize));
    if !end.is_empty() {
        file.seek(SeekFrom::Start(old_length))?;
        if let Err(error) = file.write_all(end).and_then(|()| file.sync_all()) {
            file.set_len(old_length)?;
            return Err(error);
        }
        file.rewind()?;
    }
    file.write_all(start)?;
    file.set_len(content.len() as u64)?;
    file.sync_all()?;
    Ok(MTime(file.metadata()?.modified()?))
}

/// The system gives this out only if no other program has the file open, not even to read it. Until
/// the file is closed, whoever opens it has to wait.
#[cfg(target_os = "linux")]
fn lease(file: &std::fs::File) -> io::Result<()> {
    use std::os::fd::AsRawFd as _;

    const F_SETSIG: libc::c_int = 10;
    // The signal that somebody waits. By itself it would end the program, and this one does nothing.
    for (command, value) in [
        (F_SETSIG, libc::SIGURG),
        (libc::F_SETLEASE, libc::F_WRLCK as libc::c_int),
    ] {
        // SAFETY: The file is open, and both take a number.
        if unsafe { libc::fcntl(file.as_raw_fd(), command, value) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// The text is written from its beginning into the empty file, so that half of it can be told from
/// anything else.
#[cfg(target_os = "linux")]
pub(crate) fn write_again(
    path: &Path,
    written_at: MTime,
    content: &[u8],
    mtime: MTime,
) -> io::Result<bool> {
    let mut file = std::fs::OpenOptions::new().write(true).open(path)?;
    lease(&file)?;
    if file.metadata()?.modified()? != written_at.0 {
        return Err(io::Error::other("another program has written into it"));
    }
    // Without this a power failure could undo the change of places and leave half a text there.
    let folder = path.parent().ok_or(io::ErrorKind::NotFound)?;
    std::fs::File::open(folder)?.sync_all()?;
    file.set_len(0)?;
    file.write_all(content)?;
    file.set_modified(mtime.0)?;
    file.sync_all()?;
    Ok(true)
}

/// What is in a file and when it was written, both of the same moment.
pub(crate) fn read_with_mtime(path: &Path) -> io::Result<(Vec<u8>, MTime)> {
    let mut file = std::fs::File::open(path)?;
    let mut content = Vec::new();
    loop {
        let mtime = file.metadata()?.modified()?;
        content.clear();
        file.read_to_end(&mut content)?;
        if file.metadata()?.modified()? == mtime {
            return Ok((content, MTime(mtime)));
        }
        file.rewind()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_beside_another_is_known_by_its_name() {
        for name in ["note.md", "a.b.c.md", "no extension", &"é".repeat(120)] {
            let path = Path::new("/notes").join(name);
            let beside = path_beside(&path, "0a1b");
            assert_eq!(beside.parent(), path.parent());
            let beside_name = beside.file_name().unwrap().to_str().unwrap();
            assert!(beside_name.len() < 255);
            assert_eq!(label_beside(beside_name), Some("0a1b"));
            assert_eq!(process_beside(beside_name), Some(std::process::id()));
            assert_ne!(path_beside(&path, "0a1b"), beside);
        }
        for name in ["note.md", ".~note.md", ".~lock.note.md#", "~note.tmp"] {
            assert_eq!(label_beside(name), None);
        }
    }
}
