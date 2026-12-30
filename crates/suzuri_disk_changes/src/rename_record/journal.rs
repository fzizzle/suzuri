use super::Record;
use anyhow::{Result, ensure};
use same_file::Handle;
use std::{
    fs::{self, File, TryLockError},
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
        if !fs::symlink_metadata(at)?.is_file() {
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
        fs::remove_file(self.at)?;
        Ok(())
    }
}

impl Record {
    pub(crate) fn keep(&self, at: &Path) -> Result<Journal> {
        let folder = at.parent().unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(folder)?;
        // A private file from the first byte. Publish it only once it is locked and complete.
        let mut temp = tempfile::NamedTempFile::new_in(folder)?;
        temp.as_file().try_lock()?;
        temp.write_all(&serde_json::to_vec(self)?)?;
        #[cfg(test)]
        super::check_background("flushing the record");
        temp.as_file().sync_all()?;
        let file = temp.persist_noclobber(at).map_err(|error| error.error)?;
        Ok(Journal {
            at: at.to_owned(),
            file: Handle::from_file(file)?,
        })
    }

    pub(crate) fn read(at: &Path) -> Result<Option<(Self, Journal)>> {
        #[cfg(test)]
        super::check_background("reading the record");
        let file = match Journal::open(at) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        match file.as_file().try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Ok(None),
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
        Ok(Some((serde_json::from_slice(&words)?, journal)))
    }
}
