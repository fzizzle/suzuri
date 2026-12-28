//! A note keeps its home. Only the name on the door changes. The number tells
//! a page whether another window has already reported a later change.

use crate::store::{Kept, OF_NOTE, Store, hash, names_in, write_flushed};
use crate::{KeptEvent, NoteHome, Page, save::text_in};
use crate::{questions::QUESTIONS, unread::UNREAD};
use anyhow::{Context as _, Result};
use collections::HashSet;
use fs::{FileLock, FileLockKind, Fs};
use futures::lock::MutexGuard;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::Arc,
};
use uuid::Uuid;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Home {
    #[serde(default)]
    pub folder: String,
    pub name: PathBuf,
    number: u64,
    pub displaced: bool,
}

impl Home {
    pub(crate) fn first(name: &Path) -> Self {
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

    fn moved(mut self, to: &Path) -> Self {
        self.name = to.into();
        self.number += 1;
        self
    }
}

// The number reported and the one after saving can both be seen during the write.
type Report = (PathBuf, PathBuf, Option<(u64, AtomicU64)>, Option<Page>);
type Batch = (Uuid, Vec<Report>);
#[derive(Default, Clone, Serialize, Deserialize)]
struct Table {
    number: u64,
    batch: Uuid,
    homes: Vec<Home>,
    #[serde(skip)]
    damaged: bool,
}
type Stamp = Option<(u64, fs::MTime, u64)>;
#[derive(Default, Clone)]
pub(crate) struct Names {
    pub pending: VecDeque<Arc<Batch>>,
    cache: Option<([Stamp; 2], Arc<Table>)>,
}

impl Store {
    pub(crate) async fn naming(&self, fs: &dyn Fs) -> Result<(FileLock, MutexGuard<'_, ()>)> {
        fs.create_private_dir(&self.folder).await?;
        // Wake a second batch here as soon as the first one has reached disk.
        let turn = self.naming.lock().await;
        let lock = fs
            .lock_file(&self.folder.join(".naming"), FileLockKind::Exclusive)
            .await?;
        Ok((lock, turn))
    }

    async fn record(&self, fs: &dyn Fs, folder: String, damaged: bool) -> Result<Home> {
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
        if damaged && !home.displaced && !self.matches(fs, &home, &home.name).await? {
            home.displaced = true;
        }
        Ok(home)
    }

    pub(crate) async fn all_homes(&self, fs: &dyn Fs) -> Result<Vec<Home>> {
        let table = self.view(fs, None).await?;
        self.records(fs, &table).await
    }

    async fn records(&self, fs: &dyn Fs, table: &Table) -> Result<Vec<Home>> {
        let mut homes = table.homes.clone();
        for folder in names_in(fs, &self.folder).await? {
            // While the first record is being written the folder can contain only its temporary file.
            let path = self.folder.join(&folder);
            let belongs = |name: &String| fs::label_beside(name) != Some("new");
            if folder.contains(' ')
                && !homes.iter().any(|h| h.folder == folder)
                && (fs.is_file(&path.join(OF_NOTE)).await
                    || names_in(fs, &path).await?.iter().any(belongs))
            {
                homes.push(self.record(fs, folder, table.damaged).await?);
            }
        }
        Ok(homes)
    }

    pub(crate) async fn homes(&self, fs: &dyn Fs, note: &Path) -> Result<Vec<Home>> {
        if let Some(homes) = &self.homes {
            anyhow::ensure!(!homes.is_empty(), "History unavailable");
            return Ok(homes.clone());
        }
        let table = self.view(fs, Some(note)).await?;
        let mut homes = Self::at(&table.homes, note);
        let home = &homes[0];
        if home.number == 0 {
            let path = self.folder_of(home).join(OF_NOTE);
            if fs.is_file(&path).await
                && self.record(fs, home.folder.clone(), false).await?.name != note
                || table.damaged
                    && self.known(fs, home).await
                    && !self.matches(fs, home, note).await?
            {
                let mut record = home.clone();
                record.name.clear();
                record.displaced = true;
                let mut all = table.homes.clone();
                all.push(record);
                homes = Self::at(&all, note);
            }
        }
        Ok(homes)
    }

    fn at(all: &[Home], note: &Path) -> Vec<Home> {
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
        let home = self.read_home(fs, folder).await?;
        anyhow::ensure!(!home.name.as_os_str().is_empty(), "damaged name");
        Ok(home.name)
    }

