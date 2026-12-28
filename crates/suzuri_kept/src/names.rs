//! A note keeps its home. Only the name on the door changes. The number tells
//! a page whether another window has already reported a later change.

use crate::store::{Kept, OF_NOTE, Store, hash, names_in, write_flushed};
use crate::{questions::QUESTIONS, unread::UNREAD};
use anyhow::{Context as _, Result};
use fs::{FileLock, FileLockKind, Fs};
use futures::lock::MutexGuard;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Home {
    #[serde(skip)]
    pub folder: String,
    pub name: PathBuf,
    number: u64,
    pub displaced: bool,
}

impl Home {
    fn first(name: &Path) -> Self {
        let stem = name.file_stem().unwrap_or_default().to_string_lossy();
        let stem = stem.chars().take(60).collect::<String>();
        let id = hash(name.as_os_str().as_encoded_bytes());
        Self {
            folder: format!("{stem} {id}"),
            name: name.into(),
            ..Self::default()
        }
    }

    pub fn hash(&self) -> &str {
        self.folder.rsplit(' ').next().unwrap_or_default()
    }

    pub(crate) fn record(&self) -> Result<Vec<u8>> {
        // Preview c looks for versions in the folder derived from this path.
        if *self == Self::first(&self.name) {
            return Ok(self.name.as_os_str().as_encoded_bytes().to_vec());
        }
        Ok(serde_json::to_vec(self)?)
    }

    async fn write(&self, fs: &dyn Fs, store: &Store) -> Result<()> {
        let folder = store.folder_of(self);
        fs.create_private_dir(&folder).await?;
        write_flushed(fs, &folder.join(OF_NOTE), &self.record()?, true).await
    }
}

impl Store {
    pub(crate) async fn naming(&self, fs: &dyn Fs) -> Result<(FileLock, MutexGuard<'_, ()>)> {
        fs.create_private_dir(&self.folder).await?;
        // A waiting save in this program wakes on release. The file lock alone retries on a timer.
        let turn = self.naming.lock().await;
        let lock = fs
            .lock_file(&self.folder.join(".naming"), FileLockKind::Exclusive)
            .await?;
        Ok((lock, turn))
    }

    pub(crate) async fn read_home(&self, fs: &dyn Fs, folder: String) -> Home {
        let path = self.folder.join(&folder).join(OF_NOTE);
        let bytes = fs.load_bytes(&path).await.unwrap_or_default();
        let mut home = serde_json::from_slice::<Home>(&bytes).unwrap_or_default();
        // Preview c stored the absolute path alone.
        let name = Path::new(std::str::from_utf8(&bytes).unwrap_or_default());
        if name.is_absolute() && folder.starts_with(&Home::first(name).folder) {
            home.name = name.into();
        }
        if !home.name.is_absolute() || home.number == u64::MAX {
            home.name.clear();
            home.displaced = true;
        }
        home.folder = folder;
        home
    }

    pub(crate) async fn all_homes(&self, fs: &dyn Fs) -> Result<Vec<Home>> {
        let mut homes = Vec::new();
        for folder in names_in(fs, &self.folder).await? {
            // While the first record is being written the folder can contain only its temporary file.
            let path = self.folder.join(&folder);
            let belongs = |name: &String| fs::label_beside(name) != Some("new");
            if folder.contains(' ')
                && (fs.is_file(&path.join(OF_NOTE)).await
                    || names_in(fs, &path).await?.iter().any(belongs))
            {
                homes.push(self.read_home(fs, folder).await);
            }
        }
        Ok(homes)
    }

    pub(crate) async fn homes(&self, fs: &dyn Fs, note: &Path) -> Result<Vec<Home>> {
        if let Some(homes) = &self.homes {
            return Ok(homes.clone());
        }
        Ok(Self::at(&self.all_homes(fs).await?, note))
    }

    pub(crate) fn at(all: &[Home], note: &Path) -> Vec<Home> {
        let mut first = Home::first(note);
        let base = first.folder.clone();
        for n in 1.. {
            if !all.iter().any(|h| h.folder == first.folder) {
                break;
            }
            let id = hash(format!("{base} {n}").as_bytes());
            first.folder = format!("{base} {id}");
        }
        let mut homes = all
            .iter()
            .filter(|h| {
                h.name == note || h.name.as_os_str().is_empty() && h.folder.starts_with(&base)
            })
            .cloned()
            .collect::<Vec<_>>();
        homes.sort_by_key(|h| (h.displaced, std::cmp::Reverse(h.number)));
        if homes.first().is_none_or(|h| h.displaced) {
            homes.insert(0, first);
        }
        homes
    }

