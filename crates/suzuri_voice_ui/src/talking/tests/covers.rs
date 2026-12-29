//! A student covers a step, or several, and asks for a hint.

use markdown_live_preview::{
    LayerOwner, dismiss_page_layer, is_partly_off_page, reading::ToggleReadingMode,
};
use pretty_assertions::assert_eq;

use super::*;

const STEPS: &str = "\
# Beam

A beam rests on two walls.

## Question 1

How long is it?

**Step 1, measure it.** Take a rule.

It is hidden-1 long, see [[Method]].

**Step 2, weigh it.** Take a scale.

It is open-2 heavy.

**Step 3, say it.** In words.

That is hidden-3 in all.

It is hidden-4 more.

## Question 2

What does it cost?
";

const ALL_STATES: [&str; 4] = ["covered", "unsaved", "itself", "covered before"];

async fn in_linked_folder(cx: &mut TestAppContext, ways: &[(&str, &str, &str)]) {
    check_linked_folder(cx, ways, &ALL_STATES, None).await;
}

async fn check_linked_folder(
    cx: &mut TestAppContext,
    ways: &[(&str, &str, &str)],
    states: &[&str],
    reports: Option<Reports>,
) {
    use fs::Fs as _;
    use project::ProjectPath;
    use util::rel_path::rel_path;

    let mut first = true;
    for &(way, from, to) in ways {
        let folder = if matches!(way, "inside" | "outside" | "target moved") {
            path!("/notes/deep")
        } else {
            path!("/shared")
        };
        for &state in states {
            if state == "covered before" && !matches!(way, "moved in" | "target moved outside") {
                continue;
            }
            if !first {
                cx.update(|cx| cx.remove_global::<Voice>());
            }
            first = false;
            let mut desk = with_keys(cx).await;
            let edited = matches!(state, "covered with edit" | "covered with autosave");
            if state == "covered with edit" {
                set_user_settings(json!({"autosave": "off"}), desk.cx);
            }
            let fs = desk.desk.file_system.clone();
            let links = format!("See [[Beam]], [one]({to}), [two](deep/Beam.md) and [[Note]].");
            let beam = STEPS.replace("What does it cost?", &links);
            fs.insert_tree(folder, json!({"x.txt": ""})).await;
            fs.insert_tree(path!("/away"), json!({"x.txt": ""})).await;
            fs.insert_tree(path!("/notes/plain"), json!({"x.txt": ""}))
                .await;
            let link = Path::new(path!("/notes/linked"));
            fs.insert_symlink(link, folder.into()).await;
            let real = |name: &str| match name.strip_prefix("linked/") {
                Some(rest) => Path::new(folder).join(rest),
                None => Path::new(path!("/notes")).join(name),
            };
            if !from.is_empty() {
                fs.insert_file(real(from), beam.as_bytes().to_vec()).await;
            }
            desk.wait(2);
            let project = desk.update_workspace(|workspace, _, _| workspace.project().clone());
            let worktree_id = project.read_with(desk.cx, |project, cx| {
                project.worktrees(cx).next().unwrap().read(cx).id()
            });
            let path = |name: &str| ProjectPath {
                worktree_id,
                path: rel_path(name).into(),
            };
            if from.is_empty() {
                let (_, text) = desk.open_unsaved().await;
                text.update(desk.cx, |text, cx| {
                    text.edit([(0..0, beam.as_str())], None, cx)
                });
                project
                    .update(desk.cx, |project, cx| {
                        project.save_buffer_as(text, path(to), cx)
                    })
                    .await
                    .unwrap();
            } else {
                desk.note = desk.desk.open(from, desk.cx).await;
                if edited {
                    desk.change("two walls.", "two walls. Mine.");
                }
                if matches!(
                    state,
                    "covered before"
                        | "covered with edit"
                        | "covered with autosave"
                        | "covered with change"
                ) {
                    desk.read();
                    desk.cover("Step 1");
                }
                if edited {
                    desk.note.read_with(desk.cx, |note, cx| {
                        let page = note.buffer().read(cx).as_singleton().unwrap();
                        assert!(page.read(cx).has_unsaved_edits(), "edit before move");
                        assert!(note.text(cx).contains("two walls. Mine."));
                    });
                    assert_eq!(fs.load(&real(from)).await.unwrap(), beam);
                }
                match way {
                    "outside" => fs
                        .rename(&real(from), &real(to), Default::default())
                        .await
                        .unwrap(),
                    "target moved" | "target moved outside" | "became a link" => {
                        let old = if way.starts_with("target moved") {
                            Path::new(folder)
                        } else {
                            Path::new(path!("/notes/plain"))
                        };
                        let new = Path::new(path!("/away/new"));
                        if reports.is_some() {
                            fs.pause_events();
                        }
                        let original = if edited {
                            Some(
                                fs.metadata(&old.join("Beam.md"))
                                    .await
                                    .unwrap()
                                    .unwrap()
                                    .inode,
                            )
                        } else {
                            None
                        };
                        fs.rename(old, new, Default::default()).await.unwrap();
                        if let Some(original) = original {
                            assert_eq!(
                                original,
                                fs.metadata(&new.join("Beam.md"))
                                    .await
                                    .unwrap()
                                    .unwrap()
                                    .inode
                            );
                        }
                        if state.ends_with("with change") {
                            let changed = beam.replace("two walls.", "three walls.");
                            fs.write(&new.join("Beam.md"), changed.as_bytes())
                                .await
                                .unwrap();
                        }
                        if way.starts_with("target moved") {
                            fs.remove_file(link, Default::default()).await.unwrap();
                            if reports == Some(Reports::Separate) {
                                fs.unpause_events_and_flush();
                                desk.cx.run_until_parked();
                                assert!(
                                    desk.note.read_with(desk.cx, |note, cx| {
                                        let page = note.buffer().read(cx).as_singleton().unwrap();
                                        page.read(cx).file().unwrap().disk_state().is_deleted()
                                    }),
                                    "missing link was reported before its return, {state}"
                                );
                            }
                            fs.insert_symlink(link, new.into()).await;
                            if reports == Some(Reports::Together) {
                                fs.unpause_events_and_flush();
                            }
                        } else {
                            fs.insert_symlink(old, new.into()).await;
                        }
                    }
                    _ => {
                        let (old, new) = if way == "folder" {
                            ("plain", "linked/plain")
                        } else {
                            (from, to)
                        };
                        project
                            .update(desk.cx, |p, cx| {
                                let entry = p.entry_for_path(&path(old), cx).unwrap().id;
                                p.rename_entry(entry, path(new), cx)
                            })
                            .await
                            .unwrap();
                        if way == "saved" {
                            let text = desk.note.read_with(desk.cx, |note, cx| {
                                note.buffer().read(cx).as_singleton().unwrap()
                            });
                            text.update(desk.cx, |text, cx| {
                                text.edit([(0..0, "Mine. ")], None, cx)
                            });
                            project
                                .update(desk.cx, |p, cx| p.save_buffer(text, cx))
                                .await
                                .unwrap();
                        }
                    }
                }
            }
            desk.wait(3);
            let case = format!("{way} in {folder}, {state}, {reports:?}");
            if state.ends_with("with change") || edited {
                let target = Path::new(path!("/away/new/Beam.md"));
                let disk = fs.load(target).await.unwrap();
                let (text, unsaved, dirty, changed, read) =
                    desk.note.read_with(desk.cx, |note, cx| {
                        let page = note.buffer().read(cx).as_singleton().unwrap();
                        let page = page.read(cx);
                        (
                            note.text(cx),
                            page.has_unsaved_edits(),
                            page.is_dirty(),
                            page.link_changed,
                            page.read_link_target.clone(),
                        )
                    });
                let case = format!(
                    "{case}, unsaved={unsaved}, dirty={dirty}, changed={changed}, read={read:?}, disk={disk:?}"
                );
                if edited {
                    let mine = beam.replace("two walls.", "two walls. Mine.");
                    assert_eq!(text, mine, "{case}");
                    if state == "covered with edit" {
                        assert!(unsaved, "{case}");
                    }
                    if unsaved {
                        assert_eq!(disk, beam, "{case}");
                    } else {
                        assert_eq!(disk, mine, "{case}");
                        assert_eq!(read.as_deref(), Some(target), "{case}");
                    }
                    assert!(fs.metadata(&real(from)).await.unwrap().is_none(), "{case}");
                } else {
                    assert_eq!(text, beam.replace("two walls.", "three walls."), "{case}");
                    assert_eq!(disk, text, "{case}");
                    assert!(!unsaved && !dirty && !changed, "{case}");
                    assert_eq!(read.as_deref(), Some(target), "{case}");
                }
                assert_eq!(
                    fs.canonicalize(&link.join("Beam.md")).await.unwrap(),
                    PathBuf::from(path!("/away/new/Beam.md")),
                    "{case}"
                );
            }
            match state {
                "unsaved" => desk.change("hidden-1", "private-edit"),
                "uncovered with change" => desk.read(),
                "covered before"
                | "covered with edit"
                | "covered with autosave"
                | "covered with change" => {
                    assert!(desk.note.read_with(desk.cx, |n, _| is_partly_off_page(n)))
                }
                _ => {
                    desk.read();
                    desk.cover("Step 1");
                }
            }
            if state != "itself" {
                desk.note = desk.desk.open_text("Reading.md", &links, desk.cx).await;
            }
            desk.write("Why?");
            let sent = format!("{}{}", desk.opening(), desk.question());
            if state == "uncovered with change" {
                assert!(
                    sent.contains("three walls.") && sent.contains("hidden-1"),
                    "{case}: {sent}"
                );
            } else {
                assert!(
                    !sent.contains("hidden-1") && (!edited || !sent.contains("Mine.")),
                    "{case}: {sent}"
                );
            }
            assert!(sent.contains("The plate cools."), "{case}: {sent}");
            assert_eq!(sent.contains("private-edit"), state == "unsaved", "{case}");
            assert_eq!(
                sent.matches("A beam rests").count(),
                usize::from(!state.starts_with("covered")),
                "{case}"
            );
            desk.cx.update(|window, _| window.remove_window());
            desk.cx.run_until_parked();
        }
    }
}

