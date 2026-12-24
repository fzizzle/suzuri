use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use menu::{Confirm, SelectNext};
use picker::Picker;
use project::{FS_WATCH_LATENCY, Project};
use serde_json::{Value, json};
use util::{path, rel_path::rel_path};
use workspace::{MultiWorkspace, ToggleFileFinder, Workspace};

use crate::{
    FileFinderDelegate, Match, SEARCH_DEBOUNCE, WORKTREE_UPDATE_REFRESH_DEBOUNCE,
    file_finder_tests::{active_file_picker, init_test},
};

const TD2: &str = "10 Courses/FEA Finite Element Analysis/TDs/TD2";
const TD4: &str = "10 Courses/FEA Finite Element Analysis/TDs/TD4";
const TD2_EXERCISE_2: &str = "FEA TD2 Exercise 2 — Plane Stress and the Q4 Element.md";
const TD4_EXERCISE_1: &str = "FEA TD4 Exercise 1 — Three-Bar Truss under an Inclined Load.md";
const TD4_EXERCISE_2: &str = "FEA TD4 Exercise 2 — Three-Bar Truss with an Inclined Roller.md";

/// A vault with the names of a real one.
fn vault() -> Value {
    json!({
        "10 Courses": {
            "FEA Finite Element Analysis": {
                "FEA Formula Book.md": "",
                "Lectures": { "L05 — Isoparametric elements.md": "" },
                "TDs": {
                    "TD2": { TD2_EXERCISE_2: "", "solve.py": "" },
                    "TD4": { TD4_EXERCISE_1: "", TD4_EXERCISE_2: "", "truss.svg": "" },
                },
            },
            "Vibrations": { "Lectures": { "L01.md": "" } },
        },
        "95 System": {
            "2026-11-24 FEA TD4 Ex2 pre-exam-form (archived 2026-11-24)": { TD4_EXERCISE_2: "" },
        },
    })
}

async fn open_folder(
    folder: Value,
    cx: &mut TestAppContext,
) -> (Entity<Workspace>, VisualTestContext) {
    let app_state = init_test(cx);
    app_state
        .fs
        .as_fake()
        .insert_tree(path!("/folder"), folder)
        .await;
    let project = Project::test(app_state.fs.clone(), [path!("/folder").as_ref()], cx).await;
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = multi_workspace.read_with(cx, |multi, _| multi.workspace().clone());
    cx.run_until_parked();
    (workspace, cx.clone())
}

async fn open(workspace: &Entity<Workspace>, note: &str, cx: &mut VisualTestContext) {
    workspace
        .update_in(cx, |workspace, window, cx| {
            let worktree = workspace.worktrees(cx).next().unwrap().read(cx).id();
            workspace.open_path((worktree, rel_path(note)), None, true, window, cx)
        })
        .await
        .unwrap();
    cx.run_until_parked();
}

/// Ctrl+P, then `typed`.
fn find(
    workspace: &Entity<Workspace>,
    typed: &str,
    cx: &mut VisualTestContext,
) -> Entity<Picker<FileFinderDelegate>> {
    cx.dispatch_action(ToggleFileFinder::default());
    cx.run_until_parked();
    cx.simulate_input(typed);
    settle(cx);
    active_file_picker(workspace, cx)
}

fn settle(cx: &mut VisualTestContext) {
    cx.executor()
        .advance_clock(FS_WATCH_LATENCY + WORKTREE_UPDATE_REFRESH_DEBOUNCE + SEARCH_DEBOUNCE);
    cx.run_until_parked();
}

fn listed(picker: &Entity<Picker<FileFinderDelegate>>, cx: &VisualTestContext) -> Vec<String> {
    picker.read_with(cx, |picker, cx| {
        let delegate = &picker.delegate;
        delegate
            .matches
            .matches
            .iter()
            .map(|entry| match entry {
                Match::CreateNew(path) => format!("+ {}", path.path.as_unix_str()),
                entry => delegate
                    .path_of(entry, cx)
                    .unwrap()
                    .path
                    .as_unix_str()
                    .to_string(),
            })
            .collect()
    })
}

fn chosen(picker: &Entity<Picker<FileFinderDelegate>>, cx: &VisualTestContext) -> String {
    let index = picker.read_with(cx, |picker, _| picker.delegate.selected_index);
    listed(picker, cx)[index].clone()
}

fn open_path(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    settle(cx);
    workspace.read_with(cx, |workspace, cx| {
        workspace
            .active_item(cx)
            .and_then(|item| item.project_path(cx))
            .unwrap()
            .path
            .as_unix_str()
            .to_string()
    })
}

