//! Which name a note has now, and where all is that is kept and noted down about it.
//!
//! That is in the home of the note, which it never leaves. A new name changes the list of names,
//! which is written in one go, and nothing else on the disk. So it is never at two places, or half
//! at one of them, wherever the program ends.
//!
//! A sync program can put a file aside and lay another in its place a moment later. The page then
//! goes back to the old name. Until that can no longer happen ([`SOON`]) a new name counts already,
//! and is written down apart from the others. Page and store both ask here.
//!
//! Once a name is certain the folder of the home has it too. If the list cannot be read, it is made
//! again from the folders.

use crate::store::{Kept, OF_NOTE, SEEN_OF_A_NOTE, Store, hash, names_in, write_flushed};
use anyhow::{Context as _, Result};
use fs::{FileLock, FileLockKind, Fs};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;

const NAMES: &str = ".names";
pub(crate) const SOON: Duration = Duration::from_secs(2);

/// The name of a folder of kept versions: the first name of the note, and a hash, under which the
/// rest is noted down.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Home(String);

impl Home {
    /// Of a note of this name when `earlier` notes have gone on to another one.
    fn of(name: &str, earlier: usize) -> Self {
        let hash = match earlier {
            0 => hash(name.as_bytes()),
            _ => hash(format!("{name} {earlier}").as_bytes()),
        };
        let name = Path::new(name).file_stem().unwrap_or_default();
        let name = name.to_string_lossy().chars().take(60).collect::<String>();
        Self(format!("{name} {hash}"))
    }

    /// Of a kept version, by the path of its file.
    pub(crate) fn around(kept: &Path) -> Option<Self> {
        let folder = kept.parent()?.file_name()?;
        Some(Self(folder.to_string_lossy().into_owned()))
    }

    pub(crate) fn folder(&self) -> &str {
        &self.0
    }

    pub(crate) fn hash(&self) -> &str {
        self.0.rsplit(' ').next().unwrap_or_default()
    }
}

/// The list, as it is on the disk.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Names {
    /// Of a note that had another name: its own home, and then those that other notes left under
    /// this one.
    homes: BTreeMap<String, Vec<Home>>,
    /// Those of which it is not certain yet.
    renamed: Vec<Renamed>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Renamed {
    old: String,
    new: String,
    /// Those that go along. Empty until the list was read.
    homes: Vec<Home>,
}

/// One of this run of the program. It has the same name twice once the page has gone back, as the
/// page of another window may be about to.
#[derive(Clone, Debug)]
pub(crate) struct Renaming {
    /// Another one as soon as something changes about it.
    turn: Uuid,
    renamed: Renamed,
    /// Each window has a page of its own, and tells of it by itself.
    pages: Vec<u64>,
    /// No new file at the old name takes the page back any more.
    is_certain: bool,
}

fn name_of(note: &Path) -> String {
    note.to_string_lossy().into_owned()
}

impl Names {
    fn settled(&self, name: &str) -> Vec<Home> {
        if let Some(homes) = self.homes.get(name) {
            return homes.clone();
        }
        let is_free = |home: &Home| !self.homes.values().flatten().any(|other| other == home);
        let mut homes = (0..).map(|earlier| Home::of(name, earlier));
        homes.find(is_free).into_iter().collect()
    }

    fn homes_of(&self, name: &str) -> Vec<Home> {
        let mut renamed = self.renamed.iter().rev();
        match renamed.find(|renamed| renamed.new == name) {
            Some(renamed) => renamed.homes.clone(),
            None => self.settled(name),
        }
    }

    fn note_of(&self, home: &Home) -> Option<&str> {
        let mut renamed = self.renamed.iter().rev();
        if let Some(renamed) = renamed.find(|renamed| renamed.homes.contains(home)) {
            return Some(&renamed.new);
        }
        let mut homes = self.homes.iter();
        let (name, _) = homes.find(|(_, homes)| homes.contains(home))?;
        Some(name)
    }

    /// What was known of the same note is no longer so.
    fn forget(&mut self, homes: &[Home]) {
        self.renamed
            .retain(|renamed| renamed.homes.first() != homes.first());
    }

    fn set(&mut self, renamed: Renamed) {
        self.forget(&renamed.homes);
        if renamed.old != renamed.new {
            self.renamed.push(renamed);
        }
    }

