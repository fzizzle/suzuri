//! Git joins two versions of a file line by line, and puts two rows of one derivation together to a
//! formula that nobody wrote. Notes are joined by the rule of [`suzuri_kept::join`] instead, whole
//! blocks at a time, and what that does not join is asked about. If only a few paragraphs were
//! changed on both sides, the note keeps its own and the others are noted down
//! ([`suzuri_kept::Questions`]), so that the sync goes on.
//!
//! For the one pull, git is told to put both versions of a note into its file, with marks around them,
//! and to stop there. That is a conflict like any other, so nothing is lost if Suzuri ends at this
//! moment. The two are taken apart again here. Nothing of it is written into the settings of the
//! repository or of the user, and what they say themselves about notes counts for more.

use anyhow::{Context as _, Result};
use collections::{HashMap, HashSet};
use fs::Fs;
use gpui::BackgroundExecutor;
use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};
use suzuri_kept::{
    Asking, Expected, Format, Kept, NewText, Store,
    join::{self, Apart, BEFORE, Base, HERE, MIDDLE, NEXT, START, THERE},
};
use tempfile::TempDir;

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
            "\n*.[mM][dD] merge=suzuri\n*.[qQ][mM][dD] merge=suzuri\n*.[mM][aA][rR][kK][dD][oO][wW][nN] merge=suzuri\n",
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
            "{{ printf '%%s\\n' %P >> \"${LIST}\" && printf '{START}\\n' && cat %A && \
             printf '\\n{BEFORE}\\n' && cat %O && printf '\\n{NEXT}\\n' && cat %B && \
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
            (!after.lines().any(|line| line == mark)).then_some((before, after))
        };
        let (first, text) = text.split_once('\n')?;
        // A line of seven equals signs is also an ordinary Markdown underline. The first line tells
        // which separator was used.
        let next = match first {
            START => NEXT,
            HERE => MIDDLE,
            _ => return None,
        };
        let text = text.strip_suffix('\n')?.strip_suffix(THERE)?;
        let text = text.strip_suffix('\n')?;
        let (ours, rest) = once(text, BEFORE)?;
        let (base, theirs) = once(rest, next)?;
        Some(Self { ours, base, theirs })
    }

    fn joined(&self) -> Joined {
        let read: HashSet<String> = join::blocks(self.base);
        let base = Base {
            text: self.base,
            read: &read,
        };
        // Both have made the note, if there was none before.
        let base = (!self.base.is_empty()).then_some(base);
        let joined = join::join(base, self.ours, self.theirs);
        if joined.is_clean {
            return Joined::Clean(joined.text);
        }
        let apart = base.and_then(|base| join::join_apart(base, self.ours, self.theirs));
        apart.map_or(Joined::NotAtAll, Joined::Apart)
    }
}

#[derive(Debug, PartialEq)]
enum Joined {
    Clean(String),
    Apart(Apart),
    NotAtAll,
}

/// Joins the versions that git has put into the file of a note, or leaves marks where they differ.
/// Any other file stays as it is. `written` is when the other side was written.
///
/// Resolves to whether something is asked about the note now. Versions that came while it was being
/// written go into `kept`, also if it fails after that: nobody was told of them yet.
pub(crate) async fn settle(
    fs: &dyn Fs,
    executor: &BackgroundExecutor,
    store: &Store,
    note: &Path,
    written: Option<SystemTime>,
    kept: &mut Vec<Kept>,
) -> Result<bool> {
    if !suzuri_kept::is_note(note) || !fs.is_file(note).await {
        return Ok(false);
    }
    let there = fs.load(note).await?;
    let has_windows_ends = there.contains("\r\n");
    let there = there.replace("\r\n", "\n");
    let Some(versions) = Versions::in_file(&there) else {
        return Ok(false);
    };
    let mut asked = None;
    let text = match versions.joined() {
        Joined::Clean(text) => text,
        Joined::Apart(apart) => {
            let asking = Asking {
                note,
                apart: &apart,
                ours: versions.ours,
                is_typed: false,
                theirs: versions.theirs,
                written,
            };
            match store.ask(fs, asking).await {
                Ok(attempt) => {
                    asked = Some(attempt);
                    apart.text
                }
                Err(error) => {
                    log::error!("both versions stay in the note: {error:#}");
                    join::with_marks(versions.ours, versions.theirs)
                }
            }
        }
        Joined::NotAtAll => join::with_marks(versions.ours, versions.theirs),
    };
    let format = Format {
        line_ending: if has_windows_ends {
            suzuri_kept::LineEnding::Windows
        } else {
            suzuri_kept::LineEnding::Unix
        },
        ..Format::default()
    };
    let new = NewText {
        page: 0,
        text,
        format,
        expected: Expected::Text(there),
    };
    let saved = suzuri_kept::save(fs, executor, store, note, new).await;
    kept.extend(saved.kept);
    match saved.mtime {
        Ok(_) => Ok(asked.is_some()),
        Err(error) => {
            if let Some(asked) = &asked {
                store.did_not_ask(fs, asked, note).await?;
            }
            Err(error)
        }
    }
}

#[cfg(test)]
mod two_computers;