    pub(crate) async fn identify(&self, fs: &dyn Fs, home: &Home, note: &Path) -> Result<()> {
        if let Some(file) = fs.metadata(note).await? {
            if !self.names.lock().pending.is_empty() {
                let old = self.inode(fs, home).await?;
                if old != 0 && old != file.inode {
                    // The writer can already have a reference to this batch.
                    for batch in &self.names.lock().pending {
                        for (_, id) in batch.1.iter().filter_map(|r| r.2.as_ref()) {
                            let _ = id.compare_exchange(old, file.inode, Relaxed, Relaxed);
                        }
                    }
                }
            }
            fs.atomic_write(self.seen_path(home, "inode"), file.inode.to_string())
                .await?;
        }
        Ok(())
    }

    pub(super) async fn replaced_inode(&self, fs: &dyn Fs, home: &Home) -> Result<Option<u64>> {
        let id = self.inode(fs, home).await?;
        if id == 0 || fs.metadata(&home.name).await?.is_none_or(|m| m.inode == id) {
            return Ok(None);
        }
        Ok(Some(id))
    }

    /// A sync can replace the file. Only suspect a different note when the old
    /// file itself survives under another note name, with the text we last saw.
    async fn moved_away(&self, fs: &dyn Fs, home: &Home) -> Result<bool> {
        let name = &home.name;
        let Some(id) = self.replaced_inode(fs, home).await? else {
            return Ok(false);
        };
        let folder = name.parent().context("missing folder")?;
        for file in names_in(fs, folder).await? {
            let path = name.with_file_name(file);
            if crate::is_note(&path)
                && fs.metadata(&path).await?.is_some_and(|m| m.inode == id)
                && self.same_text(fs, home, &path).await?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(super) fn moving(&self, name: &Path) -> bool {
        let pending = &self.names.lock().pending;
        pending.iter().any(|b| b.1.iter().any(|r| r.0 == name))
    }

    pub(super) async fn on_open(&self, fs: &dyn Fs, note: &Path) -> Result<Vec<Home>> {
        let homes = self.homes(fs, note).await?;
        if self.moved_away(fs, &homes[0]).await? || self.moving(note) {
            self.fresh(fs, note).await?;
            return self.homes(fs, note).await;
        }
        Ok(homes)
    }

    /// Whose note a page shows, which saw the home `seen` when it opened. If it saw none, nobody can
    /// tell while another note may have taken the name. Opening it, or the rename, settles that.
    pub(crate) async fn owner(
        &self,
        fs: &dyn Fs,
        seen: Option<Home>,
        name: &Path,
    ) -> Result<Option<NoteHome>> {
        let home = match seen {
            Some(home) => home,
            None => {
                let home = self.home(fs, name).await?;
                if self.moving(name) || self.moved_away(fs, &home).await? {
                    return Ok(None);
                }
                home
            }
        };
        let mut owner = NoteHome::first(name);
        if home.folder != owner.folder {
            let is_taken = |table: Arc<Table>| table.homes.iter().any(|h| h.folder == owner.folder);
            // If that cannot be read, nothing is claimed.
            let is_taken = self.view(fs, Some(name)).await.map_or(true, is_taken);
            owner.is_first_here = !is_taken && !self.known(fs, &Home::first(name)).await;
            owner.folder = home.folder;
        }
        Ok(Some(owner))
    }

    pub(crate) async fn known(&self, fs: &dyn Fs, home: &Home) -> bool {
        let mut known = fs.is_dir(&self.folder_of(home)).await;
        for kind in ["file", "asked", "own", UNREAD, QUESTIONS] {
            known = known || fs.is_file(&self.seen_path(home, kind)).await;
        }
        known
    }

    pub(crate) async fn read_home(&self, fs: &dyn Fs, folder: String) -> Result<Home> {
        let table = self.view(fs, None).await?;
        Ok(match table.homes.iter().find(|h| h.folder == folder) {
            Some(home) => home.clone(),
            None => self.record(fs, folder, table.damaged).await?,
        })
    }

    async fn inode(&self, fs: &dyn Fs, home: &Home) -> Result<u64> {
        let id = self.seen(fs, home, "inode").await?;
        Ok(id.and_then(|s| s.parse().ok()).unwrap_or_default())
    }

    async fn matches(&self, fs: &dyn Fs, home: &Home, path: &Path) -> Result<bool> {
        let id = self.inode(fs, home).await?;
        let same = id != 0 && fs.metadata(path).await?.is_some_and(|m| m.inode == id);
        Ok(same || self.same_text(fs, home, path).await?)
    }

    async fn same_text(&self, fs: &dyn Fs, home: &Home, path: &Path) -> Result<bool> {
        let text = text_in(fs, path).await;
        Ok(text.is_some() && self.seen(fs, home, "file").await? == text)
    }

    fn copy_path(&self, n: u64) -> PathBuf {
        self.folder.join(format!(".names{}", n % 2))
    }

    async fn disk(&self, fs: &dyn Fs) -> Result<Arc<Table>> {
        let mut stamp = [None; 2];
        for (i, s) in stamp.iter_mut().enumerate() {
            let meta = fs.metadata(&self.copy_path(i as u64)).await?;
            *s = meta.map(|m| (m.inode, m.mtime, m.len));
        }
        if let Some((was, table)) = &self.names.lock().cache
            && stamp == *was
        {
            return Ok(table.clone());
        }
        let mut best = Table::default();
        for (i, meta) in stamp.iter().enumerate() {
            if meta.is_none() {
                continue;
            }
            let bytes = fs.load_bytes(&self.copy_path(i as u64)).await?;
            if let Ok(line) = std::str::from_utf8(&bytes)
                && let Some((version, rest)) = line.split_once(' ')
            {
                anyhow::ensure!(
                    version.parse::<u64>().unwrap_or_default() <= 1,
                    "Newer version of the names table"
                );
                if let Some((sum, body)) = rest.split_once(' ')
                    && sum == hash(body.as_bytes())
                    && let Ok(table) = serde_json::from_str::<Table>(body)
                    && table.number > best.number
                {
                    best = table;
                }
            }
        }
        best.damaged = best.number == 0 && stamp.iter().any(Option::is_some);
        if best.damaged {
            // Reserve ambiguous histories as earlier notes. Other names still follow from the path.
            best.homes = self.records(fs, &best).await?;
            best.homes.retain(|h| h.displaced);
        }
        // Preview c could have moved the folder and its marks while we were away.
        if self.names.lock().cache.is_none() {
            for home in std::mem::take(&mut best.homes) {
                if self.known(fs, &home).await {
                    best.homes.push(home);
                }
            }
        }
        let best = Arc::new(best);
        self.names.lock().cache = Some((stamp, best.clone()));
        Ok(best)
    }

    // Only the pairs leading to this name need looking at. The writer takes them all.
    async fn view(&self, fs: &dyn Fs, note: Option<&Path>) -> Result<Arc<Table>> {
        let pending = self.names.lock().pending.clone();
        let mut table = self.disk(fs).await?;
        let mut wanted: HashSet<PathBuf> = note.map(Path::to_owned).into_iter().collect();
        let mut batches = Vec::new();
        for batch in pending.iter().rev() {
            if table.batch == batch.0 {
                break;
            }
            let pairs = batch
                .1
                .iter()
                .filter(|(a, b, ..)| note.is_none() || wanted.contains(a) || wanted.contains(b))
                .collect::<Vec<_>>();
            for (a, b, ..) in &pairs {
                wanted.extend([a.clone(), b.clone()]);
            }
            batches.push(pairs);
        }
        for pairs in batches.into_iter().rev() {
            self.apply(fs, Arc::make_mut(&mut table), pairs, false)
                .await?;
        }
        Ok(table)
    }

    async fn publish(&self, fs: &dyn Fs, table: &mut Table) -> Result<()> {
        table.number += 1;
        let body = serde_json::to_string(table)?;
        let line = format!("1 {} {}", hash(body.as_bytes()), body);
        write_flushed(fs, &self.copy_path(table.number), line.as_bytes(), true).await
    }

    async fn displace(
        &self,
        fs: &dyn Fs,
        mut left: Home,
        table: &mut Table,
        writing: bool,
    ) -> Result<Vec<Kept>> {
        let kept = if writing {
            let name = &left.name;
            let now = text_in(fs, name).await.unwrap_or_default();
            let pinned = self.with_homes(vec![left.clone()]);
            let mut kept = Box::pin(pinned.keep_what_went(fs, name, &left, [&now, &now])).await?;
            for k in &mut kept {
                k.is_left = true;
            }
            kept
        } else {
            Vec::new()
        };
        left.displaced = true;
        table.homes.retain(|h| h.folder != left.folder);
        table.homes.push(left);
        Ok(kept)
    }

    pub(crate) async fn fresh(&self, fs: &dyn Fs, name: &Path) -> Result<Vec<Kept>> {
        fs.create_private_dir(&self.folder).await?;
        let path = self.folder.join(".naming");
        let lock = fs.try_lock_file(&path, FileLockKind::Exclusive).await?;
        if self.moving(name) {
            return Ok(vec![]);
        }
        let _lock = lock.context("Names busy")?;
        let mut data = self.disk(fs).await?;
        let table = Arc::make_mut(&mut data);
        let left = Self::at(&table.homes, name).remove(0);
        if fs.is_file(name).await && !self.moved_away(fs, &left).await?
            || !self.known(fs, &left).await
        {
            return Ok(vec![]);
        }
        let kept = self.displace(fs, left, table, true).await?;
        self.publish(fs, table).await?;
        Ok(kept)
    }

    /// A move starts with the history at the old name. The file number identifies the note,
    /// with last seen text deciding between recycled numbers or confirming a history set aside
    /// before the news. If a replacement changed the number, the history follows the reported
    /// move unless the original file still holds the old name.
    async fn apply(
        &self,
        fs: &dyn Fs,
        table: &mut Table,
        pairs: Vec<&Report>,
        writing: bool,
    ) -> Result<Vec<KeptEvent>> {
        let mut moves = Vec::new();
        let mut events = Vec::new();
        for (old, new, inode, page) in pairs {
            let mut from = Self::at(&table.homes, old).remove(0);
            let to = Self::at(&table.homes, new).remove(0);
            let mut known = self.known(fs, &from).await;
            // The first lookup after damage may already be under the new name.
            if table.damaged
                && !known
                && let Some(previous) = table.homes.iter().find(|h| h.displaced && h.name == *old)
                && self.matches(fs, previous, new).await?
            {
                from = previous.clone();
                from.displaced = false;
                known = true;
            }
            // The file says whose move this is, also after its name was given to a new note.
            let mut found = false;
            if let Some((original, number)) = inode {
                let ids = [*original, number.load(Relaxed)];
                if !ids.contains(&self.inode(fs, &from).await?) {
                    for home in table.homes.iter().filter(|h| h.displaced && h.name == *old) {
                        let id = self.inode(fs, home).await?;
                        if id != 0 && ids.contains(&id) && self.same_text(fs, home, new).await? {
                            from = home.clone();
                            from.displaced = false;
                            known = true;
                            found = true;
                            break;
                        }
                    }
                }
            }
            let target = self.known(fs, &to).await;
            let seen = futures::future::OptionFuture::from(page.clone())
                .await
                .flatten();
            if !found
                && seen.as_ref().is_some_and(|p| {
                    p.folder != from.folder
                        || inode.is_none() && p.name == *old && p.number != from.number
                })
                || seen.is_none() && !known && !target
            {
                continue;
            }
            let replaced = if let Some((original, number)) = inode {
                let current = fs.metadata(new).await?.map_or(0, |m| m.inode);
                let target_id = self.inode(fs, &to).await?;
                let id = self.inode(fs, &from).await?;
                let inode = number.load(Relaxed);
                let inode = if inode == 0 { current } else { inode };
                let here = id != 0 && (id == *original || id == inode || id == current);
                let there = inode != 0 && target_id == inode;
                // Two homes can know the same number when a deleted file's number is reused.
                if there
                    && (!here
                        || !self.same_text(fs, &from, new).await?
                            && self.same_text(fs, &to, new).await?)
                {
                    continue;
                }
                let replaced = !here && !there;
                if replaced {
                    let stays = fs
                        .metadata(old)
                        .await?
                        .is_some_and(|m| !m.is_dir && (id == 0 || m.inode == id));
                    if stays || !known && to.number > 0 {
                        continue;
                    }
                }
                replaced
            } else {
                true
            };
            if writing && replaced {
                self.identify(fs, &from, new).await.ok();
            }
            moves.push((from.moved(new), target.then_some(to)));
        }
        let leaving: HashSet<_> = moves.iter().map(|(h, _)| h.folder.clone()).collect();
        table.homes.retain(|h| !leaving.contains(&h.folder));
        for (home, to) in moves {
            if let Some(left) = to.filter(|h| !leaving.contains(&h.folder)) {
                let kept = self.displace(fs, left, table, writing).await?;
                events.extend(kept.into_iter().map(KeptEvent::Kept));
            }
            events.push(KeptEvent::Renamed {
                folder: self.folder_of(&home),
                note: home.name.clone(),
            });
            table.homes.push(home);
        }
        Ok(events)
    }

    pub(crate) async fn flush_names(&self, fs: &dyn Fs) -> Result<Vec<KeptEvent>> {
        let _lock = self.naming(fs).await?;
        let mut events = Vec::new();
        loop {
            let Some(batch) = self.names.lock().pending.front().cloned() else {
                return Ok(events);
            };
            let mut table = self.disk(fs).await?;
            let table = Arc::make_mut(&mut table);
            if table.batch != batch.0 {
                let changed = self
                    .apply(fs, table, batch.1.iter().collect(), true)
                    .await?;
                if !changed.is_empty() {
                    table.batch = batch.0;
                    self.publish(fs, table).await?;
                    events.extend(changed);
                }
            }
            self.names.lock().pending.pop_front();
        }
    }
}
