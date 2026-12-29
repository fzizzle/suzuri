//! Two clones of one repository that are both synced by Suzuri, with real git and a bare repository
//! in place of the remote.

use super::*;
use gpui::{TestAppContext, UpdateGlobal as _, WeakEntity};
use pretty_assertions::assert_eq;
use std::{cell::RefCell, rc::Rc};
use suzuri_kept::{KeptEvent, Store, join};

const NOTE: &str = "a note.md";
const START: &str = "# Kiln\n\nIt holds.\n\nWarm it slowly.\n\nThe door is thick.\n\nEnd.\n";

struct Clones {
    _folder: tempfile::TempDir,
    root: PathBuf,
    projects: Vec<Entity<Project>>,
    syncs: Vec<Entity<AutoSync>>,
}

fn changed(text: &str) -> String {
    START.replace("Warm it slowly.", text)
}

// The test does by hand what a second person would do between two syncs.
#[allow(clippy::disallowed_methods)]
fn git(folder: &Path, arguments: &[&str]) -> (bool, String) {
    let output = std::process::Command::new("git")
        .current_dir(folder)
        .args(arguments)
        .output()
        .expect("git runs");
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (output.status.success(), text)
}

#[gpui::test]
#[allow(clippy::disallowed_methods)]
async fn git_joins_each_note_ending_as_a_note(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let folder = tempfile::tempdir().expect("a folder");
    let fs = fs::RealFs::new(None, cx.executor());
    let apart = notes::NotesApart::new(fs.as_ref(), None)
        .await
        .expect("attributes");
    assert!(git(folder.path(), &["init", "-q"]).0);
    for name in ["a.md", "a.MD", "a.QmD", "a.Markdown", "a.study", "a.mdx"] {
        let checked = std::process::Command::new("git")
            .current_dir(folder.path())
            .envs(apart.environment())
            .args(["check-attr", "merge", "--", name])
            .output()
            .expect("git runs");
        assert!(checked.status.success());
        assert_eq!(
            String::from_utf8_lossy(&checked.stdout)
                .trim()
                .ends_with(": suzuri"),
            suzuri_kept::is_markdown(Path::new(name)),
            "{name}"
        );
    }
}

