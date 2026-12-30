//! What a rename still has to write, kept on the disk from before the move until the last link is
//! written, so that a rename that was cut short is finished at the next start. Where there is any
//! doubt that things are as they were left, nothing is written and the reader is told what is left.

use anyhow::Result;
use fs::Fs;
use language::LineEnding;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    io::Write as _,
    path::{Path, PathBuf},
};
use suzuri_note_text::{ListFate, Move, Write, known_as, list_fate, name_key};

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

    /// Written through to the disk, as the move that follows can be the last thing that happens.
    pub(crate) fn keep(&self, at: &Path) -> Result<()> {
        if let Some(folder) = at.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let new = at.with_extension("new");
        let mut file = std::fs::File::create(&new)?;
        file.write_all(&serde_json::to_vec(self)?)?;
        #[cfg(test)]
        check_background("flushing the record");
        file.sync_all()?;
        std::fs::rename(new, at)?;
        Ok(())
    }

    /// Finishes what was cut short. What the reader is to be told, if anything.
    pub(crate) async fn finish(self, fs: &dyn Fs) -> Option<String> {
        self.finish_with(fs, |_, _| {}).await
    }

    async fn finish_with(
        self,
        fs: &dyn Fs,
        before_exchange: impl Fn(&Path, &Path),
    ) -> Option<String> {
        let inode = async |path: &Path| {
            let metadata = fs.metadata(path).await.ok().flatten();
            metadata.map(|metadata| metadata.inode)
        };
        let is_moved = is_listed(&self.to)
            && !is_listed(&self.from)
            && inode(&self.to).await == Some(self.inode);
        // Either nothing moved, or everything is written.
        if !is_moved && is_listed(&self.from) && inode(&self.from).await == Some(self.inode) {
            return None;
        }
        let names: BTreeSet<_> = self.namesakes.iter().map(|path| stem(path)).collect();
        let namesakes = linkable(&self.searched)
            .filter(|path| names.contains(&stem(path)))
            .collect::<BTreeSet<_>>();
        let is_as_left = is_moved && namesakes == self.namesakes;
        let is_list_behind = self
            .list
            .as_ref()
            .is_some_and(|(from, to)| is_listed(from) && !is_listed(to));
        let mut left = Vec::new();
        // The list first, as it may have words to change where it now stands.
        if is_as_left
            && is_list_behind
            && let Some((from, to)) = &self.list
            && fs.rename(from, to, Default::default()).await.is_err()
        {
            left.push(format!("“{}”", known_as(from)));
        }
        let mut pending = is_list_behind;
        for (path, before, after) in &self.writes {
            let original = single_file(path);
            let now = fs.load(path).await.ok();
            if now
                .as_deref()
                .is_some_and(|text| on_page(text) == on_page(after))
            {
                continue;
            }
            pending = true;
            let mut name = format!("“{}”", known_as(path));
            if is_as_left
                && now.as_ref() == Some(before)
                && let Some(original) = original
            {
                match replay(fs, path, original, before, after, &before_exchange).await {
                    Replay::Finished => continue,
                    Replay::ByHand => {}
                    Replay::Kept(aside) => name += &format!(" (also check “{}”)", aside.display()),
                }
            }
            left.push(name);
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

    pub(crate) fn read(at: &Path) -> Option<Self> {
        #[cfg(test)]
        check_background("reading the record");
        serde_json::from_slice(&std::fs::read(at).ok()?).ok()
    }
}

enum Replay {
    Finished,
    ByHand,
    Kept(PathBuf),
}

// An exchange must not separate the names of one file, even if the second name was added
// while we were writing the new words beside it.
fn single_file(path: &Path) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        let file = std::fs::symlink_metadata(path).ok()?;
        (file.is_file() && file.nlink() == 1).then(|| (file.dev(), file.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

async fn replay(
    fs: &dyn Fs,
    path: &Path,
    original: (u64, u64),
    before: &str,
    after: &str,
    before_exchange: &impl Fn(&Path, &Path),
) -> Replay {
    let beside = fs::path_beside(path, "rename");
    let made = fs.write_beside(&beside, Some(path), after.as_bytes()).await;
    if !matches!(made, Ok(Some(_))) {
        return Replay::ByHand;
    }
    let Some(staged) = single_file(&beside) else {
        return Replay::Kept(beside);
    };
    let exchange = async |from: &Path, to: &Path| {
        before_exchange(from, to);
        fs.change_places(from, to).await
    };
    let exchanged = exchange(&beside, path).await.is_ok();
    // Only the displaced file tells us what was there at the instant we wrote.
    let unchanged = async |file, words: &str| {
        single_file(&beside) == Some(file) && fs.load(&beside).await.is_ok_and(|text| text == words)
    };
    let finished = exchanged && unchanged(original, before).await;
    if !finished {
        // Swapping back can itself displace another edit. Never discard it.
        if (exchanged && exchange(path, &beside).await.is_err()) || !unchanged(staged, after).await
        {
            return Replay::Kept(beside);
        }
    }
    if fs.remove_file(&beside, Default::default()).await.is_err() {
        return Replay::Kept(beside);
    }
    if finished {
        Replay::Finished
    } else {
        Replay::ByHand
    }
}

#[cfg(test)]
mod recovery;
