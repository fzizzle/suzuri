//! Git joins two versions of a file line by line, and puts two rows of one derivation together to a
//! formula that nobody wrote. Notes are joined by the rule of [`suzuri_kept::join`] instead, whole
//! blocks at a time, and what that does not join is asked about.
//!
//! For the one pull, git is told to put both versions of a note into its file, with marks around them,
//! and to stop there. That is a conflict like any other, so nothing is lost if Suzuri ends at this
//! moment. The two are taken apart again here. Nothing of it is written into the settings of the
//! repository or of the user, and what they say themselves about notes counts for more.

use anyhow::{Context as _, Result};
use collections::{HashMap, HashSet};
use fs::Fs;
use gpui::BackgroundExecutor;
use std::path::{Path, PathBuf};
use suzuri_kept::{
    Expected, Format, NewText, Store,
    join::{self, Base, HERE, MIDDLE, THERE},
};
use tempfile::TempDir;

const BEFORE: &str = "||||||| before";
/// Has the paths of the notes that were changed on both sides.
const LIST: &str = "SUZURI_SYNC_NOTES";

/// What git is told for one pull. It is gone when this is dropped.
pub(crate) struct NotesApart {
    folder: TempDir,
}

impl NotesApart {
    /// Git reads one file of attributes for the user, so what is in `of_user` goes along.
    pub(crate) async fn new(fs: &dyn Fs, of_user: Option<&Path>) -> Result<Self> {
        let folder = tempfile::Builder::new()
            .prefix("suzuri-sync-")
            .tempdir()
            .context("could not tell git about notes")?;
        let mut attributes = match of_user {
            Some(path) if fs.is_file(path).await => fs.load(path).await?,
            _ => String::new(),
        };
        attributes.push_str(
            "\n*.[mM][dD] merge=suzuri\n*.[mM][aA][rR][kK][dD][oO][wW][nN] merge=suzuri\n",
        );
        let this = Self { folder };
        fs.atomic_write(this.attributes(), attributes).await?;
        Ok(this)
    }

    fn attributes(&self) -> PathBuf {
        self.folder.path().join("attributes")
    }

    fn list(&self) -> PathBuf {
        self.folder.path().join("notes")
    }

    pub(crate) fn environment(&self) -> HashMap<String, String> {
        // If any of it fails, git is to stop at once and not to take one side for the whole. Git
        // reads the signs with one `%` itself.
        let driver = format!(
            "{{ printf '%%s\\n' %P >> \"${LIST}\" && printf '{HERE}\\n' && cat %A && \
             printf '\\n{BEFORE}\\n' && cat %O && printf '\\n{MIDDLE}\\n' && cat %B && \
             printf '\\n{THERE}\\n'; }} > %A.both && mv -f %A.both %A || exit 129; exit 1"
        );
        let settings = [
            ("core.attributesFile", with_slashes(&self.attributes())),
            ("merge.suzuri.name", "both versions of a note".to_string()),
            ("merge.suzuri.driver", driver),
        ];
        let settings = settings.map(|(key, value)| format!("{}={}", quoted(key), quoted(&value)));
        [
            ("GIT_CONFIG_PARAMETERS".to_string(), settings.join(" ")),
            (LIST.to_string(), with_slashes(&self.list())),
        ]
        .into_iter()
        .collect()
    }

    /// The notes that git has stopped at, from the top of the repository.
    pub(crate) async fn stopped_at(&self, fs: &dyn Fs) -> Result<Vec<PathBuf>> {
        if !fs.is_file(&self.list()).await {
            return Ok(Vec::new());
        }
        let list = fs.load(&self.list()).await?;
        Ok(list.lines().map(PathBuf::from).collect())
    }
}

/// The shell that git runs commands with takes these on every system.
fn with_slashes(path: &Path) -> String {
    let path = path.to_string_lossy();
    if cfg!(windows) {
        path.replace('\\', "/")
    } else {
        path.into_owned()
    }
}

fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

struct Versions<'a> {
    ours: &'a str,
    base: &'a str,
    theirs: &'a str,
}

