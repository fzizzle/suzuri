//! Which paragraphs of a note came from somewhere else and were not read yet, for the next start.

use std::{
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::Result;
use fs::Fs;

use crate::store::{Store, hash, remove};

pub(crate) const UNREAD: &str = "unread";

/// A paragraph that nobody has read yet. It is known by a hash of its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unread {
    paragraph: String,
    /// When it was written, to the second.
    pub written: SystemTime,
}

impl Unread {
    pub fn new(paragraph: &str, written: SystemTime) -> Self {
        Self {
            paragraph: hash(paragraph.as_bytes()),
            written,
        }
    }

    pub fn is(&self, paragraph: &str) -> bool {
        self.paragraph == hash(paragraph.as_bytes())
    }

    fn line(&self) -> String {
        let written = self.written.duration_since(UNIX_EPOCH);
        let seconds = written.unwrap_or_default().as_secs();
        format!("{seconds} {}", self.paragraph)
    }

    fn of_line(line: &str) -> Option<Self> {
        let (seconds, paragraph) = line.split_once(' ')?;
        Some(Self {
            paragraph: paragraph.to_string(),
            written: UNIX_EPOCH.checked_add(Duration::from_secs(seconds.parse().ok()?))?,
        })
    }
}

impl Store {
    pub async fn unread(&self, fs: &dyn Fs, note: &Path) -> Result<Vec<Unread>> {
        let home = self.home(fs, note).await?;
        let unread = self.seen(fs, &home, UNREAD).await?.unwrap_or_default();
        Ok(unread.lines().filter_map(Unread::of_line).collect())
    }

    pub async fn set_unread(&self, fs: &dyn Fs, note: &Path, unread: &[Unread]) -> Result<()> {
        let path = self.seen_path(&self.home(fs, note).await?, UNREAD);
        if unread.is_empty() {
            return remove(fs, &path).await;
        }
        self.make_folder_of_seen(fs).await?;
        let lines = unread.iter().map(Unread::line).collect::<Vec<_>>();
        fs.atomic_write(path, lines.join("\n")).await
    }
}