#[gpui::test]
async fn linked_folder_created(cx: &mut TestAppContext) {
    in_linked_folder(
        cx,
        &[
            ("created", "", "linked/Beam.md"),
            ("renamed", "linked/Old.md", "linked/Beam.md"),
            ("outside", "linked/Old.md", "linked/Beam.md"),
        ],
    )
    .await;
}

#[gpui::test]
async fn linked_folder_moves(cx: &mut TestAppContext) {
    in_linked_folder(
        cx,
        &[
            ("moved in", "Beam.md", "linked/Beam.md"),
            ("inside", "Beam.md", "linked/Beam.md"),
            ("saved", "Old.md", "linked/Beam.md"),
            ("folder", "plain/Beam.md", "linked/plain/Beam.md"),
            ("moved out", "linked/Beam.md", "Beam.md"),
        ],
    )
    .await;
}

#[gpui::test]
async fn linked_folder_changes(cx: &mut TestAppContext) {
    in_linked_folder(
        cx,
        &[
            ("became a link", "plain/Beam.md", "plain/Beam.md"),
            ("target moved", "linked/Beam.md", "linked/Beam.md"),
            ("target moved outside", "linked/Beam.md", "linked/Beam.md"),
        ],
    )
    .await;
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Reports {
    Together,
    Separate,
}

async fn outside(cx: &mut TestAppContext, state: &str) {
    for reports in [Reports::Together, Reports::Separate] {
        if reports == Reports::Separate {
            cx.update(|cx| cx.remove_global::<Voice>());
        }
        check_linked_folder(
            cx,
            &[("target moved outside", "linked/Beam.md", "linked/Beam.md")],
            &[state],
            Some(reports),
        )
        .await;
    }
}

#[gpui::test]
async fn target_moved_outside_covered(cx: &mut TestAppContext) {
    outside(cx, "covered").await;
}

#[gpui::test]
async fn target_moved_outside_unsaved(cx: &mut TestAppContext) {
    outside(cx, "unsaved").await;
}

#[gpui::test]
async fn target_moved_outside_itself(cx: &mut TestAppContext) {
    outside(cx, "itself").await;
}

#[gpui::test]
async fn target_moved_outside_covered_before(cx: &mut TestAppContext) {
    outside(cx, "covered before").await;
}

#[gpui::test]
async fn target_moved_outside_covered_with_edit(cx: &mut TestAppContext) {
    outside(cx, "covered with edit").await;
}

#[gpui::test]
async fn target_moved_outside_covered_with_autosave(cx: &mut TestAppContext) {
    outside(cx, "covered with autosave").await;
}

#[gpui::test]
async fn target_moved_outside_covered_with_change(cx: &mut TestAppContext) {
    outside(cx, "covered with change").await;
}

#[gpui::test]
async fn target_moved_outside_uncovered_with_change(cx: &mut TestAppContext) {
    outside(cx, "uncovered with change").await;
}

async fn with_keys(cx: &mut TestAppContext) -> Desk<'_> {
    let desk = Desk::new(cx).await;
    let fs = desk.desk.file_system.clone();
    desk.cx.update(|_, cx| {
        suzuri_kept::KeptVersions::init(path!("/kept").into(), fs, cx);
        let keys = settings::KeymapFile::load_asset_allow_partial_failure(
            settings::DEFAULT_KEYMAP_PATH,
            cx,
        );
        cx.bind_keys(keys.expect("the shipped keys are read"));
    });
    desk
}