impl<'a> Versions<'a> {
    /// None if the student or anybody else has done something to the file since.
    fn in_file(text: &'a str) -> Option<Self> {
        let once = |text: &'a str, mark: &str| {
            let (before, after) = text.split_once(&format!("\n{mark}\n"))?;
            (!after.contains(mark)).then_some((before, after))
        };
        let text = text.strip_prefix(HERE)?.strip_prefix('\n')?;
        let text = text.strip_suffix('\n')?.strip_suffix(THERE)?;
        let text = text.strip_suffix('\n')?;
        let (ours, rest) = once(text, BEFORE)?;
        let (base, theirs) = once(rest, MIDDLE)?;
        Some(Self { ours, base, theirs })
    }

    fn joined(&self) -> String {
        let read: HashSet<String> = join::blocks(self.base);
        let base = Base {
            text: self.base,
            read: &read,
        };
        // Both have made the note, if there was none before.
        let base = (!self.base.is_empty()).then_some(base);
        let joined = join::join(base, self.ours, self.theirs);
        if joined.is_clean {
            joined.text
        } else {
            join::with_marks(self.ours, self.theirs)
        }
    }
}

/// Joins the versions that git has put into the file of a note, or leaves marks where they differ.
/// Any other file stays as it is.
pub(crate) async fn settle(
    fs: &dyn Fs,
    executor: &BackgroundExecutor,
    store: Option<&Store>,
    note: &Path,
) -> Result<()> {
    if !suzuri_kept::is_note(note) || !fs.is_file(note).await {
        return Ok(());
    }
    let there = fs.load(note).await?;
    let has_windows_ends = there.contains("\r\n");
    let there = there.replace("\r\n", "\n");
    let Some(versions) = Versions::in_file(&there) else {
        return Ok(());
    };
    let text = versions.joined();
    let format = Format {
        line_ending: if has_windows_ends {
            suzuri_kept::LineEnding::Windows
        } else {
            suzuri_kept::LineEnding::Unix
        },
        ..Format::default()
    };
    match store {
        Some(store) => {
            let new = NewText {
                page: 0,
                text,
                format,
                expected: Expected::Text(there),
            };
            suzuri_kept::save(fs, executor, store, note, new).await?;
        }
        None => fs.write(note, &format.write(&text)).await?,
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "# Beam\n\nFirst.\n\nSecond.\n\n$$\n\\begin{aligned}\nM &= q L^2 / 2 \\\\\nS &= M / W\n\\end{aligned}\n$$\n";

    fn in_file(ours: &str, base: &str, theirs: &str) -> String {
        format!("{HERE}\n{ours}\n{BEFORE}\n{base}\n{MIDDLE}\n{theirs}\n{THERE}\n")
    }

    #[test]
    fn notes_are_joined_by_blocks() {
        let ours = BASE.replace("First.", "Ours.");
        let theirs = BASE.replace("M / W", "50 / W");
        let file = in_file(&ours, BASE, &theirs);
        let joined = Versions::in_file(&file).unwrap().joined();
        assert_eq!(joined, ours.replace("M / W", "50 / W"));
    }

    #[test]
    fn two_rows_of_one_derivation_are_asked_about() {
        let ours = BASE.replace("L^2 / 2", "L^2 / 8");
        let theirs = BASE.replace("M / W", "50 / W");
        let file = in_file(&ours, BASE, &theirs);
        let joined = Versions::in_file(&file).unwrap().joined();
        assert_eq!(joined, join::with_marks(&ours, &theirs));
        assert!(crate::has_conflict_markers(&joined));
        assert!(joined.starts_with("# Beam\n\nFirst.\n\nSecond.\n\n<<<<<<<"));
    }

    #[test]
    fn a_file_that_somebody_has_changed_is_left_alone() {
        let file = in_file(BASE, BASE, "New.\n");
        assert!(Versions::in_file(&file).is_some());
        for changed in [
            file.replace(THERE, ""),
            file.replace(BEFORE, MIDDLE),
            format!("{file}More.\n"),
            file.replace("New.", &format!("{MIDDLE}\nNew.")),
            join::with_marks(BASE, "New.\n"),
            BASE.to_string(),
        ] {
            assert!(Versions::in_file(&changed).is_none(), "{changed}");
        }
    }
}