#[gpui::test]
async fn test_enter_opens_the_exercise_that_was_typed(cx: &mut TestAppContext) {
    let (workspace, mut cx) = open_folder(vault(), cx).await;
    let cx = &mut cx;
    let asked_for = format!("{TD4}/{TD4_EXERCISE_2}");

    for open_note in [
        asked_for.clone(),
        format!("{TD2}/{TD2_EXERCISE_2}"),
        format!("{TD4}/{TD4_EXERCISE_1}"),
    ] {
        open(&workspace, &open_note, cx).await;
        find(&workspace, "td4 exercise 2", cx);
        cx.dispatch_action(Confirm);
        assert_eq!(open_path(&workspace, cx), asked_for, "from {open_note}");
    }

    // The open note is not lifted above one that matches better either.
    open(&workspace, &format!("{TD2}/{TD2_EXERCISE_2}"), cx).await;
    let picker = find(&workspace, "td4 exercise 2", cx);
    assert_eq!(listed(&picker, cx)[0], asked_for);
}

#[gpui::test]
async fn test_enter_goes_to_the_note_before_when_nothing_is_typed(cx: &mut TestAppContext) {
    let (workspace, mut cx) = open_folder(vault(), cx).await;
    let cx = &mut cx;
    let exercise = format!("{TD4}/{TD4_EXERCISE_2}");
    let formulas = "10 Courses/FEA Finite Element Analysis/FEA Formula Book.md";
    open(&workspace, formulas, cx).await;
    open(&workspace, &exercise, cx).await;

    let picker = find(&workspace, "", cx);
    assert_eq!(listed(&picker, cx), [exercise.as_str(), formulas]);
    cx.dispatch_action(Confirm);
    assert_eq!(open_path(&workspace, cx), formulas);

    // And back, also when something was typed and taken away again.
    let picker = find(&workspace, "book", cx);
    picker.update_in(cx, |picker, window, cx| picker.set_query("", window, cx));
    settle(cx);
    cx.dispatch_action(Confirm);
    assert_eq!(open_path(&workspace, cx), exercise);
}

#[gpui::test]
async fn test_letting_go_after_the_second_press_opens_the_note_before(cx: &mut TestAppContext) {
    let (workspace, mut cx) = open_folder(vault(), cx).await;
    let cx = &mut cx;
    let formulas = "10 Courses/FEA Finite Element Analysis/FEA Formula Book.md";
    let first = format!("{TD4}/{TD4_EXERCISE_1}");
    let second = format!("{TD4}/{TD4_EXERCISE_2}");
    for note in [formulas, &first, &second] {
        open(&workspace, note, cx).await;
    }

    // From the second to the first and back, and then two notes back.
    for (presses, expected) in [(2, first.as_str()), (2, &second), (3, formulas)] {
        cx.simulate_modifiers_change(cx.read(Modifiers::secondary_key));
        for _ in 0..presses {
            cx.dispatch_action(ToggleFileFinder::default());
            cx.run_until_parked();
        }
        cx.simulate_modifiers_change(Modifiers::none());
        assert_eq!(open_path(&workspace, cx), expected);
    }
}

#[gpui::test]
async fn test_a_folder_without_history_lists_its_newest_notes(cx: &mut TestAppContext) {
    let (workspace, mut cx) = open_folder(vault(), cx).await;
    let cx = &mut cx;
    let fs = workspace.read_with(cx, |workspace, cx| {
        workspace.project().read(cx).fs().clone()
    });
    let fs = fs.as_fake();
    let lecture = "10 Courses/Vibrations/Lectures/L01.md";
    let on_disk = |note: &str| format!("{}/{note}", path!("/folder"));
    fs.insert_file(on_disk(lecture), b"changed".to_vec()).await;
    settle(cx);

    let picker = find(&workspace, "", cx);
    let notes = listed(&picker, cx);
    assert_eq!(notes[0], lecture);
    assert_eq!(notes.len(), 7, "every note and nothing else: {notes:?}");
    assert_eq!(chosen(&picker, cx), lecture);

    // What the arrows chose stays chosen while a newer note arrives above it.
    cx.dispatch_action(SelectNext);
    let second = chosen(&picker, cx);
    assert_eq!(second, notes[1]);
    fs.insert_file(on_disk("new.md"), Vec::new()).await;
    settle(cx);
    assert_eq!(listed(&picker, cx)[0], "new.md");
    assert_eq!(chosen(&picker, cx), second);
    cx.dispatch_action(Confirm);
    assert_eq!(open_path(&workspace, cx), second);

    // With only the open note known, Enter goes to the newest of the others.
    let picker = find(&workspace, "", cx);
    assert_eq!(listed(&picker, cx)[..2], [second, "new.md".to_string()]);
    assert_eq!(chosen(&picker, cx), "new.md");
}