/// It is read, and nobody has asked anything yet.
async fn steps(cx: &mut TestAppContext) -> Desk<'_> {
    let mut desk = with_keys(cx).await;
    let method = "A linked-secret way.\n";
    desk.desk.open_text("Method.md", method, desk.cx).await;
    desk.note = desk.desk.open_text("Beam.md", STEPS, desk.cx).await;
    desk.read();
    desk
}

async fn through_a_third_note(cx: &mut TestAppContext, covered: bool) {
    let mut desk = with_keys(cx).await;
    let fs = desk.desk.file_system.clone();
    let beam = path!("/notes/Beam.md");
    fs.insert_file(beam, STEPS.as_bytes().to_vec()).await;
    fs.insert_symlink(path!("/notes/Twin.md"), beam.into())
        .await;
    desk.wait(2);
    desk.note = desk.desk.open("Twin.md", desk.cx).await;
    let first = desk.note.clone();
    let links = if covered {
        desk.read();
        desk.cover("Step 1");
        "See [[Beam]] and [[Note]].\n"
    } else {
        desk.change("hidden-1", "private-edit");
        "See [[Other]] and [[Note]].\n"
    };
    desk.note = desk.desk.open_text("Reading.md", links, desk.cx).await;
    desk.redirect_link().await;
    if covered {
        assert!(first.read_with(desk.cx, |n, _| is_partly_off_page(n)));
    } else {
        assert!(first.read_with(desk.cx, |n, cx| n.text(cx).contains("private-edit")));
    }
    desk.write("Why?");
    let sent = format!("{}{}", desk.opening(), desk.question());
    assert!(sent.contains("The plate cools."), "{sent}");
    assert!(
        !sent.contains("hidden-1") && !sent.contains("private-edit"),
        "{sent}"
    );
    if !covered {
        assert!(sent.contains("The rod is long."), "{sent}");
    }
}

