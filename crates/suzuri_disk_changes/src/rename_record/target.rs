//! A link change is for one file in one folder. Recovery can decline the change,
//! but must keep any other words it finds at the instant of the exchange.

use super::on_page;
use fs::Fs;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use suzuri_note_text::Move;

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Identity {
    device: u64,
    inode: u64,
    // A deleted file's number can be reused before the next start.
    created: Option<std::time::SystemTime>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Target {
    folder: PathBuf,
    file: Identity,
}

// A move can create the last few directories. The existing part must still resolve
// to this same folder when the journal is read.
fn planned_folder(path: &Path) -> Option<PathBuf> {
    match path.canonicalize() {
        Ok(folder) => Some(folder),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Some(planned_folder(path.parent()?)?.join(path.file_name()?))
        }
        Err(_) => None,
    }
}

impl Target {
    pub(super) fn new(path: &Path, moved: &Move) -> Option<Self> {
        // The journal names files where they will be. Only the old names exist at this point.
        let source = match path.strip_prefix(&moved.to) {
            Ok(rest) => moved.from.components().chain(rest.components()).collect(),
            Err(_) => path.to_owned(),
        };
        let parent = path.parent()?;
        let folder = match parent.strip_prefix(&moved.to) {
            Ok(rest) => planned_folder(moved.to.parent()?)?
                .join(moved.to.file_name()?)
                .join(rest),
            Err(_) => planned_folder(parent)?,
        };
        Some(Self {
            folder,
            file: identity(&source)?,
        })
    }

    pub(super) fn beside(&self, path: &Path) -> Option<Self> {
        Some(Self {
            file: self.file,
            folder: planned_folder(path.parent()?)?,
        })
    }

    pub(super) fn in_place(&self, path: &Path) -> bool {
        path.parent()
            .and_then(|parent| parent.canonicalize().ok())
            .as_ref()
            == Some(&self.folder)
    }

    pub(super) fn matches(&self, path: &Path) -> bool {
        self.in_place(path) && identity(path) == Some(self.file)
    }
}

pub(super) enum Replay {
    AlreadyDone,
    Finished,
    ByHand,
    Kept(PathBuf),
}

// An exchange must not separate the names of one file, even if the second name was added
// while we were writing the new words beside it.
fn identity(path: &Path) -> Option<Identity> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        let file = std::fs::symlink_metadata(path).ok()?;
        (file.is_dir() || (file.is_file() && file.nlink() == 1)).then(|| Identity {
            device: file.dev(),
            inode: file.ino(),
            created: file.created().ok(),
        })
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

impl Target {
    pub(super) async fn replay(
        &self,
        fs: &dyn Fs,
        path: &Path,
        before: &str,
        after: &str,
        is_as_left: bool,
        before_exchange: &impl Fn(&Path, &Path),
    ) -> Replay {
        // A second interruption can leave an edit here even when the note already has the
        // planned words. Never reuse or remove a sibling from a previous attempt.
        let beside = path.with_added_extension("rename.saved");
        match std::fs::symlink_metadata(&beside) {
            Ok(_) => return Replay::Kept(beside),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Replay::ByHand,
        }
        let Some(file) = identity(path) else {
            return Replay::ByHand;
        };
        let Ok(now) = fs.load(path).await else {
            return Replay::ByHand;
        };
        if on_page(&now) == on_page(after) {
            return Replay::AlreadyDone;
        }
        if !is_as_left || now != before || file != self.file || !self.matches(path) {
            return Replay::ByHand;
        }
        let made = fs.write_beside(&beside, Some(path), after.as_bytes()).await;
        if !matches!(made, Ok(Some(_))) {
            return Replay::ByHand;
        }
        let Some(staged) = identity(&beside) else {
            return Replay::Kept(beside);
        };
        let exchange = async |from: &Path, to: &Path| {
            before_exchange(from, to);
            self.in_place(path) && fs.change_places(from, to).await.is_ok()
        };
        let exchanged = exchange(&beside, path).await;
        // Only the displaced file tells us what was there at the instant we wrote.
        let unchanged = async |file, words: &str| {
            self.in_place(path)
                && identity(&beside) == Some(file)
                && fs.load(&beside).await.is_ok_and(|text| text == words)
                && identity(&beside) == Some(file)
        };
        let finished = exchanged && unchanged(self.file, before).await;
        if !finished {
            // Swapping back can itself displace another edit. Never discard it.
            if (exchanged && !exchange(path, &beside).await) || !unchanged(staged, after).await {
                return Replay::Kept(beside);
            }
        }
        if !self.in_place(path)
            || (finished
                && (identity(path) != Some(staged)
                    || !fs.load(path).await.is_ok_and(|text| text == after)))
            || fs.remove_file(&beside, Default::default()).await.is_err()
        {
            return Replay::Kept(beside);
        }
        if finished {
            Replay::Finished
        } else {
            Replay::ByHand
        }
    }
}
