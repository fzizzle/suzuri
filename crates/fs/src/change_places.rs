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
    let process = std::process::id();
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    let tail = format!(".{label}.{process:x}-{count:x}{SUFFIX}");
    let room = 254usize.saturating_sub(PREFIX.len() + tail.len());
    let name = name.chars().take(40).collect::<String>();
    let name = &name[..name.floor_char_boundary(room)];
    path.with_file_name(format!("{PREFIX}{name}{tail}"))
}

/// The label of a file that was made to change places with another one.
pub fn label_beside(name: &str) -> Option<&str> {
    let name = name.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
    let (name, _) = name.rsplit_once('.')?;
    let (_, label) = name.rsplit_once('.')?;
    Some(label)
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

pub(crate) fn write_backup(path: &Path, content: &[u8]) -> io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    let mut unfinished = Unfinished(Some(path));
    file.try_lock()?;
    file.write_all(content)?;
    file.sync_all()?;
    #[cfg(unix)]
    {
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        rustix::fs::fsync(std::fs::File::open(parent)?)?;
    }
    unfinished.0 = None;
    Ok(file)
}

pub(crate) fn read_backup(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let mut file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Ok(None);
    }
    match file.try_lock_shared() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => return Ok(None),
        Err(std::fs::TryLockError::Error(error)) => {
            // A copy on a different disk can still be checked by its digest. Never remove it.
            if !matches!(
                error.kind(),
                io::ErrorKind::Unsupported | io::ErrorKind::ReadOnlyFilesystem
            ) {
                return Err(error);
            }
        }
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(Some(bytes))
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

pub(crate) fn overwrite(path: &Path, content: &[u8]) -> io::Result<MTime> {
    let file = std::fs::OpenOptions::new().write(true).open(path)?;
    let old_length = file.metadata()?.len();
    write_into(file, old_length, content)
}

/// Only while the file has `old`. It is read right before it is written, as on a disk where two
/// files cannot change places nothing can be looked at afterwards.
pub(crate) fn overwrite_if(path: &Path, old: &[u8], content: &[u8]) -> io::Result<Option<MTime>> {
    let mut options = std::fs::OpenOptions::new();
    let mut file = options.read(true).write(true).open(path)?;
    // Two names can have different backup folders and still write the same file.
    // Keep this handle locked through the comparison, truncation and flush.
    match file.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => return Ok(None),
        Err(std::fs::TryLockError::Error(error)) => return Err(error),
    }
    let mut there = Vec::with_capacity(old.len());
    file.read_to_end(&mut there)?;
    if there != old {
        return Ok(None);
    }
    file.rewind()?;
    write_into(file, old.len() as u64, content).map(Some)
}

/// The end of a longer text is written first, as the disk can be full: then the file is still what
/// it was.
fn write_into(mut file: std::fs::File, old_length: u64, content: &[u8]) -> io::Result<MTime> {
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
            assert_ne!(path_beside(&path, "0a1b"), beside);
        }
        let long = Path::new("/notes").join("𐀀".repeat(60));
        let label = format!("aside-{}", "1".repeat(84));
        let beside = path_beside(&long, &label);
        let name = beside.file_name().unwrap().to_str().unwrap();
        assert!(name.len() < 255);
        assert_eq!(label_beside(name), Some(label.as_str()));
        for name in ["note.md", ".~note.md", ".~lock.note.md#", "~note.tmp"] {
            assert_eq!(label_beside(name), None);
        }
    }
}