    /// The name is certain. `left` is what other notes had left under it.
    fn settle(&mut self, renamed: &Renamed, left: Vec<Home>) {
        // The note can have got yet another name since, which stays.
        self.renamed.retain(|other| other != renamed);
        if let Some(homes) = self.homes.get_mut(&renamed.old) {
            homes.retain(|home| !renamed.homes.contains(home));
        }
        self.homes.retain(|_, homes| !homes.is_empty());
        let homes = [renamed.homes.clone(), left].concat();
        self.homes.insert(renamed.new.clone(), homes);
    }

    /// Of the homes under the new name, those of a note that has not gone on to another name.
    fn left_under(&self, renamed: &Renamed) -> Vec<Home> {
        let mut left = self.settled(&renamed.new);
        left.retain(|home| {
            let gone_along = self.renamed.iter().flat_map(|renamed| &renamed.homes);
            !gone_along.chain(&renamed.homes).any(|other| other == home)
        });
        left
    }
}

impl Store {
    /// The page of a note has the name `new` now, as its file has, and had `old` until then. Unless
    /// it `is_certain`, a new file at the old name takes the page back. Gives what
    /// [`Self::settle`] needs, if that is news.
    pub(crate) fn renamed(
        &self,
        page: u64,
        old: &Path,
        new: &Path,
        is_certain: bool,
    ) -> Option<Uuid> {
        let (old, new) = (name_of(old), name_of(new));
        let turn = Uuid::new_v4();
        let mut homes = Vec::new();
        let mut renamings = self.renamings.lock();
        let mut of_page = renamings.iter_mut().rev();
        if let Some(known) = of_page.find(|known| known.pages.contains(&page)) {
            if !known.is_certain {
                // The page of another window can have been faster.
                let is_news = known.renamed.new != new;
                if is_news {
                    (known.renamed.new, known.is_certain, known.turn) = (new, is_certain, turn);
                }
                return is_news.then_some(turn);
            }
            if known.renamed.new == old {
                homes.clone_from(&known.renamed.homes);
            }
        }
        // It can even have gone on to the name after this.
        let mut open = renamings.iter_mut().filter(|known| !known.is_certain);
        if let Some(known) =
            open.find(|Renaming { renamed, .. }| renamed.old == old && renamed.new != old)
        {
            known.pages.push(page);
            return None;
        }
        renamings.push(Renaming {
            turn,
            renamed: Renamed { old, new, homes },
            pages: vec![page],
            is_certain,
        });
        Some(turn)
    }

    /// A new file has come to `name`. If a note had this name until a moment ago, it has it again.
    /// Gives its pages, and what [`Self::settle`] needs.
    pub(crate) fn comes_back(&self, name: &Path) -> Option<(Vec<u64>, Uuid)> {
        let name = name_of(name);
        let mut renamings = self.renamings.lock();
        let mut known = renamings.iter_mut().rev();
        let known = known.find(|known| !known.is_certain && known.renamed.old == name)?;
        if known.renamed.new != name {
            (known.renamed.new, known.turn) = (name, Uuid::new_v4());
        }
        Some((known.pages.clone(), known.turn))
    }

    /// From now on the next start knows of it too.
    pub(crate) async fn write_down_renamings(&self, fs: &dyn Fs) -> Result<()> {
        let _change = self.change_names(fs).await?;
        let names = self.names(fs).await?;
        self.write_names(fs, &names).await
    }

    /// The page stays with the name it has. Resolves to that, unless something has changed since.
    pub(crate) async fn settle(&self, fs: &dyn Fs, turn: Uuid) -> Result<Option<PathBuf>> {
        {
            let mut renamings = self.renamings.lock();
            renamings.retain(|known| known.turn != turn || known.renamed.old != known.renamed.new);
            let known = renamings.iter_mut().find(|known| known.turn == turn);
            let Some(known) = known else {
                return Ok(None);
            };
            known.is_certain = true;
        }
        let _change = self.change_names(fs).await?;
        let names = self.names(fs).await?;
        let renamed = {
            let renamings = self.renamings.lock();
            let known = renamings.iter().find(|known| known.turn == turn);
            known.context("it was settled already")?.renamed.clone()
        };
        self.settle_all(fs, names, std::slice::from_ref(&renamed))
            .await?;
        // Only now, as who asks looks here first, and at the disk after that.
        self.renamings.lock().retain(|known| known.turn != turn);
        Ok(Some(PathBuf::from(renamed.new)))
    }

