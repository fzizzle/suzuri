//! What a rename still has to write, kept on the disk from before the move until the last link is
//! written, so that a rename that was cut short is finished at the next start. Where there is any
//! doubt that things are as they were left, nothing is written and the reader is told what is left.

mod journal;
mod target;

pub(crate) use journal::{Recovered, Recovery};

use anyhow::Result;
use fs::Fs;
use language::LineEnding;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
use suzuri_note_text::{ListFate, Move, Write, known_as, list_fate, name_key};
use target::{Replay, Target};

#[cfg(test)]
thread_local! {
    pub(crate) static CHECK_IO: std::cell::RefCell<Option<gpui::BackgroundExecutor>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn check_background(operation: &str) {
    CHECK_IO.with_borrow(|executor| {
        if let Some(executor) = executor {
            assert!(
                !executor.is_main_thread(),
                "{operation} blocked the foreground"
            );
        }
    });
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Record {
    from: PathBuf,
    to: PathBuf,
    /// What tells the moved file or folder from another one under its name.
    inode: u64,
    /// The study list that moves along.
    list: Option<(PathBuf, PathBuf)>,
    /// The folder under which names are looked up.
    searched: PathBuf,
    /// The files that bear the name of a moved one. Another one could draw a link to itself.
    namesakes: BTreeSet<PathBuf>,
    /// The path, the words before and the words after.
    writes: Vec<(PathBuf, String, String)>,
    // Earlier records can still say what is left, but cannot authorize a write.
    #[serde(default)]
    targets: BTreeMap<PathBuf, Target>,
    #[serde(default)]
    list_digest: Option<String>,
}

/// The files under `searched` that a link can name.
fn linkable(searched: &Path) -> impl Iterator<Item = PathBuf> {
    #[cfg(test)]
    check_background("walking the vault");
    markdown_live_preview::files_by_name(searched.to_path_buf())
        .into_values()
        .flatten()
        // A study list moves beside its note, and no link names one.
        .filter(|path| path.extension().is_none_or(|ending| ending != "study"))
}

/// The words as a page holds them: without the mark that can start a file, and with one kind of
/// line ending.
pub(crate) fn on_page(text: &str) -> String {
    let mut text = text.strip_prefix('\u{feff}').unwrap_or(text).to_string();
    LineEnding::normalize(&mut text);
    text
}

fn stem(path: &Path) -> String {
    name_key(&path.file_stem().unwrap_or_default().to_string_lossy())
}

/// Whether the folder lists something of exactly this spelling there.
pub(crate) fn is_listed(path: &Path) -> bool {
    let entries = path.parent().and_then(|folder| folder.read_dir().ok());
    entries.is_some_and(|entries| {
        entries
            .flatten()
            .any(|entry| Some(entry.file_name().as_os_str()) == path.file_name())
    })
}

impl Record {
    /// Before the move.
    pub(crate) async fn new(
        fs: &dyn Fs,
        moved: &Move,
        searched: PathBuf,
        writes: &[Write],
    ) -> Result<Self> {
        let metadata = fs.metadata(&moved.from).await?;
        let metadata = metadata.ok_or_else(|| anyhow::anyhow!("it is gone"))?;
        let list = if metadata.is_dir {
            None
        } else {
            match list_fate(&moved.from, &moved.to, &|path| {
                path.is_file() && is_listed(path)
            }) {
                ListFate::Moves { from, to } => Some((from, to)),
                _ => None,
            }
        };
        let mut targets = BTreeMap::new();
        if let Some(target) = Target::new(&moved.to, moved) {
            targets.insert(moved.to.clone(), target);
        }
        let mut list_digest = None;
        if let Some((from, to)) = &list
            && let Some(source) = Target::new(from, moved)
            && let Some(destination) = source.beside(to)
            && let Ok(text) = fs.load(from).await
        {
            list_digest = Some(suzuri_kept::base_digest(&text));
            targets.insert(from.clone(), source);
            targets.insert(to.clone(), destination);
        }
        for write in writes {
            if !targets.contains_key(&write.path)
                && let Some(target) = Target::new(&write.path, moved)
            {
                targets.insert(write.path.clone(), target);
            }
        }
        let after = |path: PathBuf| match path.strip_prefix(&moved.from) {
            Ok(rest) => moved.to.components().chain(rest.components()).collect(),
            Err(_) => path,
        };
        let files = linkable(&searched).collect::<Vec<_>>();
        let moved_names = files
            .iter()
            .filter(|path| path.starts_with(&moved.from))
            .map(|path| stem(&after(path.clone())))
            .chain([stem(&moved.to)])
            .collect::<BTreeSet<_>>();
        let namesakes = files
            .into_iter()
            .map(after)
            .filter(|path| moved_names.contains(&stem(path)))
            .collect();
        Ok(Self {
            from: moved.from.clone(),
            to: moved.to.clone(),
            inode: metadata.inode,
            targets,
            list_digest,
            list,
            searched,
            namesakes,
            writes: writes
                .iter()
                .map(|write| {
                    (
                        write.path.clone(),
                        write.before.clone(),
                        write.after.clone(),
                    )
                })
                .collect(),
        })
    }

    async fn move_list(&self, fs: &dyn Fs, from: &Path, to: &Path) -> bool {
        let (Some(source), Some(destination), Some(digest)) = (
            self.targets.get(from),
            self.targets.get(to),
            &self.list_digest,
        ) else {
            return false;
        };
        let unchanged = async |path: &Path| {
            fs.load(path)
                .await
                .is_ok_and(|text| suzuri_kept::base_digest(&text) == *digest)
        };
        if !source.matches(from)
            || !unchanged(from).await
            || !destination.in_place(to)
            || fs.rename(from, to, Default::default()).await.is_err()
        {
            return false;
        }
        if destination.matches(to) && unchanged(to).await {
            return true;
        }
        // A replacement may have arrived just as the list moved. Restore it without
        // ever overwriting another list at the old name.
        if source.in_place(from)
            && destination.in_place(to)
            && let Err(error) = fs.rename(to, from, Default::default()).await
        {
            log::warn!("Could not restore the study list: {error:#}");
        }
        false
    }

    #[cfg(test)]
    pub(crate) async fn finish(self, fs: &dyn Fs) -> Option<String> {
        self.finish_with(fs, |_, _| {}).await
    }

    #[cfg(test)]
    async fn finish_with(
        self,
        fs: &dyn Fs,
        before_exchange: impl Fn(&Path, &Path),
    ) -> Option<String> {
        self.finish_reporting(fs, before_exchange, |_, _| {}).await
    }

    /// Report only the files actually changed, so their open pages can follow.
    async fn finish_reporting(
        self,
        fs: &dyn Fs,
        before_exchange: impl Fn(&Path, &Path),
        mut changed: impl FnMut(&Path, &str),
    ) -> Option<String> {
        let moved = self.targets.get(&self.to);
        let is_moved = is_listed(&self.to)
            && !is_listed(&self.from)
            && moved.is_some_and(|target| target.matches(&self.to));
        if !is_moved && is_listed(&self.from) {
            let still_there = match moved {
                Some(target) => target.same_entry(&self.from),
                None => fs
                    .metadata(&self.from)
                    .await
                    .ok()
                    .flatten()
                    .is_some_and(|file| !file.is_symlink && file.inode == self.inode),
            };
            if still_there {
                return None;
            }
        }
        let names: BTreeSet<_> = self.namesakes.iter().map(|path| stem(path)).collect();
        let namesakes = linkable(&self.searched)
            .filter(|path| names.contains(&stem(path)))
            .collect::<BTreeSet<_>>();
        let is_as_left = is_moved && namesakes == self.namesakes;
        let mut left = Vec::new();
        // The list first, as it may have words to change where it now stands.
        let list = self
            .list
            .as_ref()
            .filter(|(from, to)| is_listed(from) || !is_listed(to));
        let mut pending = list.is_some();
        let mut list_left = None;
        if let Some((from, to)) = list
            && (!is_as_left || !self.move_list(fs, from, to).await)
        {
            list_left = Some(from);
        }
        for (path, before, after) in &self.writes {
            let target = self.targets.get(path);
            let can_read = match target {
                Some(target) => target.in_place(path),
                // Without a recorded identity we can only recognize already-finished
                // links in a regular file under the original, unredirected folder.
                None => {
                    path.starts_with(&self.searched)
                        && path.parent().is_some_and(|folder| {
                            folder.canonicalize().is_ok_and(|real| real == folder)
                        })
                }
            };
            let result = if can_read {
                Target::replay(
                    target,
                    fs,
                    path,
                    before,
                    after,
                    is_as_left,
                    &before_exchange,
                )
                .await
            } else {
                Replay::ByHand
            };
            let name = known_as(path);
            match result {
                Replay::AlreadyDone => continue,
                Replay::Finished => changed(path, before),
                Replay::ByHand => left.push(format!("“{name}”")),
                Replay::Kept(aside) => {
                    log::warn!("A rename left a second file at {}", aside.display());
                    let other = aside.file_name().unwrap_or_default().to_string_lossy();
                    left.push(format!("“{name}” (also check “{other}”)"));
                }
            }
            pending = true;
        }
        if let Some(from) = list_left {
            left.push(format!(
                "“{}”",
                from.file_name().unwrap_or_default().to_string_lossy()
            ));
        }
        if !pending {
            return None;
        }
        let name = known_as(&self.from);
        Some(if left.is_empty() {
            format!("The rename of “{name}” was finished.")
        } else {
            let left = left.join(", ");
            format!("The rename of “{name}” was not finished. Still to change by hand: {left}.")
        })
    }
}

#[cfg(test)]
mod recovery;