impl Clones {
    async fn new(cx: &mut TestAppContext) -> Self {
        cx.executor().allow_parking();
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path().canonicalize().expect("its path");
        let fs = fs::RealFs::new(None, cx.executor());
        cx.update(|cx| {
            let settings_store = settings::SettingsStore::test(cx);
            cx.set_global(settings_store);
            project::trusted_worktrees::init(Default::default(), cx);
            settings::SettingsStore::update_global(cx, |store, cx| {
                store
                    .set_user_settings(r#"{"session":{"trust_all_worktrees":true}}"#, cx)
                    .expect("valid settings");
            });
            KeptVersions::init(root.join("kept"), fs.clone(), cx);
        });
        let done = |folder: &Path, arguments: &[&str]| {
            let (is_done, _) = git(folder, arguments);
            assert!(is_done, "git {arguments:?}");
        };
        done(&root, &["init", "-q", "--bare", "-b", "main", "remote.git"]);
        for name in ["one", "two"] {
            done(&root, &["clone", "-q", "remote.git", name]);
            let clone = root.join(name);
            for (key, value) in [
                ("user.name", name),
                ("user.email", "test@example.com"),
                ("pull.rebase", "false"),
                (ENABLED_KEY, "true"),
            ] {
                done(&clone, &["config", key, value]);
            }
            if name == "one" {
                done(&clone, &["checkout", "-q", "-b", "main"]);
                std::fs::write(clone.join(NOTE), START).expect("write");
                done(&clone, &["add", "-A"]);
                done(&clone, &["commit", "-qm", "Start"]);
                done(&clone, &["push", "-q", "-u", "origin", "main"]);
            }
        }
        let mut this = Self {
            _folder: folder,
            root,
            projects: Vec::new(),
            syncs: Vec::new(),
        };
        for clone in 0..2 {
            let folder = this.folder(clone);
            let project = Project::test(fs.clone(), [folder.as_path()], cx).await;
            this.projects.push(project.clone());
            let sync = cx.new(|cx| AutoSync::new(project, WeakEntity::new_invalid(), cx));
            this.syncs.push(sync);
        }
        this.wait(cx, "both are synced", |this, cx| {
            this.syncs.iter().all(|sync| {
                sync.read_with(cx, |sync, _| {
                    let is_done = |state: &RepositorySync| {
                        state.enabled && state.pending.is_none() && state.running.is_none()
                    };
                    sync.repositories.values().any(is_done)
                })
            })
        });
        this
    }

    fn folder(&self, clone: usize) -> PathBuf {
        self.root.join(["one", "two"][clone])
    }

    fn note(&self, clone: usize) -> PathBuf {
        self.folder(clone).join(NOTE)
    }

    fn file(&self, clone: usize) -> String {
        let note = self.note(clone);
        // Git takes a file away for a moment before it writes it anew.
        let start = std::time::Instant::now();
        while start.elapsed() < Duration::from_secs(30) {
            match std::fs::read_to_string(&note) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    std::thread::sleep(Duration::from_millis(5))
                }
                text => return text.expect("read"),
            }
        }
        panic!("the note is gone");
    }

    fn write(&self, clone: usize, text: &str) {
        std::fs::write(self.note(clone), text).expect("write");
    }

    fn remote(&self) -> String {
        let (_, text) = git(
            &self.root,
            &["--git-dir", "remote.git", "show", &format!("main:{NOTE}")],
        );
        format!("{text}\n")
    }

    fn commits(&self) -> usize {
        let counted = git(
            &self.root,
            &["--git-dir", "remote.git", "rev-list", "--count", "main"],
        );
        counted.1.parse().expect("a number")
    }

    fn sync(&self, clone: usize, cx: &mut TestAppContext) {
        self.syncs[clone].update(cx, |sync, cx| {
            let ids: Vec<_> = sync.repositories.iter().collect();
            let enabled = ids.iter().find(|(_, state)| state.enabled);
            let id = *enabled.expect("it is synced").0;
            sync.request(id, Trigger::Manual, Duration::ZERO, cx)
        });
    }

    fn is_paused(&self, clone: usize, cx: &TestAppContext) -> bool {
        self.syncs[clone].read_with(cx, |sync, _| {
            let mut states = sync.repositories.values();
            states.any(|state| state.paused == Some(Pause::Conflict))
        })
    }

    #[track_caller]
    fn wait(
        &self,
        cx: &mut TestAppContext,
        what: &str,
        is_done: impl Fn(&Self, &mut TestAppContext) -> bool,
    ) {
        self.wait_by(Duration::from_secs(1), cx, what, is_done);
    }

    /// In all this lets less time go by than a sync waits after a change, so that none begins.
    #[track_caller]
    fn wait_before_a_sync(
        &self,
        cx: &mut TestAppContext,
        what: &str,
        is_done: impl Fn(&Self, &mut TestAppContext) -> bool,
    ) {
        self.wait_by(Duration::from_millis(10), cx, what, is_done);
    }

    #[track_caller]
    fn wait_by(
        &self,
        step: Duration,
        cx: &mut TestAppContext,
        what: &str,
        is_done: impl Fn(&Self, &mut TestAppContext) -> bool,
    ) {
        for _ in 0..400 {
            cx.executor().advance_clock(step);
            cx.run_until_parked();
            if is_done(self, cx) {
                return;
            }
            // Git and the file watcher run in real time.
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("timed out waiting until {what}");
    }

    async fn open(&self, clone: usize, cx: &mut TestAppContext) -> Vec<(String, String)> {
        let (store, fs) = cx
            .update(|cx| KeptVersions::store(cx))
            .expect("there is a store");
        // As after a restart.
        drop(store);
        let store = Store::new(self.root.join("kept"));
        let questions = store.questions(fs.as_ref(), &self.note(clone)).await;
        let questions = questions.expect("they can be read");
        let text = &questions.text;
        let open = questions.open.iter();
        open.map(|question| {
            assert!(question.written.is_some());
            (text[question.place.clone()].into(), question.theirs.clone())
        })
        .collect()
    }

    /// Until nothing comes any more from either, and longer.
    fn come_to_rest(&self, cx: &mut TestAppContext) {
        let mut last = (0, 0);
        self.wait(cx, "both are at rest", |this, _| {
            this.file(0) == this.file(1) && this.file(0) == this.remote()
        });
        for _ in 0..60 {
            cx.executor().advance_clock(Duration::from_secs(30));
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(25));
            let commits = self.commits();
            last = match commits == last.0 {
                true => (commits, last.1 + 1),
                false => (commits, 0),
            };
        }
        assert!(last.1 > 20, "a commit without end");
        assert_eq!(self.file(0), self.file(1));
        assert_eq!(self.file(0), self.remote());
        assert!(!join::has_marks(&self.file(0)));
    }
}