#[gpui::test]
async fn test_a_new_name_becomes_a_note_in_the_folder_that_was_meant(cx: &mut TestAppContext) {
    let (workspace, mut cx) = open_folder(vault(), cx).await;
    let cx = &mut cx;
    open(&workspace, &format!("{TD4}/{TD4_EXERCISE_2}"), cx).await;

    let picker = find(&workspace, "Lectures/L06 Gauss points", cx);
    let note = "10 Courses/FEA Finite Element Analysis/Lectures/L06 Gauss points.md";
    assert_eq!(listed(&picker, cx), [format!("+ {note}")]);
    cx.dispatch_action(Confirm);
    assert_eq!(open_path(&workspace, cx), note);
    workspace.read_with(cx, |workspace, cx| {
        let worktree = workspace.worktrees(cx).next().unwrap();
        assert!(
            worktree
                .read(cx)
                .entry_for_path(rel_path("Lectures"))
                .is_none(),
            "no second folder of that name at the top"
        );
    });

    // It is not on the disk before something is written, and is the open note all the same.
    let picker = find(&workspace, "Lectures/L07", cx);
    assert_eq!(
        listed(&picker, cx),
        ["+ 10 Courses/FEA Finite Element Analysis/Lectures/L07.md"]
    );
    cx.dispatch_action(menu::Cancel);
    cx.run_until_parked();
    cx.simulate_input("words");
    workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.save_active_item(workspace::SaveIntent::Save, window, cx)
        })
        .await
        .unwrap();
    settle(cx);

    // A note that is there already is not offered as new, with or without `.md`.
    for typed in ["Lectures/L06 Gauss points", "Lectures/L06 Gauss points.md"] {
        let picker = find(&workspace, typed, cx);
        assert_eq!(listed(&picker, cx), [note]);
        cx.dispatch_action(menu::Cancel);
        cx.run_until_parked();
    }

    // An ending that was typed stays.
    let picker = find(&workspace, "Lectures/plot.py", cx);
    assert_eq!(
        listed(&picker, cx),
        ["+ 10 Courses/FEA Finite Element Analysis/Lectures/plot.py"]
    );
}

#[gpui::test]
async fn test_a_note_just_made_is_the_note_before(cx: &mut TestAppContext) {
    let (workspace, mut cx) = open_folder(vault(), cx).await;
    let cx = &mut cx;
    let exercise = format!("{TD4}/{TD4_EXERCISE_2}");
    // With an older note in the history, or the finder lists all notes, newest first.
    open(&workspace, "10 Courses/Vibrations/Lectures/L01.md", cx).await;
    open(&workspace, &exercise, cx).await;

    let made = format!("{TD4}/Gauss points.md");
    find(&workspace, "TD4/Gauss points", cx);
    cx.dispatch_action(Confirm);
    cx.run_until_parked();
    assert_eq!(open_path(&workspace, cx), made);
    let save = workspace.update_in(cx, |workspace, window, cx| {
        workspace.save_active_item(workspace::SaveIntent::Save, window, cx)
    });
    save.await.unwrap();
    settle(cx);
    open(&workspace, &exercise, cx).await;

    let picker = find(&workspace, "", cx);
    assert_eq!(listed(&picker, cx)[..2], [exercise.clone(), made.clone()]);
    assert_eq!(chosen(&picker, cx), made);
    cx.dispatch_action(menu::Cancel);
    cx.run_until_parked();

    cx.simulate_modifiers_change(cx.read(Modifiers::secondary_key));
    for _ in 0..2 {
        cx.dispatch_action(ToggleFileFinder::default());
        cx.run_until_parked();
    }
    cx.simulate_modifiers_change(Modifiers::none());
    assert_eq!(open_path(&workspace, cx), made);
}

#[gpui::test]
async fn test_accents_need_not_be_typed(cx: &mut TestAppContext) {
    let (workspace, mut cx) = open_folder(
        json!({
            "Résumé.md": "",
            // As a Mac may write it: the accents stand apart from their letters.
            "Cours": { "E\u{301}le\u{301}ment fini.md": "" },
            "Recent results.md": "",
        }),
        cx,
    )
    .await;
    let cx = &mut cx;
    for (typed, note) in [
        ("resume", "Résumé.md"),
        ("element", "Cours/E\u{301}le\u{301}ment fini.md"),
        ("élément", "Cours/E\u{301}le\u{301}ment fini.md"),
    ] {
        let picker = find(&workspace, typed, cx);
        assert_eq!(chosen(&picker, cx), note, "{typed}");
        cx.dispatch_action(menu::Cancel);
        cx.run_until_parked();
    }
}

#[gpui::test]
async fn test_a_folder_of_code_keeps_the_ways_of_code(cx: &mut TestAppContext) {
    let (workspace, mut cx) = open_folder(
        json!({
            "README.md": "",
            "src": { "finder.rs": "", "finder_tests.rs": "", "main.rs": "" },
        }),
        cx,
    )
    .await;
    let cx = &mut cx;
    let picker = find(&workspace, "", cx);
    assert!(listed(&picker, cx).is_empty());
    cx.dispatch_action(menu::Cancel);
    cx.run_until_parked();

    open(&workspace, "src/finder.rs", cx).await;
    let picker = find(&workspace, "finder", cx);
    assert_eq!(chosen(&picker, cx), "src/finder_tests.rs");
    assert_eq!(listed(&picker, cx).last().unwrap(), "+ finder");
}
