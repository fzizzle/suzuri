use super::{Record, on_page};
use anyhow::{Context as _, Result, bail, ensure};
use collections::HashMap;
use fs::Fs;
use same_file::Handle;
use std::{
    fs::{self as disk, File, TryLockError},
    io::{self, Read as _, Write as _},
    path::{Path, PathBuf},
};

/// Dropping the lock leaves the record for the next start. Only a completed operation retires it.
pub(crate) struct Journal {
    at: PathBuf,
    file: Handle,
}

impl Journal {
    fn open(at: &Path) -> io::Result<Handle> {
        if !disk::symlink_metadata(at)?.is_file() {
            return Err(io::Error::other("Expected a regular rename record"));
        }
        Handle::from_file(File::open(at)?)
    }

    fn check_owner(&self) -> Result<()> {
        ensure!(
            Self::open(&self.at)? == self.file,
            "The rename record changed"
        );
        Ok(())
    }

    pub(crate) fn retire(self) -> Result<()> {
        self.check_owner()?;
        disk::remove_file(&self.at)?;
        sync_folder(&self.at)
    }
}

fn sync_folder(at: &Path) -> Result<()> {
    #[cfg(unix)]
    File::open(at.parent().unwrap_or_else(|| Path::new(".")))?.sync_all()?;
    #[cfg(not(unix))]
    let _ = at;
    Ok(())
}

impl Record {
    pub(crate) fn keep(&self, at: &Path) -> Result<Journal> {
        let folder = at.parent().unwrap_or_else(|| Path::new("."));
        disk::create_dir_all(folder)?;
        // A private file from the first byte. Publish it only once it is locked and complete.
        let mut temp = tempfile::NamedTempFile::new_in(folder)?;
        temp.as_file().try_lock()?;
        temp.write_all(&serde_json::to_vec(self)?)?;
        #[cfg(test)]
        super::check_background("flushing the record");
        temp.as_file().sync_all()?;
        let file = temp.persist_noclobber(at).map_err(|error| error.error)?;
        sync_folder(at)?;
        Ok(Journal {
            at: at.to_owned(),
            file: Handle::from_file(file)?,
        })
    }
}

pub(crate) enum Recovery {
    Empty,
    Busy,
    Saved(PathBuf),
    Pending(Box<Record>, Journal),
}

#[derive(Default)]
pub(crate) struct Recovered {
    pub message: Option<String>,
    pub paths: Vec<PathBuf>,
    pub changed: HashMap<PathBuf, String>,
}

impl Recovery {
    pub(crate) fn read(at: &Path) -> Result<Self> {
        #[cfg(test)]
        super::check_background("reading the record");
        let file = match Journal::open(at) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::Empty),
            Err(error) => return Err(error.into()),
        };
        match file.as_file().try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Ok(Self::Busy),
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }
        let journal = Journal {
            at: at.to_owned(),
            file,
        };
        // The previous owner could have finished between opening and locking the file.
        journal.check_owner()?;
        let mut words = Vec::new();
        journal.file.as_file().read_to_end(&mut words)?;
        if let Ok(plan) = serde_json::from_slice(&words) {
            return Ok(Self::Pending(plan, journal));
        }
        // Keep even an unreadable record, without leaving it in the way of the next rename.
        let mut copy = tempfile::Builder::new()
            .prefix("unfinished-rename-")
            .suffix(".json")
            .tempfile_in(at.parent().context("No folder for the rename record")?)?;
        copy.write_all(&words)?;
        copy.as_file().sync_all()?;
        let (_, saved) = copy.keep()?;
        sync_folder(&saved)?;
        journal.retire()?;
        Ok(Self::Saved(saved))
    }

    pub(crate) async fn finish(self, fs: &dyn Fs) -> Result<Recovered> {
        let mut result = Recovered::default();
        result.message = match self {
            Self::Empty => None,
            Self::Busy => bail!("Please wait for another rename to finish, then try again."),
            Self::Saved(saved) => Some(format!(
                "An unfinished rename could not be read. Check the links by hand. The record was kept at “{}”.",
                saved.display()
            )),
            Self::Pending(plan, journal) => {
                // The old folder may already be gone from the listing before its children appear
                // under the new name. The record knows where each of those notes went.
                result.paths = vec![plan.from.clone(), plan.to.clone()];
                result.paths.extend(
                    plan.namesakes
                        .iter()
                        .filter(|path| {
                            path.starts_with(&plan.to)
                                && **path != plan.to
                                && suzuri_note_text::is_markdown(path)
                        })
                        .cloned(),
                );
                let said = plan
                    .finish_reporting(
                        fs,
                        |_, _| {},
                        |path, before| {
                            result.paths.push(path.to_owned());
                            result.changed.insert(path.to_owned(), on_page(before));
                        },
                    )
                    .await;
                if let Err(error) = journal.retire() {
                    let message = said.as_deref().unwrap_or("The earlier rename was checked.");
                    bail!("{message} Could not clear its record: {error}");
                }
                said
            }
        };
        Ok(result)
    }
}