/// Neither of the notes is open.
#[gpui::test]
async fn a_paragraph_changed_in_both_clones_is_asked_about(cx: &mut TestAppContext) {
    let clones = Clones::new(cx).await;
    let config = std::fs::read_to_string(clones.folder(1).join(".git/config")).expect("read");
    let (first, second) = (
        changed("Warm it for a day."),
        changed("Warm it until noon."),
    );
    clones.write(0, &first);
    clones.wait(cx, "the first is pushed", |this, _| this.remote() == first);
    clones.write(1, &second);
    clones.wait(cx, "the second is pushed", |this, _| {
        this.remote() == second
    });
    clones.sync(0, cx);
    clones.come_to_rest(cx);
    assert_eq!(clones.file(0), second);
    let asked = vec![("Warm it until noon.".into(), "Warm it for a day.".into())];
    assert_eq!(clones.open(1, cx).await, asked);
    assert_eq!(clones.open(0, cx).await, []);
    assert_eq!(clones.commits(), 4, "the start, one of each, and the join");
    let after = std::fs::read_to_string(clones.folder(1).join(".git/config")).expect("read");
    assert_eq!(after, config);

    // The other computer writes on at the paragraph that is asked about here.
    let third = changed("Leave it cold.");
    clones.write(0, &third);
    clones.wait(cx, "the third is pushed", |this, _| this.remote() == third);
    clones.sync(1, cx);
    clones.come_to_rest(cx);
    let (store, fs) = cx
        .update(|cx| KeptVersions::store(cx))
        .expect("there is a store");
    let note = clones.note(1);
    let opened = store.opened(fs.as_ref(), &note, &third, &third).await;
    opened.expect("the note is opened");
    assert_eq!(clones.open(1, cx).await, []);
    let versions = store.versions(fs.as_ref(), &note).await;
    let versions = versions.expect("they are listed");
    let mut kept = versions
        .iter()
        .map(|kept| std::fs::read_to_string(&kept.path).expect("read"));
    assert!(kept.any(|text| text == first));
}

/// As if both had been typing on a train, and now come to the net at once.
#[gpui::test]
async fn both_clones_sync_at_the_same_moment(cx: &mut TestAppContext) {
    let clones = Clones::new(cx).await;
    let (first, second) = (
        changed("Warm it for a day."),
        changed("Warm it until noon."),
    );
    clones.write(0, &first);
    clones.write(1, &second);
    clones.sync(0, cx);
    clones.sync(1, cx);
    clones.wait(cx, "both know of it", |this, _| {
        this.commits() == 4 && this.file(0) == this.file(1)
    });
    clones.come_to_rest(cx);
    let (one, two) = (clones.open(0, cx).await, clones.open(1, cx).await);
    assert_eq!(one.len() + two.len(), 1, "the later one asks");
}

/// A page follows its file, and both versions stand in that for a moment.
#[gpui::test]
async fn a_page_that_is_open_shows_nothing_of_the_marks(cx: &mut TestAppContext) {
    let clones = Clones::new(cx).await;
    join_with_an_open_page(&clones, None, cx).await;
}

/// Git writes the note with both versions, and then the other files. One that is large, or that it
/// has to fetch first, can take minutes.
#[gpui::test]
async fn a_page_shows_nothing_of_the_marks_however_long_git_takes(cx: &mut TestAppContext) {
    let clones = Clones::new(cx).await;
    let (folder, hold) = (clones.folder(1), clones.root.join("hold"));
    let slowly = "while [ -e ../hold ]; do sleep 0.01; done; cat";
    assert!(git(&folder, &["config", "filter.slow.smudge", slowly]).0);
    std::fs::write(folder.join(".git/info/attributes"), "*.bin filter=slow\n").expect("write");
    std::fs::write(&hold, "").expect("write");
    std::fs::write(clones.folder(0).join("figure.bin"), "A figure.").expect("write");
    join_with_an_open_page(&clones, Some(&hold), cx).await;
}