    /// A new note is about to be saved under this name, with this text. What an earlier one had whose
    /// file is gone is kept, and stays in its home. Gives what has to be told of it.
    pub async fn make_way(&self, fs: &dyn Fs, note: &Path, text: &str) -> Result<Vec<Kept>> {
        let _change = self.change_names(fs).await?;
        let (name, names) = (name_of(note), self.names(fs).await?);
        let left = names.homes_of(&name).swap_remove(0);
        // For a moment a renamed note can still come back to the name.
        let is_open = names.renamed.iter().any(|renamed| renamed.old == name);
        if is_open || fs.is_file(note).await || !self.has_anything(fs, &left).await {
            return Ok(Vec::new());
        }
        let kept = self.keep_what_went(fs, note, &left, [text; 2]).await?;
        let homes = (1..).map(|earlier| Home::of(&name, earlier));
        let mut free = homes.filter(|home| *home != left && names.note_of(home).is_none());
        let new_note = Renamed {
            old: name.clone(),
            homes: free.next().into_iter().collect(),
            new: name.clone(),
        };
        self.settle_all(fs, names, &[new_note]).await?;
        self.forget_seen(fs, &left).await?;
        Ok(kept)
    }

    /// Those that were not certain when the program ended.
    pub(crate) async fn settle_those_before(&self, fs: &dyn Fs) -> Result<()> {
        if !fs.is_file(&self.folder().join(NAMES)).await {
            return Ok(());
        }
        let _change = self.change_names(fs).await?;
        let mut names = self.names(fs).await?;
        let mut before = names.renamed.clone();
        before.retain(|renamed| {
            let renamings = self.renamings.lock();
            !renamings.iter().any(|known| known.renamed == *renamed)
        });
        if before.is_empty() && self.list(fs).await.is_ok() {
            return Ok(());
        }
        // Each is looked at before any is settled: two notes can have swapped their names, and then
        // the file at the old one is that of the other note.
        let mut are_certain = Vec::new();
        for renamed in before {
            let is_of_another = names.homes_of(&renamed.old).first() != renamed.homes.first();
            if is_of_another || !is_another_file(fs, &renamed.old, &renamed.new).await? {
                are_certain.push(renamed);
            } else {
                names.forget(&renamed.homes);
            }
        }
        self.settle_all(fs, names, &are_certain).await
    }

    async fn settle_all(&self, fs: &dyn Fs, mut names: Names, renamed: &[Renamed]) -> Result<()> {
        for renamed in renamed {
            let mut left = Vec::new();
            for home in names.left_under(renamed) {
                if self.has_anything(fs, &home).await {
                    left.push(home);
                }
            }
            names.settle(renamed, left);
        }
        self.write_names(fs, &names).await?;
        // Not before the list has it, which goes first.
        for Renamed { new, homes, .. } in renamed {
            for home in homes {
                let folder = self.folder_of(home);
                fs.create_private_dir(&folder).await?;
                write_flushed(fs, &folder.join(OF_NOTE), new.as_bytes(), false).await?;
            }
        }
        Ok(())
    }

    async fn has_anything(&self, fs: &dyn Fs, home: &Home) -> bool {
        for extension in SEEN_OF_A_NOTE {
            if fs.is_file(&self.seen_path(home, extension)).await {
                return true;
            }
        }
        fs.is_dir(&self.folder_of(home)).await
    }

    /// As they are at this moment.
    async fn names(&self, fs: &dyn Fs) -> Result<Names> {
        // Before the disk: what goes from here is on the disk by then.
        let renamings = self.renamings.lock().clone();
        let mut names = match self.list(fs).await {
            Ok(names) => names,
            Err(error) => {
                log::error!("the names of the notes are taken from the folders: {error:#}");
                self.names_of_folders(fs).await?
            }
        };
        for known in &renamings {
            names.forget(&known.renamed.homes);
        }
        let before = names.clone();
        for Renaming {
            turn, mut renamed, ..
        } in renamings
        {
            if renamed.homes.is_empty() {
                let mut left = before.renamed.iter();
                if let Some(left) = left.find(|left| left.new == renamed.old) {
                    // It goes on from where it was when the program ended.
                    renamed.old.clone_from(&left.old);
                    renamed.homes.clone_from(&left.homes);
                } else {
                    renamed.homes = before.settled(&renamed.old);
                }
                // Another window was much faster, and it is settled already.
                if let Some(home) = renamed.homes.first()
                    && !self.has_anything(fs, home).await
                {
                    renamed.homes = before.homes_of(&renamed.new);
                }
                let mut renamings = self.renamings.lock();
                if let Some(known) = renamings.iter_mut().find(|known| known.turn == turn) {
                    known.renamed.clone_from(&renamed);
                }
            }
            names.set(renamed);
        }
        Ok(names)
    }