#[gpui::test]
async fn link_changes_while_a_step_is_covered(cx: &mut TestAppContext) {
    through_a_third_note(cx, true).await;
}

#[gpui::test]
async fn link_changes_while_edits_are_unsaved(cx: &mut TestAppContext) {
    through_a_third_note(cx, false).await;
}

impl Desk<'_> {
    fn read(&mut self) {
        let is_read = |note: &Editor, _: &App| markdown_live_preview::reading::is_reading(note);
        if !self.note.read_with(self.cx, is_read) {
            self.cx.dispatch_action(ToggleReadingMode);
        }
        self.settle();
    }

    fn settle(&mut self) {
        for _ in 0..6 {
            draw(self.cx);
        }
    }

    fn cover(&mut self, step: &str) {
        self.put_cursor(step);
        self.cx.dispatch_action(suzuri_paper::CoverThisStep);
        self.settle();
        let is_covered = |note: &Editor, _: &App| is_partly_off_page(note);
        assert!(self.note.read_with(self.cx, is_covered));
    }

    fn lift_covers(&mut self) {
        let note = self.note.clone();
        self.cx.update(|window, cx| {
            dismiss_page_layer(&note, LayerOwner::Paper, window, cx);
        });
        self.settle();
        let is_covered = |note: &Editor, _: &App| is_partly_off_page(note);
        assert!(!self.note.read_with(self.cx, is_covered));
    }

    fn opening(&self) -> String {
        text_of(&self.session().opening.message)
    }

    fn question(&self) -> String {
        self.asked().pop().expect("it was asked").1
    }
}

