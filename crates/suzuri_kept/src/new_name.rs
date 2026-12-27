//! A note gets another name, and all that is kept and noted down about it goes along.
//!
//! The store hears of it a moment later. By then a page can have been saved under the new name, and
//! have noted something down there. A note that had the name before can have left something too. So
//! nothing that is there already is written over.

use crate::{
    join,
    questions::{By, Noted, QUESTIONS},
    save::{text_in, where_it_leads},
    store::{Kept, OF_NOTE, Store, Why, names_in, remove},
};
use anyhow::Result;
use chrono::{DateTime, Local};
use fs::{Fs, RemoveOptions, RenameOptions};
use std::path::Path;

impl Store {
    /// The note has had the name `new` since `at`. Resolves to whether there were any versions.
    pub async fn note_moved(
        &self,
        fs: &dyn Fs,
        old: &Path,
        new: &Path,
        at: DateTime<Local>,
    ) -> Result<bool> {
        let file = where_it_leads(fs, new).await?;
        let last_saved = self.last_saved(&file).await;
        let last_saved = last_saved.lock().await;
        // Nobody writes down under the old name what was read there before.
        let _asking = self.asking.lock().await;
        let _change = self.changes.lock().await;
        let file = text_in(fs, &file).await;
        let file = file.filter(|file| !join::has_marks(file));

        let were_any = self.versions_moved(fs, old, new).await?;
        self.lines_moved(fs, old, new, "own").await?;
        self.lines_moved(fs, old, new, "unread").await?;
        if let Some(asked) = self.seen(fs, new, "asked").await?
            && self.seen(fs, old, "asked").await?.is_some()
        {
            // Nobody has decided about this one either.
            let (asked, why) = (asked.as_bytes(), Why::Replaced);
            self.keep_alone(fs, new, asked, None, why, true).await?;
        }
        self.seen_moved(fs, old, new, "asked").await?;
        let seen = self.seen(fs, new, "file").await?;
        if seen.is_some() && seen == file {
            remove(fs, &self.seen_path(old, "file")).await?;
        } else {
            self.seen_moved(fs, old, new, "file").await?;
        }
        // What a page has saved under the new name, nobody has told the list under the old one.
        let by = if last_saved.is_known() {
            By::Student
        } else {
            By::SomebodyElse
        };
        let before = self.noted(fs, old).await?;
        let mut noted = before.clone();
        let there = self.noted(fs, new).await?;
        let mut newer = there.clone();
        newer.forget_before(at);
        noted.take_in(newer, file, by, self.run);
        if noted != there {
            self.write_noted(fs, new, &noted, true).await?;
        }
        if before != Noted::default() {
            remove(fs, &self.seen_path(old, QUESTIONS)).await?;
        }
        Ok(were_any)
    }

    /// Where a version is after its note has moved.
    pub fn moved(&self, kept: &Kept, new: &Path) -> Kept {
        let name = kept.path.file_name().unwrap_or_default();
        Kept {
            note: new.to_path_buf(),
            path: self.folder_of(new).join(name),
        }
    }

    async fn versions_moved(&self, fs: &dyn Fs, old: &Path, new: &Path) -> Result<bool> {
        let versions = self.versions(fs, old).await?;
        if versions.is_empty() {
            return Ok(false);
        }
        let untold = self.untold(fs, old).await?;
        self.make_folder(fs, new).await?;
        for kept in &versions {
            let moved = self.moved(kept, new);
            // First, so that none is there that nobody is ever told of.
            if untold.contains(kept) {
                self.mark_untold(fs, &moved).await?;
            }
            fs.rename(&kept.path, &moved.path, Default::default())
                .await?;
            self.mark_told(fs, kept).await?;
        }
        let folder = self.folder_of(old);
        let left = names_in(fs, &folder).await?;
        // What is being written over at this moment stays until that is done.
        if left
            .iter()
            .all(|name| [OF_NOTE, ".reading", ".writing"].contains(&name.as_str()))
        {
            let options = RemoveOptions {
                recursive: true,
                ignore_if_not_exists: true,
            };
            fs.remove_dir(&folder, options).await?;
        }
        Ok(true)
    }

    async fn seen_moved(&self, fs: &dyn Fs, old: &Path, new: &Path, extension: &str) -> Result<()> {
        let path = self.seen_path(old, extension);
        if !fs.is_file(&path).await {
            return Ok(());
        }
        let options = RenameOptions {
            overwrite: true,
            ..Default::default()
        };
        fs.rename(&path, &self.seen_path(new, extension), options)
            .await
    }

    /// Of something that is noted down line by line, in any order.
    async fn lines_moved(
        &self,
        fs: &dyn Fs,
        old: &Path,
        new: &Path,
        extension: &str,
    ) -> Result<()> {
        let Some(older) = self.seen(fs, old, extension).await? else {
            return Ok(());
        };
        let newer = self.seen(fs, new, extension).await?.unwrap_or_default();
        let missing = older
            .lines()
            .filter(|line| !newer.lines().any(|newer| newer == *line));
        let all = newer.lines().chain(missing).collect::<Vec<_>>().join("\n");
        fs.atomic_write(self.seen_path(new, extension), all).await?;
        remove(fs, &self.seen_path(old, extension)).await
    }
}