    async fn list(&self, fs: &dyn Fs) -> Result<Names> {
        let path = self.folder().join(NAMES);
        if !fs.is_file(&path).await {
            return Ok(Names::default());
        }
        Ok(serde_json::from_slice(&fs.load_bytes(&path).await?)?)
    }

    async fn names_of_folders(&self, fs: &dyn Fs) -> Result<Names> {
        let mut names = Names::default();
        for folder in names_in(fs, self.folder()).await? {
            let home = Home(folder);
            let Ok(note) = fs.load(&self.folder_of(&home).join(OF_NOTE)).await else {
                continue;
            };
            // Of what another note has left there are only versions.
            let is_own = fs.is_file(&self.seen_path(&home, "file")).await;
            let homes = names.homes.entry(note).or_default();
            homes.insert(if is_own { 0 } else { homes.len() }, home);
        }
        Ok(names)
    }

    async fn change_names(&self, fs: &dyn Fs) -> Result<FileLock> {
        fs.create_private_dir(self.folder()).await?;
        let path = self.folder().join(".naming");
        fs.lock_file(&path, FileLockKind::Exclusive).await
    }

    async fn write_names(&self, fs: &dyn Fs, names: &Names) -> Result<()> {
        let path = self.folder().join(NAMES);
        if self.list(fs).await.is_err() {
            let aside = self.folder().join(format!("{NAMES} {}", Uuid::new_v4()));
            fs.copy_file(&path, &aside, Default::default()).await?;
        }
        write_flushed(fs, &path, &serde_json::to_vec(names)?, true).await
    }

    /// Its own home first, then those that other notes have left under its name.
    pub(crate) async fn homes(&self, fs: &dyn Fs, note: &Path) -> Result<Vec<Home>> {
        Ok(self.names(fs).await?.homes_of(&name_of(note)))
    }

    pub(crate) async fn home(&self, fs: &dyn Fs, note: &Path) -> Result<Home> {
        let homes = self.homes(fs, note).await?;
        homes.into_iter().next().context("a note has a home")
    }

    /// The home of the note that this is a kept version of.
    pub(crate) async fn home_with(&self, fs: &dyn Fs, kept: &Kept) -> Result<Home> {
        let home = Home::around(&kept.path).context("a kept version is in a folder")?;
        let names = self.names(fs).await?;
        let note = names.note_of(&home).map(|name| names.homes_of(name));
        Ok(note
            .and_then(|homes| homes.into_iter().next())
            .unwrap_or(home))
    }

    /// The note that this is a kept version of, by the name it has now.
    pub async fn note_of(&self, fs: &dyn Fs, kept: &Path) -> Result<PathBuf> {
        let home = Home::around(kept).context("a kept version is in a folder")?;
        self.note_in(fs, &self.names(fs).await?, &home).await
    }

    async fn note_in(&self, fs: &dyn Fs, names: &Names, home: &Home) -> Result<PathBuf> {
        if let Some(name) = names.note_of(home) {
            return Ok(PathBuf::from(name));
        }
        let name = fs.load(&self.folder_of(home).join(OF_NOTE)).await?;
        Ok(PathBuf::from(name))
    }

    /// The homes in which anything is kept, each with the name of its note.
    pub(crate) async fn all_homes(&self, fs: &dyn Fs) -> Result<Vec<(Home, PathBuf)>> {
        let names = self.names(fs).await?;
        let mut homes = Vec::new();
        for folder in names_in(fs, self.folder()).await? {
            let home = Home(folder);
            if fs.is_file(&self.folder_of(&home).join(OF_NOTE)).await {
                let note = self.note_in(fs, &names, &home).await?;
                homes.push((home, note));
            }
        }
        Ok(homes)
    }
}

/// Whether there is a file at `old` that is not the one at `new`, by another name in capitals.
async fn is_another_file(fs: &dyn Fs, old: &str, new: &str) -> Result<bool> {
    let Some(old) = fs.metadata(Path::new(old)).await? else {
        return Ok(false);
    };
    let new = fs.metadata(Path::new(new)).await?;
    Ok(new.is_none_or(|new| new.inode != old.inode))
}