/// Git stops after the note as long as there is a file at `hold`.
async fn join_with_an_open_page(clones: &Clones, hold: Option<&Path>, cx: &mut TestAppContext) {
    let (first, second) = (
        changed("Warm it for a day."),
        changed("Warm it until noon."),
    );
    let open = clones.projects[1].update(cx, |project, cx| {
        project.open_local_buffer(clones.note(1), cx)
    });
    let page = open.await.expect("it is opened");
    let seen = Rc::new(RefCell::new(Vec::new()));
    let told = Rc::new(RefCell::new(Vec::new()));
    let _subscriptions = cx.update(|cx| {
        let (seen, told) = (seen.clone(), told.clone());
        let kept_versions = KeptVersions::global(cx).expect("there are kept versions");
        [
            cx.observe(&page, move |page, cx| {
                seen.borrow_mut().push(page.read(cx).text())
            }),
            cx.subscribe(&kept_versions, move |_, event, _| {
                told.borrow_mut().push(match event {
                    KeptEvent::Kept(kept) => format!("kept {:?}", kept.why()),
                    KeptEvent::Asked { .. } => "asked".to_string(),
                    _ => "something else".to_string(),
                })
            }),
        ]
    });
    clones.write(0, &first);
    clones.wait(cx, "the first is pushed", |this, _| this.remote() == first);
    clones.write(1, &second);
    // The change that this test makes in the file is not one of the page. Unless the page has it
    // first, it is told of after the join.
    clones.wait_before_a_sync(cx, "the page has followed", |_, cx| {
        page.read_with(cx, |page, _| page.text() == second)
    });
    if let Some(hold) = hold {
        clones.wait(cx, "git has stopped after the note", |this, _| {
            join::is_between_versions(&this.file(1))
        });
        for _ in 0..60 {
            cx.executor().advance_clock(Duration::from_secs(1));
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(join::is_between_versions(&clones.file(1)));
        page.read_with(cx, |page, _| assert_eq!(page.text(), second));
        std::fs::remove_file(hold).expect("remove");
    }
    clones.wait(cx, "the second is pushed", |this, _| {
        this.remote() == second
    });
    clones.sync(0, cx);
    clones.come_to_rest(cx);
    page.read_with(cx, |page, _| assert_eq!(page.text(), second));
    assert!(seen.borrow().contains(&second));
    assert!(!seen.borrow().iter().any(|text| join::has_marks(text)));
    // Of the join there is nothing to tell but the question.
    assert_eq!(*told.borrow(), ["kept Some(GaveWay)", "asked"]);
}

/// The notes can be in a folder that is only a link to where they are.
#[cfg(unix)]
#[gpui::test]
async fn a_linked_folder_is_asked_about_by_its_own_name(cx: &mut TestAppContext) {
    let mut clones = Clones::new(cx).await;
    let link = clones.root.join("link");
    std::os::unix::fs::symlink(clones.folder(1), &link).expect("a link");
    let fs = fs::RealFs::new(None, cx.executor());
    let project = Project::test(fs, [link.as_path()], cx).await;
    clones.syncs[1] = cx.new(|cx| AutoSync::new(project, WeakEntity::new_invalid(), cx));
    let (first, second) = (
        changed("Warm it for a day."),
        changed("Warm it until noon."),
    );
    clones.write(0, &first);
    clones.wait(cx, "the first is pushed", |this, _| this.remote() == first);
    clones.write(1, &second);
    clones.wait(cx, "the second is pushed", |this, _| {
        this.remote() == second
    });
    let (store, fs) = cx
        .update(|cx| KeptVersions::store(cx))
        .expect("there is a store");
    let questions = store.questions(fs.as_ref(), &link.join(NOTE)).await;
    assert_eq!(questions.expect("they can be read").open.len(), 1);
}

/// What somebody does with git themselves is theirs.
#[gpui::test]
async fn a_merge_that_was_begun_by_hand_is_left_alone(cx: &mut TestAppContext) {
    let clones = Clones::new(cx).await;
    let (first, second) = (
        changed("Warm it for a day."),
        changed("Warm it until noon."),
    );
    clones.write(0, &first);
    clones.wait(cx, "the first is pushed", |this, _| this.remote() == first);
    // No sync comes in between.
    let folder = clones.folder(1);
    clones.write(1, &second);
    assert!(git(&folder, &["commit", "-qam", "By hand"]).0);
    let (is_clean, _) = git(&folder, &["pull", "-q", "origin", "main"]);
    assert!(!is_clean);
    let marks = clones.file(1);
    assert!(join::has_marks(&marks));
    clones.wait(cx, "the sync waits", |this, cx| this.is_paused(1, cx));
    assert_eq!(clones.file(1), marks);
    assert_eq!(clones.open(1, cx).await, []);
    assert_eq!(clones.remote(), first);
}

/// The version from here stays in the file, so there is nothing to see of the merge but that it is
/// not over.
#[gpui::test]
async fn a_merge_is_ended_if_suzuri_was_ended_before_the_commit(cx: &mut TestAppContext) {
    let clones = Clones::new(cx).await;
    let (first, second) = (
        changed("Warm it for a day."),
        changed("Warm it until noon."),
    );
    clones.write(0, &first);
    clones.wait(cx, "the first is pushed", |this, _| this.remote() == first);
    let folder = clones.folder(1);
    clones.write(1, &second);
    assert!(git(&folder, &["commit", "-qam", "By hand"]).0);
    assert!(!git(&folder, &["pull", "-q", "origin", "main"]).0);
    clones.write(1, &second);
    assert!(git(&folder, &["add", "-A"]).0);
    assert_eq!(git(&folder, &["status", "--porcelain"]).1, "");
    clones.sync(1, cx);
    clones.wait(cx, "it is pushed", |this, _| this.remote() == second);
}