fn line(text: &str) -> usize {
    let before = STEPS.split(text).next().expect("it is in the note");
    before.matches('\n').count() + 1
}

#[gpui::test]
async fn covered_steps_stay_out_of_the_opening(cx: &mut TestAppContext) {
    let mut desk = steps(cx).await;
    desk.cover("Step 1");
    desk.cover("Step 3");
    desk.write("Can you give me a hint?");
    assert_eq!((desk.sessions(), desk.questions()), (1, 1));
    let opening = desk.opening();
    for hidden in ["hidden", "linked-secret", "Take a rule", "In words"] {
        assert!(!opening.contains(hidden), "{opening}");
    }
    // What stands around it goes, each line with its own number.
    for shown in ["Step 2", "open-2", "Question 2"] {
        let wanted = format!("{}| ", line(shown));
        assert!(
            opening
                .lines()
                .any(|it| it.starts_with(&wanted) && it.contains(shown)),
            "{shown} missing in {opening}"
        );
    }
    // The page shows the name of a covered step too.
    let (from, to) = (line("Step 1"), line("hidden-1"));
    for wanted in [
        format!("{from}| **Step 1, measure it.** [Covered]\n"),
        format!("{to}| [Covered]\n"),
    ] {
        assert!(opening.contains(&wanted), "{opening}");
    }
    let question = desk.question();
    let wanted = format!(
        "Covered: lines {from} to {to}, lines {} to {}.",
        line("Step 3"),
        line("hidden-4")
    );
    assert!(question.contains(&wanted), "{question}");
    assert!(!question.contains("hidden"), "{question}");

    // The answer points at what shows, and not at what is covered.
    desk.answer(&format!("@at {}\nLook here.\n", line("open-2")));
    assert_eq!(desk.beside(), "It is open-2 heavy.");
    desk.write("And there?");
    desk.answer(&format!("@at {to}\nLook here.\n"));
    assert!(!desk.beside().contains("hidden"));
    assert!(desk.is_talking());
}

#[gpui::test]
async fn a_cover_counts_from_the_next_question(cx: &mut TestAppContext) {
    let mut desk = steps(cx).await;
    desk.write("Why?");
    assert!(desk.opening().contains("hidden-1"));
    desk.answer("Because.\n");

    desk.cover("Step 1");
    desk.write("Can you give me a hint?");
    let question = desk.question();
    let row = line("hidden-1");
    assert!(
        question.contains(&format!("Covered: lines {} to {row}.", row - 2))
            && !question.contains("hidden"),
        "{question}"
    );
    assert!(!question.contains("gone"), "{question}");
    desk.answer(&format!("@at {}\nLook here.\n", line("open-2")));
    assert_eq!(desk.beside(), "It is open-2 heavy.");

    desk.lift_covers();
    desk.write("Was I right?");
    let question = desk.question();
    assert!(question.contains("It is hidden-1 long"), "{question}");
    assert!(!question.contains("Covered"), "{question}");
    desk.answer(&format!("@at {row}\nIt stands here.\n"));
    assert!(desk.beside().contains("hidden-1"));
    assert_eq!(desk.sessions(), 1);
}

#[gpui::test]
async fn what_is_selected_or_changed_under_a_cover_stays_here(cx: &mut TestAppContext) {
    let mut desk = steps(cx).await;
    desk.cover("Step 1");
    desk.write("Why?");
    desk.answer("Because.\n");
    let view = desk.note.update_in(desk.cx, |note, window, cx| {
        let text = note.text(cx);
        let start = text.find("Take a rule").expect("above the cover");
        let end = text.find(" long").expect("under the cover");
        let range = multi_buffer::MultiBufferOffset(start)..multi_buffer::MultiBufferOffset(end);
        note.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
            selections.select_ranges([range])
        });
        crate::gather::note_view(note, None, cx)
    });
    assert!(!view.text.contains("hidden-1"), "{view:?}");
    assert!(view.situation.selected.is_none(), "{view:?}");

    // As when the file changes on the disk.
    let note = desk.note.clone();
    desk.cx.update(|_, cx| {
        let buffer = note.read(cx).buffer().read(cx).as_singleton();
        let buffer = buffer.expect("a note is one file");
        buffer.update(cx, |buffer, cx| {
            let start = buffer.text().find("hidden-1").expect("it is in the note");
            buffer.edit([(start..start + "hidden-1".len(), "hidden-9")], None, cx)
        });
    });
    desk.settle();
    assert!(
        desk.note
            .read_with(desk.cx, |note, _| is_partly_off_page(note))
    );
    desk.write("And now?");
    let question = desk.question();
    assert!(!question.contains("hidden"), "{question}");
}