    pub(crate) async fn home(&self, fs: &dyn Fs, note: &Path) -> Result<Home> {
        Ok(self.homes(fs, note).await?.remove(0))
    }

    pub async fn note_of(&self, fs: &dyn Fs, path: &Path) -> Result<PathBuf> {
        let folder = path
            .parent()
            .and_then(Path::file_name)
            .context("missing folder")?;
        let folder = folder.to_string_lossy().into_owned();
        let home = self.read_home(fs, folder).await;
        anyhow::ensure!(!home.name.as_os_str().is_empty(), "damaged name");
        Ok(home.name)
    }

    pub(crate) async fn identify(&self, fs: &dyn Fs, home: &Home, note: &Path) -> Result<()> {
        if let Some(file) = fs.metadata(note).await? {
            fs.atomic_write(self.seen_path(home, "inode"), file.inode.to_string())
                .await?;
        }
        Ok(())
    }

    /// A sync can replace the file. Only suspect a different note when the old
    /// file itself survives under another note name, with the text we last saw.
    async fn moved_away(&self, fs: &dyn Fs, home: &Home) -> Result<bool> {
        let name = &home.name;
        let inode = self.seen(fs, home, "inode").await?.unwrap_or_default();
        let id = inode.parse::<u64>().unwrap_or_default();
        if id == 0 || fs.metadata(name).await?.is_none_or(|m| m.inode == id) {
            return Ok(false);
        }
        let folder = name.parent().context("missing folder")?;
        for file in names_in(fs, folder).await? {
            let path = name.with_file_name(file);
            if crate::is_note(&path)
                && fs.metadata(&path).await?.is_some_and(|m| m.inode == id)
                && let Some(old) = self.seen(fs, home, "file").await?
                && crate::save::text_in(fs, &path).await.as_ref() == Some(&old)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) async fn on_open(&self, fs: &dyn Fs, note: &Path) -> Result<Vec<Home>> {
        if fs.is_file(note).await && self.moved_away(fs, &self.home(fs, note).await?).await? {
            self.bind(fs, None, note, true).await?;
        }
        self.homes(fs, note).await
    }

    pub(crate) async fn known(&self, fs: &dyn Fs, home: &Home) -> bool {
        let mut known = fs.is_dir(&self.folder_of(home)).await;
        for kind in ["file", "asked", "own", UNREAD, QUESTIONS] {
            known = known || fs.is_file(&self.seen_path(home, kind)).await;
        }
        known
    }

    /// Read all sources under the naming lock before rebinding any destination.
    pub(crate) async fn bind(
        &self,
        fs: &dyn Fs,
        from: Option<&Home>,
        name: &Path,
        displace: bool,
    ) -> Result<Vec<Kept>> {
        let mut left = self.home(fs, name).await?;
        // Another writer may have taken either name since the folder was read.
        let target = (displace && self.homes.is_some()).then_some(&left);
        for home in from.into_iter().chain(target) {
            if (home.number > 0 || fs.is_file(&self.folder_of(home).join(OF_NOTE)).await)
                && self.read_home(fs, home.folder.clone()).await != *home
            {
                return Ok(Vec::new());
            }
        }
        if from.is_none() && fs.is_file(name).await && !self.moved_away(fs, &left).await? {
            return Ok(Vec::new());
        }
        if from.is_some_and(|home| home.folder == left.folder) {
            return Ok(Vec::new());
        }
        let mut kept = Vec::new();
        if displace && self.known(fs, &left).await {
            // A save can be faster than the news of the name. What the file has did not go.
            let now = crate::save::text_in(fs, name).await.unwrap_or_default();
            kept = self.keep_what_went(fs, name, &left, [&now, &now]).await?;
            left.displaced = true;
            left.write(fs, self).await?;
            for k in &mut kept {
                k.is_left = true;
            }
        }
        if let Some(from) = from {
            let mut home = from.clone();
            home.number += 1;
            home.name = name.into();
            home.displaced = false;
            home.write(fs, self).await?;
            self.identify(fs, &home, name).await.ok();
        }
        Ok(kept)
    }
}