#[cfg(test)]
mod tests {
    use super::*;
    use futures::FutureExt as _;
    use std::{cell::RefCell, rc::Rc, sync::Arc};
    use suzuri_kept::{KeptEvent, KeptVersions};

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
        assert_eq!(joined, Joined::Clean(ours.replace("M / W", "50 / W")));
    }

    #[test]
    fn two_rows_of_one_derivation_are_asked_about() {
        let ours = BASE.replace("L^2 / 2", "L^2 / 8");
        let theirs = BASE.replace("M / W", "50 / W");
        let file = in_file(&ours, BASE, &theirs);
        let Joined::Apart(apart) = Versions::in_file(&file).unwrap().joined() else {
            panic!("it is one paragraph");
        };
        assert_eq!(apart.text, ours);
        assert_eq!(apart.contested.len(), 1);
        assert!(theirs.contains(&apart.contested[0].theirs));

        // With a formula from there in another paragraph too, no answer would leave this one as it
        // is here without mixing the two. The student has to see both notes.
        let theirs = theirs.replace("Second.", "Second, $x = 1$.");
        let file = in_file(&ours, BASE, &theirs);
        let joined = Versions::in_file(&file).unwrap().joined();
        assert_eq!(joined, Joined::NotAtAll);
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

    #[test]
    fn seven_equals_signs_also_make_a_heading() {
        let heading = "Loading\n=======\n";
        let file = format!("{START}\n{heading}\n{BEFORE}\n{heading}\n{NEXT}\n{heading}\n{THERE}\n");
        let versions = Versions::in_file(&file).unwrap();
        assert_eq!(
            [versions.ours, versions.base, versions.theirs],
            [heading; 3]
        );
        assert!(Versions::in_file(&file.replace("Loading", NEXT)).is_none());
    }

    /// Pages leave such a file alone until the two are apart again.
    #[test]
    fn the_program_knows_what_git_has_put_there() {
        for [first, next] in [[START, NEXT], [HERE, MIDDLE]] {
            let file = format!("{first}\nOurs.\n\n{BEFORE}\n\n{next}\nTheirs.\n\n{THERE}\n");
            assert!(Versions::in_file(&file).is_some());
            assert!(join::is_between_versions(&file), "{file}");
        }
        assert!(!join::is_between_versions("Ours.\n"));
        assert!(!join::is_between_versions(&join::with_marks(
            "Ours.", "Theirs."
        )));
    }

    /// A third program writes the note between git's stop and the save of the sync, at any moment.
    #[gpui::test]
    async fn what_a_sync_puts_aside_is_told_of_at_once(cx: &mut gpui::TestAppContext) {
        const THIRD: &str = "# Beam\n\nWritten by a third program.\n";
        let note = PathBuf::from("/notes/note.md");
        // Joined without a word, and asked about.
        let ours = BASE.replace("First.", "Ours.");
        let joined = ours.replace("M / W", "50 / W");
        let row = BASE.replace("L^2 / 2", "L^2 / 8");
        let theirs = BASE.replace("M / W", "50 / W");
        let rows = [(&ours, &joined), (&row, &row)];
        let disks = [false, true].into_iter();
        for (cannot_change_places, (ours, written)) in
            disks.flat_map(|disk| rows.map(|row| (disk, row)))
        {
            let mut found = 0;
            for steps in 0.. {
                assert!(steps < 150, "more steps are needed");
                let fs = fs::FakeFs::new(cx.executor());
                fs.set_cannot_change_places(cannot_change_places);
                let both = in_file(ours, BASE, &theirs);
                fs.insert_tree("/notes", serde_json::json!({ "note.md": both }))
                    .await;
                let shared: Arc<dyn Fs> = fs.clone();
                let told = Rc::new(RefCell::new(Vec::new()));
                cx.update(|cx| {
                    KeptVersions::init("/kept".into(), shared.clone(), cx);
                    let kept = KeptVersions::global(cx).unwrap();
                    let told = told.clone();
                    cx.subscribe(&kept, move |_, event, _| {
                        if let KeptEvent::Kept(kept) = event {
                            told.borrow_mut().push(kept.path.clone());
                        }
                    })
                    .detach();
                });
                let mut async_cx = cx.to_async();
                let mut settling =
                    crate::settle_notes(&shared, [&note], None, &mut async_cx).boxed_local();
                let mut is_over = false;
                for _ in 0..steps {
                    is_over = futures::poll!(settling.as_mut()).is_ready();
                    if is_over {
                        break;
                    }
                }
                if is_over {
                    break;
                }
                fs.insert_file(&note, THIRD.into()).await;
                settling.await;
                cx.run_until_parked();

                let file = fs.load(&note).await.unwrap();
                // Else the sync had not read the note yet, or had written it already.
                if file == *written {
                    let told = told.borrow();
                    assert_eq!(told.len(), 1, "after {steps} steps");
                    assert_eq!(fs.load(&told[0]).await.unwrap(), THIRD);
                    found += 1;
                } else {
                    assert_eq!(file, THIRD, "after {steps} steps");
                }
            }
            assert!(found > 0, "nothing came in between");
        }
    }

    #[gpui::test]
    async fn notes_safe_an_underlined_heading(cx: &mut gpui::TestAppContext) {
        let base = BASE.replace("# Beam", "Beam loads\n==========");
        let ours = base.replace("First.", "Ours.");
        let theirs = base.replace("M / W", "50 / W");
        let file = in_file(&ours, &base, &theirs);
        let fs = fs::FakeFs::new(cx.executor());
        fs.insert_tree("/notes", serde_json::json!({ "note.md": file }))
            .await;
        let note = Path::new("/notes/note.md");
        let store = Store::new("/kept".into());
        let (executor, mut kept) = (cx.executor(), Vec::new());
        settle(fs.as_ref(), &executor, &store, note, None, &mut kept)
            .await
            .unwrap();
        assert_eq!(
            fs.load(note).await.unwrap(),
            ours.replace("M / W", "50 / W")
        );
    }
}