/// The same note in a second column, where the cover is laid.
#[gpui::test]
async fn a_cover_in_another_view_is_a_cover_here(cx: &mut TestAppContext) {
    let mut desk = steps(cx).await;
    let left = desk.active_pane();
    let first = desk.note.clone();
    desk.split();
    desk.note = desk.desk.open("Beam.md", desk.cx).await;
    assert_ne!(desk.note, first);
    desk.read();
    desk.cover("Step 1");
    desk.go_to(&left);
    desk.note = first;
    desk.settle();
    desk.write("Can you give me a hint?");
    let sent = format!("{}{}", desk.opening(), desk.question());
    assert!(
        !sent.contains("hidden-1") && !sent.contains("linked-secret"),
        "{sent}"
    );
    let wanted = format!("to {}.", line("hidden-1"));
    assert!(sent.contains(&wanted) && sent.contains("open-2"), "{sent}");
}

/// The note is being read for the talk when the cover comes down.
#[gpui::test]
async fn a_cover_laid_while_the_note_is_read_counts(cx: &mut TestAppContext) {
    let mut desk = steps(cx).await;
    desk.put_cursor("Step 1");
    let (note, view) = (desk.note.clone(), desk.desk.view.clone());
    view.update(desk.cx, |view, cx| view.write(&note, "Why?".into(), cx));
    assert_eq!(desk.sessions(), 0, "the note is still being read");
    desk.cx.dispatch_action(suzuri_paper::CoverThisStep);
    desk.settle();
    let sent = format!("{}{}", desk.opening(), desk.question());
    assert!(sent.contains("Covered: line"), "{sent}");
    assert!(
        !sent.contains("hidden-1") && !sent.contains("linked-secret"),
        "{sent}"
    );
    assert_eq!((desk.sessions(), desk.questions()), (1, 1));
}

/// Another window has its own copy of the file. Its covers lie here too as long as both say the
/// same. After that nobody knows what they cover, and nothing goes.
#[gpui::test]
async fn covers_on_another_copy_of_the_file(cx: &mut TestAppContext) {
    let mut desk = steps(cx).await;
    let (first, own) = (desk.note.clone(), desk.desk.workspace.clone());
    desk.desk.workspace = desk.open_notes_again().await;
    desk.note = desk.desk.open("Beam.md", desk.cx).await;
    let buffer = |note: &Entity<Editor>, cx: &App| note.read(cx).buffer().read(cx).as_singleton();
    assert!(
        desk.cx
            .read(|cx| buffer(&desk.note, cx) != buffer(&first, cx))
    );
    desk.read();
    desk.cover("Step 1");
    let other = desk.note.clone();
    desk.show_project(&own);
    desk.note = first.clone();
    desk.settle();

    desk.write("Can you give me a hint?");
    let sent = format!("{}{}", desk.opening(), desk.question());
    assert!(
        sent.contains("Covered: line") && !sent.contains("hidden-1"),
        "{sent}"
    );
    desk.answer("Because.\n");

    let edited = desk.cx.read(|cx| buffer(&other, cx)).expect("one file");
    edited.update(desk.cx, |buffer, cx| {
        buffer.edit([(0..0, "New.\n\n")], None, cx)
    });
    desk.settle();
    let is_covered = |note: &Editor, _: &App| is_partly_off_page(note);
    assert!(other.read_with(desk.cx, is_covered));
    desk.write("And now?");
    assert_eq!(desk.questions(), 1);
    let said = "This page is covered in another window.";
    assert_eq!(desk.notice().as_deref(), Some(said));
    assert_eq!(desk.draft(), "And now?");
}
