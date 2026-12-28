//! Every way to a second view of a note that is covered.

use gpui::WeakEntity;
use workspace::{
    DraggedTab, MoveItemToPaneInDirection, SplitDirection,
    pane::{SplitLeft, SplitRight},
};

use super::*;

/// What keeps a part of the workbook from the reader.
#[derive(Clone, Copy, Debug)]
enum Cover {
    Sheet,
    Paper,
    Exam,
}

impl Cover {
    /// Words that are covered, and words that are not.
    fn words(self) -> (&'static [&'static str], &'static str) {
        match self {
            Cover::Sheet => (&["pelican", "walrus", "narwhal"], "How warm"),
            Cover::Paper => (&["pelican"], "walrus"),
            Cover::Exam => (&["pelican", "walrus", "narwhal"], "How warm"),
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Way {
    SplitKey,
    OtherSplitKey,
    DraggedTab,
    CloneInDirection,
    OpenedBeside,
    MadeForItsText,
    OtherWindow,
}

const WAYS: [Way; 7] = [
    Way::SplitKey,
    Way::OtherSplitKey,
    Way::DraggedTab,
    Way::CloneInDirection,
    Way::OpenedBeside,
    Way::MadeForItsText,
    Way::OtherWindow,
];

/// With the crates that cover a note, which keep what they know of it or do not.
async fn covering_desk(is_kept: bool, cx: &mut TestAppContext) -> (Desk, &mut VisualTestContext) {
    Desk::with(cx, |cx| {
        if is_kept {
            cx.set_global(db::AppDatabase::test_new());
        }
        suzuri_clock::init(cx);
        suzuri_paper::init(cx);
        suzuri_lines::init(cx);
    })
    .await
}

/// A workbook of its own for each try, so that nothing is left of the one before.
async fn covered(
    desk: &Desk,
    cover: Cover,
    name: &str,
    cx: &mut VisualTestContext,
) -> (Entity<Editor>, String) {
    let path = format!("{}/{name}.md", path!("/course"));
    let text = WORKBOOK.replace("## Tortoise ends", "## Question 2");
    add(desk, &path, &text, cx).await;
    let note = open_at(desk, &path, cx).await;
    if !note.read_with(cx, |note, _| is_reading(note)) {
        cx.dispatch_action(ToggleReadingMode);
        wait(600, cx);
    }
    match cover {
        Cover::Sheet => lay_sheet_at(&note, "It is $2", cx),
        Cover::Paper => cx.dispatch_action(suzuri_paper::CoverThisStep),
        Cover::Exam => {
            cx.dispatch_action(AnExam);
            wait(600, cx);
            press("enter", cx);
        }
    }
    wait(1500, cx);
    (note, path)
}

fn views(path: &str, cx: &mut VisualTestContext) -> Vec<WeakEntity<Editor>> {
    cx.update(|_, cx| {
        let notes = note_editors(cx).into_iter();
        notes
            .filter(|note| path_of(note, cx).as_deref() == Some(Path::new(path)))
            .map(|note| note.downgrade())
            .collect()
    })
}

fn shown(note: &WeakEntity<Editor>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| {
        note.update(cx, |note, cx| note.display_text(cx))
            .expect("it is open")
    })
}

async fn go(
    way: Way,
    desk: &Desk,
    note: &Entity<Editor>,
    path: &str,
    cx: &mut VisualTestContext,
) -> Option<Entity<MultiWorkspace>> {
    match way {
        Way::SplitKey => cx.dispatch_action(SplitRight::default()),
        Way::OtherSplitKey => cx.dispatch_action(SplitLeft::default()),
        Way::CloneInDirection => {
            cx.dispatch_action(SplitRight {
                mode: workspace::pane::SplitMode::EmptyPane,
            });
            desk.workspace.update_in(cx, |workspace, window, cx| {
                let pane = workspace.pane_for(note).expect("its pane");
                window.focus(&pane.focus_handle(cx), cx);
            });
            wait(300, cx);
            cx.dispatch_action(MoveItemToPaneInDirection {
                direction: SplitDirection::Right,
                focus: true,
                clone: true,
            });
        }
        Way::DraggedTab => {
            let (from, to) = desk.workspace.update_in(cx, |workspace, window, cx| {
                let from = workspace.pane_for(note).expect("its pane");
                let to = workspace.split_pane(from.clone(), SplitDirection::Right, window, cx);
                (from, to)
            });
            // The key that copies the tab.
            cx.simulate_modifiers_change(Modifiers {
                control: cfg!(not(target_os = "macos")),
                alt: cfg!(target_os = "macos"),
                ..Modifiers::default()
            });
            let tab = DraggedTab {
                pane: from,
                item: Box::new(note.clone()),
                ix: 0,
                detail: 0,
                is_active: true,
            };
            to.update_in(cx, |pane, window, cx| {
                pane.handle_tab_drop(&tab, 0, true, window, cx)
            });
            cx.run_until_parked();
            cx.simulate_modifiers_change(Modifiers::default());
        }
        Way::OpenedBeside => {
            let opened = desk.workspace.update_in(cx, |workspace, window, cx| {
                workspace.split_abs_path(PathBuf::from(path), false, window, cx)
            });
            opened.await.expect("it opens");
        }
        Way::MadeForItsText => {
            desk.workspace.update_in(cx, |workspace, window, cx| {
                let project = workspace.project().clone();
                let text = note.read(cx).buffer().read(cx).as_singleton();
                let text = text.expect("one text");
                let copy = cx.new(|cx| Editor::for_buffer(text, Some(project), window, cx));
                workspace.split_item(SplitDirection::Right, Box::new(copy), window, cx);
            });
        }
        Way::OtherWindow => {
            let project = Project::test(desk.file_system.clone(), [path.as_ref()], cx).await;
            project.read_with(cx, |project, _| add_languages(project));
            let (root, cx) =
                cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
            cx.simulate_resize(size(px(1200.), px(700.)));
            let workspace = root.read_with(cx, |root, _| root.workspace().clone());
            let opened = workspace.update_in(cx, |workspace, window, cx| {
                workspace.open_abs_path(PathBuf::from(path), OpenOptions::default(), window, cx)
            });
            opened.await.expect("it opens");
            wait(1500, cx);
            return Some(root);
        }
    }
    cx.run_until_parked();
    None
}

async fn faults_of(cover: Cover, is_kept: bool, cx: &mut TestAppContext) -> Vec<String> {
    let mut faults = Vec::new();
    let (desk, cx) = covering_desk(is_kept, cx).await;
    let (covered_words, open_words) = cover.words();
    for way in WAYS {
        let (note, path) = covered(&desk, cover, &format!("{cover:?}{way:?}"), cx).await;
        let before = views(&path, cx);
        assert_eq!(before.len(), 1, "{way:?}");
        let _window = go(way, &desk, &note, &path, cx).await;
        for moment in ["at once", "later"] {
            let new = views(&path, cx);
            let new = new.iter().filter(|view| !before.contains(view));
            let new = new.collect::<Vec<_>>();
            assert_eq!(new.len(), 1, "{way:?}");
            for view in new {
                let shown = shown(view, cx);
                for word in covered_words {
                    if shown.contains(word) {
                        faults.push(format!("{way:?} {moment} shows {word}"));
                    }
                }
                if !shown.contains(open_words) {
                    faults.push(format!("{way:?} {moment} does not show {open_words}"));
                }
            }
            wait(2000, cx);
        }
        cx.dispatch_action(workspace::JoinAll);
        cx.dispatch_action(workspace::CloseAllItemsAndPanes::default());
        wait(800, cx);
    }
    faults
}

#[gpui::test]
async fn test_no_way_shows_what_a_sheet_covers(cx: &mut TestAppContext) {
    let faults = faults_of(Cover::Sheet, true, cx).await;
    assert!(faults.is_empty(), "{faults:#?}");
}

#[gpui::test]
async fn test_no_way_shows_what_paper_covers(cx: &mut TestAppContext) {
    let faults = faults_of(Cover::Paper, true, cx).await;
    assert!(faults.is_empty(), "{faults:#?}");
}

#[gpui::test]
async fn test_no_way_shows_what_an_exam_keeps_off(cx: &mut TestAppContext) {
    let faults = faults_of(Cover::Exam, true, cx).await;
    assert!(faults.is_empty(), "{faults:#?}");
}

/// Without what is kept of an exam a new view does not know that there is one.
#[gpui::test]
async fn test_no_way_shows_what_an_exam_that_is_not_kept_keeps_off(cx: &mut TestAppContext) {
    let faults = faults_of(Cover::Exam, false, cx).await;
    assert!(faults.is_empty(), "{faults:#?}");
}

/// The new view of a covered note.
async fn second_view(
    desk: &Desk,
    note: &Entity<Editor>,
    path: &str,
    way: Way,
    cx: &mut VisualTestContext,
) -> WeakEntity<Editor> {
    go(way, desk, note, path, cx).await;
    wait(1000, cx);
    let new = views(path, cx);
    let new = new.into_iter().find(|view| *view != note.downgrade());
    new.expect("a new view")
}

#[gpui::test]
async fn test_a_second_view_goes_with_paper(cx: &mut TestAppContext) {
    let (desk, cx) = covering_desk(true, cx).await;
    for way in [Way::SplitKey, Way::OtherWindow] {
        // Uncovered by the reader.
        let (note, path) = covered(&desk, Cover::Paper, &format!("One{way:?}"), cx).await;
        let second = second_view(&desk, &note, &path, way, cx).await;
        assert!(!shown(&second, cx).contains("pelican"), "{way:?}");
        assert!(
            second
                .update(cx, |second, _| is_reading(second))
                .expect("it is open")
        );
        desk.workspace.update_in(cx, |_, window, cx| {
            window.focus(&note.focus_handle(cx), cx);
        });
        wait(300, cx);
        for _ in 0..3 {
            press("space", cx);
            wait(600, cx);
        }
        assert!(!note.read_with(cx, |note, _| is_partly_off_page(note)));
        assert!(shown(&second, cx).contains("pelican"), "{way:?}");
        let is_covered = second.update(cx, |second, _| is_partly_off_page(second));
        assert!(!is_covered.expect("it is open"), "{way:?}");

        // Closed while it is covered.
        let (note, path) = covered(&desk, Cover::Paper, &format!("Two{way:?}"), cx).await;
        let second = second_view(&desk, &note, &path, way, cx).await;
        assert!(!shown(&second, cx).contains("pelican"), "{way:?}");
        desk.workspace.update_in(cx, |workspace, window, cx| {
            let pane = workspace.pane_for(&note).expect("its pane");
            let closed = pane.update(cx, |pane, cx| {
                pane.close_item_by_id(note.entity_id(), workspace::SaveIntent::Skip, window, cx)
            });
            closed.detach();
        });
        wait(1000, cx);
        assert!(shown(&second, cx).contains("pelican"), "{way:?}");
    }
}

#[gpui::test]
async fn test_a_second_view_goes_with_an_exam(cx: &mut TestAppContext) {
    let (desk, cx) = covering_desk(false, cx).await;
    let (note, path) = covered(&desk, Cover::Exam, "One", cx).await;
    let second = second_view(&desk, &note, &path, Way::SplitKey, cx).await;
    let focus = |cx: &mut VisualTestContext| {
        desk.workspace.update_in(cx, |_, window, cx| {
            window.focus(&note.focus_handle(cx), cx);
        });
        wait(300, cx);
    };
    focus(cx);
    press("down", cx);
    wait(600, cx);
    assert!(shown(&note.downgrade(), cx).contains("Is the left one cold"));
    let there = shown(&second, cx);
    assert!(
        there.contains("Is the left one cold") && !there.contains("How warm"),
        "{there}"
    );
    press("escape", cx);
    press("escape", cx);
    wait(1000, cx);
    assert!(!note.read_with(cx, |note, _| suzuri_clock::is_under_way(note)));
    let there = shown(&second, cx);
    assert!(
        there.contains("How warm") && there.contains("walrus"),
        "{there}"
    );
}

/// It has a sheet of its own, which goes when the reader lifts it there, or piece by piece.
#[gpui::test]
async fn test_a_second_view_has_its_own_sheet(cx: &mut TestAppContext) {
    let (desk, cx) = covering_desk(true, cx).await;
    let (note, path) = covered(&desk, Cover::Sheet, "One", cx).await;
    let second = second_view(&desk, &note, &path, Way::SplitKey, cx).await;
    desk.workspace.update_in(cx, |workspace, window, cx| {
        let pane = workspace.pane_for(&note).expect("its pane");
        let closed = pane.update(cx, |pane, cx| {
            pane.close_item_by_id(note.entity_id(), workspace::SaveIntent::Skip, window, cx)
        });
        closed.detach();
    });
    drop(note);
    wait(1000, cx);
    assert!(!shown(&second, cx).contains("pelican"));
    second
        .update_in(cx, |second, window, cx| {
            markdown_live_preview::uncover_next(second, window, cx)
        })
        .expect("it is open");
    wait(600, cx);
    let there = shown(&second, cx);
    assert!(
        there.contains("pelican") && !there.contains("walrus"),
        "{there}"
    );
    second
        .update_in(cx, |second, window, cx| uncover_below(second, window, cx))
        .expect("it is open");
    wait(600, cx);
    assert!(shown(&second, cx).contains("walrus"));
}

/// Only the first row of its formula shows, and that is so in the new view as well.
#[gpui::test]
async fn test_a_second_view_shows_as_many_rows(cx: &mut TestAppContext) {
    let (desk, cx) = covering_desk(true, cx).await;
    let path = path!("/course/Rows.md");
    let text = "# Rows\n\nIt follows.\n\n$$\n\\begin{aligned}\nq &= 14x \\\\\n&= 28 \\\\\n&= 91\n\
        \\end{aligned}\n$$\n\nThe pelican.\n";
    add(&desk, path, text, cx).await;
    let note = open_at(&desk, path, cx).await;
    lay_sheet_at(&note, "q &=", cx);
    wait(1000, cx);
    let covered = |note: &Entity<Editor>, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            note.update(cx, |note, cx| {
                let from = covered_from(note, cx).expect("there is a sheet");
                let formula = covered_formula(note, cx);
                let row = formula
                    .unwrap_or_else(|| panic!("a formula, {from:?} {text}"))
                    .row;
                (from, row)
            })
        })
    };
    let before = covered(&note, cx);
    assert_eq!(before.1, Some(1));
    for way in [Way::SplitKey, Way::OtherWindow] {
        let known = views(path, cx);
        go(way, &desk, &note, path, cx).await;
        wait(1500, cx);
        let new = views(path, cx);
        let new = new.iter().find(|view| !known.contains(view));
        let new = new.and_then(|view| view.upgrade()).expect("a new view");
        assert_eq!(covered(&new, cx), before, "{way:?}");
        assert!(!shown(&new.downgrade(), cx).contains("pelican"));
    }
}

/// Another window reads the file, which is not yet what this one shows.
#[gpui::test]
async fn test_a_second_view_of_an_older_text_shows_nothing_covered(cx: &mut TestAppContext) {
    let (desk, cx) = covering_desk(true, cx).await;
    for cover in [Cover::Sheet, Cover::Paper] {
        let path = format!("{}/Older{cover:?}.md", path!("/course"));
        add(&desk, &path, WORKBOOK, cx).await;
        let note = open_at(&desk, &path, cx).await;
        note.update(cx, |note, cx| {
            note.edit(
                [(MultiBufferOffset(0)..MultiBufferOffset(0), "New.\n\n")],
                cx,
            )
        });
        cx.run_until_parked();
        if !note.read_with(cx, |note, _| is_reading(note)) {
            cx.dispatch_action(ToggleReadingMode);
        }
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        match cover {
            Cover::Sheet => note.update_in(cx, |note, window, cx| {
                let snapshot = note.buffer().read(cx).snapshot(cx);
                let below = snapshot.text().find("It is $2").expect("the words");
                let below = snapshot.anchor_before(MultiBufferOffset(below));
                lay_sheet(note, below, window, cx);
            }),
            _ => cx.dispatch_action(suzuri_paper::CoverThisStep),
        }
        assert!(cx.update(|_, cx| !covered_in_view(note.read(cx), cx).is_empty()));
        let saved = desk.file_system.load(Path::new(&path)).await;
        assert_eq!(saved.expect("it is there"), WORKBOOK);
        let known = views(&path, cx);
        go(Way::OtherWindow, &desk, &note, &path, cx).await;
        let new = views(&path, cx);
        let new = new.iter().find(|view| !known.contains(view));
        let there = shown(new.expect("a new view"), cx);
        assert!(!there.contains("pelican"), "{cover:?}: {there}");
        assert!(there.contains("A copper rod"), "{cover:?}: {there}");
    }
}

fn focus_view(note: &Entity<Editor>, cx: &mut VisualTestContext) {
    note.update_in(cx, |note, window, cx| {
        window.focus(&note.focus_handle(cx), cx)
    });
    wait(300, cx);
}

#[gpui::test]
async fn earlier_views_follow_paper_and_exams_but_keep_their_own_sheet(cx: &mut TestAppContext) {
    let (desk, cx) = covering_desk(false, cx).await;
    let mut faults = Vec::new();
    for way in [Way::SplitKey, Way::OtherWindow] {
        let path = format!("{}/Prior{way:?}.md", path!("/course"));
        add(
            &desk,
            &path,
            &WORKBOOK.replace("## Tortoise ends", "## Question 2"),
            cx,
        )
        .await;
        let note = open_at(&desk, &path, cx).await;
        if !note.read_with(cx, |note, _| is_reading(note)) {
            cx.dispatch_action(ToggleReadingMode);
            wait(500, cx);
        }
        let other = second_view(&desk, &note, &path, way, cx).await;
        focus_view(&note, cx);
        lay_sheet_at(&note, "It is $2", cx);
        assert!(shown(&other, cx).contains("pelican"));
        note.update_in(cx, |note, window, cx| uncover_below(note, window, cx));
        wait(500, cx);
        cx.dispatch_action(suzuri_paper::CoverThisStep);
        wait(600, cx);
        assert!(note.read_with(cx, |note, _| is_partly_off_page(note)));
        let there = shown(&other, cx);
        if there.contains("pelican") || !there.contains("walrus") {
            faults.push(format!("{way:?} paper {there}"));
        }
        for _ in 0..3 {
            press("space", cx);
            wait(600, cx);
        }
        assert!(shown(&other, cx).contains("pelican"));
        cx.dispatch_action(AnExam);
        wait(600, cx);
        press("enter", cx);
        wait(600, cx);
        assert!(note.read_with(cx, |note, _| suzuri_clock::is_under_way(note)));
        let there = shown(&other, cx);
        if there.contains("walrus") || !there.contains("How warm") {
            faults.push(format!("{way:?} exam {there}"));
        }
        press("down", cx);
        wait(600, cx);
        let there = shown(&other, cx);
        if there.contains("How warm") || !there.contains("Is the left one cold") {
            faults.push(format!("{way:?} next {there}"));
        }
        press("escape", cx);
        press("escape", cx);
        wait(800, cx);
        assert!(shown(&other, cx).contains("walrus"));
        cx.dispatch_action(workspace::JoinAll);
        wait(400, cx);
    }
    assert!(faults.is_empty(), "{faults:?}");
}

#[gpui::test]
async fn two_covers_do_not_hold_each_other_down(cx: &mut TestAppContext) {
    let (desk, cx) = covering_desk(false, cx).await;
    let note = desk.open_note(cx).await;
    let other = second_view(&desk, &note, PATH, Way::SplitKey, cx)
        .await
        .upgrade()
        .expect("the copy");
    let hide = |note: &Entity<Editor>, start: &str, end: &str, cx: &mut VisualTestContext| {
        let range = between(note, start, end, cx);
        note.update_in(cx, |note, window, cx| {
            lay_cover(
                note,
                CoverOf::Exam,
                markdown_live_preview::Cover::parts(vec![range], vec![]),
                window,
                cx,
            )
        });
        wait(200, cx);
    };
    hide(&note, "The wall", "One is", cx);
    hide(&other, "One is", "The flux", cx);
    for view in [&note, &other] {
        let there = shown(&view.downgrade(), cx);
        assert!(
            !there.contains("wall") && !there.contains("brick"),
            "{there}"
        );
    }
    for view in [&note, &other] {
        view.update_in(cx, |note, window, cx| {
            lay_cover(note, CoverOf::Exam, None, window, cx)
        });
        wait(200, cx);
    }
    for view in [&note, &other] {
        let there = shown(&view.downgrade(), cx);
        assert!(there.contains("wall") && there.contains("brick"), "{there}");
    }
}

#[gpui::test]
async fn a_closed_exam_window_leaves_no_cover_after_escape_in_the_other(cx: &mut TestAppContext) {
    let (desk, cx) = covering_desk(false, cx).await;
    let (note, path) = covered(&desk, Cover::Exam, "Closed", cx).await;
    let other = second_view(&desk, &note, &path, Way::OtherWindow, cx).await;
    assert!(!shown(&other, cx).contains("walrus"));
    cx.update(|window, _| window.remove_window());
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    let remaining = cx
        .cx
        .windows()
        .into_iter()
        .next()
        .expect("remaining window");
    let there = &mut VisualTestContext::from_window(remaining, &cx.cx);
    assert!(!shown(&other, there).contains("walrus"));
    focus_view(&other.upgrade().expect("remaining note"), there);
    press("escape", there);
    press("escape", there);
    wait(500, there);
    assert!(
        other
            .update(cx, |note, cx| note.display_text(cx))
            .expect("other window")
            .contains("walrus")
    );
}

#[gpui::test]
async fn a_saved_exam_runs_just_once(cx: &mut TestAppContext) {
    let (desk, cx) = covering_desk(true, cx).await;
    let (note, path) = covered(&desk, Cover::Exam, "Saved", cx).await;
    let second = second_view(&desk, &note, &path, Way::OtherWindow, cx).await;
    assert!(!shown(&second, cx).contains("walrus"));
    focus_view(&note, cx);
    press("down", cx);
    wait(600, cx);
    let next = shown(&second, cx);
    press("escape", cx);
    press("escape", cx);
    wait(1000, cx);
    let end = shown(&second, cx);
    assert!(
        next.contains("Is the left one cold") && end.contains("walrus"),
        "next {next} end {end}"
    );
}

#[gpui::test]
async fn a_following_view_cannot_switch_to_the_answers(cx: &mut TestAppContext) {
    let (desk, cx) = covering_desk(false, cx).await;
    let (note, path) = covered(&desk, Cover::Exam, "Writing", cx).await;
    let other = second_view(&desk, &note, &path, Way::SplitKey, cx).await;
    for key in ["writing", "source"] {
        if key == "writing" {
            cx.dispatch_action(ToggleReadingMode);
        } else {
            cx.dispatch_action(markdown_live_preview::ToggleLivePreview);
        }
        wait(500, cx);
        assert!(note.read_with(cx, |note, _| suzuri_clock::is_under_way(note)));
        assert!(!shown(&other, cx).contains("walrus"), "{key}");
    }
}

#[gpui::test]
async fn source_does_not_open_an_exam(cx: &mut TestAppContext) {
    let (desk, cx) = covering_desk(false, cx).await;
    let (note, path) = covered(&desk, Cover::Exam, "Source", cx).await;
    let other = second_view(&desk, &note, &path, Way::SplitKey, cx).await;
    cx.dispatch_action(markdown_live_preview::ToggleLivePreview);
    wait(300, cx);
    let there = shown(&other, cx);
    focus_view(&note, cx);
    cx.dispatch_action(markdown_live_preview::ToggleLivePreview);
    wait(300, cx);
    let here = shown(&note.downgrade(), cx);
    assert!(
        !here.contains("walrus") && !there.contains("walrus"),
        "here {here} there {there}"
    );
}

#[gpui::test]
async fn a_second_sheet_tells_how_to_lift_it(cx: &mut TestAppContext) {
    let (desk, cx) = covering_desk(false, cx).await;
    let (note, path) = covered(&desk, Cover::Sheet, "Edge", cx).await;
    second_view(&desk, &note, &path, Way::SplitKey, cx).await;
    assert!(cx.debug_bounds("sheet-hint").is_some());
    press("down", cx);
    wait(400, cx);
    // It stays as long as the sheet lies there.
    assert!(cx.debug_bounds("sheet-hint").is_some());
}

#[gpui::test]
async fn a_sheet_kept_aside_in_a_split_explains_itself(cx: &mut TestAppContext) {
    let (desk, cx) = covering_desk(false, cx).await;
    let (note, path) = covered(&desk, Cover::Sheet, "Aside", cx).await;
    let range = between(&note, "Step 1", "Step 2", cx);
    note.update_in(cx, |note, window, cx| {
        lay_cover(
            note,
            CoverOf::Exam,
            markdown_live_preview::Cover::parts(vec![range], vec![]),
            window,
            cx,
        )
    });
    wait(200, cx);
    let second = second_view(&desk, &note, &path, Way::SplitKey, cx).await;
    note.update_in(cx, |note, window, cx| {
        lay_cover(note, CoverOf::Exam, None, window, cx)
    });
    wait(300, cx);
    assert!(!shown(&second, cx).contains("walrus"));
    assert!(cx.debug_bounds("sheet-hint").is_some());
}

#[gpui::test]
async fn an_alias_does_not_uncover_the_note(cx: &mut TestAppContext) {
    let (desk, cx) = covering_desk(false, cx).await;
    let (_, path) = covered(&desk, Cover::Exam, "Original", cx).await;
    let alias = path!("/course/Copy.md");
    desk.file_system
        .insert_symlink(alias, PathBuf::from(&path))
        .await;
    wait(1500, cx);
    let search = asked(&desk, "walrus", cx);
    let other = open_at(&desk, alias, cx).await;
    let there = shown(&other.downgrade(), cx);
    assert!(
        !there.contains("walrus") && !search.contains(&"Copy".to_string()),
        "{there} {search:?}"
    );
}

#[gpui::test]
async fn side_by_side_opens_a_covered_copy(cx: &mut TestAppContext) {
    let (desk, cx) = covering_desk(false, cx).await;
    for cover in [Cover::Sheet, Cover::Paper, Cover::Exam] {
        let (note, path) = covered(&desk, cover, &format!("Beside{cover:?}"), cx).await;
        ask(&desk, "side by side", cx);
        press("enter", cx);
        wait(1500, cx);
        let other = active(&desk, cx);
        assert_ne!(other, note, "{cover:?}");
        assert_eq!(views(&path, cx).len(), 2);
        assert!(!shown(&other.downgrade(), cx).contains("pelican"));
        if matches!(cover, Cover::Sheet) {
            assert!(cx.debug_bounds("sheet-hint").is_some());
        }
        cx.dispatch_action(workspace::JoinAll);
        wait(500, cx);
    }
}

#[gpui::test]
async fn search_waits_until_the_exam_ends_in_the_remaining_column(cx: &mut TestAppContext) {
    let (desk, cx) = covering_desk(false, cx).await;
    let (note, path) = covered(&desk, Cover::Exam, "Copper", cx).await;
    let other = second_view(&desk, &note, &path, Way::SplitKey, cx).await;
    assert!(!asked(&desk, "walrus", cx).contains(&"Copper".to_string()));
    desk.workspace.update_in(cx, |workspace, window, cx| {
        let pane = workspace.pane_for(&note).expect("pane");
        pane.update(cx, |pane, cx| {
            pane.close_item_by_id(note.entity_id(), workspace::SaveIntent::Skip, window, cx)
        })
        .detach();
    });
    wait(900, cx);
    assert!(!shown(&other, cx).contains("walrus"));
    assert!(!asked(&desk, "walrus", cx).contains(&"Copper".to_string()));
    focus_view(&other.upgrade().expect("remaining column"), cx);
    press("escape", cx);
    press("escape", cx);
    wait(600, cx);
    assert!(shown(&other, cx).contains("walrus"));
    let found = asked(&desk, "walrus", cx);
    assert!(found.contains(&"Copper".to_string()), "{found:?}");
}

#[gpui::test]
async fn an_open_deleted_note_keeps_its_text_beside_the_list(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    add(&desk, VESSELS, THREE_HEADINGS, cx).await;
    let vessels = open_at(&desk, VESSELS, cx).await;
    let kiln = desk.open_note(cx).await;
    wait(600, cx);
    assert_eq!(ask(&desk, "recent", cx), ["Vessels"]);
    desk.file_system
        .remove_file(Path::new(VESSELS), RemoveOptions::default())
        .await
        .expect("gone");
    cx.simulate_keystrokes("secondary-enter");
    wait(1200, cx);
    let there = active(&desk, cx);
    assert!(there == kiln || there.read_with(cx, |note, cx| note.text(cx)) == THREE_HEADINGS);
    assert_eq!(
        vessels.read_with(cx, |note, cx| note.text(cx)),
        THREE_HEADINGS
    );
    assert!(!desk.file_system.is_file(Path::new(VESSELS)).await);
}

#[gpui::test]
async fn a_preview_split_follows_an_exam_through_edits_and_a_rename(cx: &mut TestAppContext) {
    let (desk, cx) = covering_desk(false, cx).await;
    let (note, path) = covered(&desk, Cover::Exam, "Before", cx).await;
    let opened = desk.workspace.update_in(cx, |workspace, window, cx| {
        let place = workspace
            .project()
            .read(cx)
            .project_path_for_absolute_path(Path::new(&path), cx)
            .expect("worktree");
        workspace.split_path_preview(place, true, Some(SplitDirection::Right), window, cx)
    });
    let second = opened
        .await
        .expect("preview")
        .downcast::<Editor>()
        .expect("second");
    wait(500, cx);
    let other = second.downgrade();
    assert!(!shown(&other, cx).contains("walrus"));
    let buffer = note.read_with(cx, |note, cx| {
        note.buffer().read(cx).as_singleton().expect("workbook")
    });
    buffer.update(cx, |text, cx| {
        text.edit([(0usize..0usize, "Notes.\n\n")], None, cx)
    });
    wait(400, cx);
    assert!(!shown(&other, cx).contains("walrus"));
    buffer.update(cx, |text, cx| text.undo(cx));
    wait(400, cx);
    assert!(!shown(&other, cx).contains("walrus"));
    let after = Path::new(path!("/course/After.md"));
    desk.file_system
        .rename(Path::new(&path), after, fs::RenameOptions::default())
        .await
        .expect("renamed");
    wait(1200, cx);
    assert_eq!(
        cx.update(|_, cx| path_of(&note, cx)).as_deref(),
        Some(after)
    );
    assert!(!shown(&other, cx).contains("walrus"));
    let changed = WORKBOOK
        .replace("## Tortoise ends", "## Question 2")
        .replace("walrus", "otter");
    desk.file_system
        .save(after, &changed.into(), Default::default())
        .await
        .expect("saved");
    wait(1500, cx);
    assert!(second.read_with(cx, |note, cx| note.text(cx).contains("otter")));
    assert!(!shown(&other, cx).contains("otter"));
    focus_view(&note, cx);
    press("escape", cx);
    press("escape", cx);
    wait(500, cx);
    assert!(shown(&other, cx).contains("otter"));
}

#[gpui::test]
async fn a_different_case_does_not_uncover_the_note(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::with_files(path!("/course"), false, cx, |cx| {
        suzuri_clock::init(cx);
        suzuri_lines::init(cx);
    })
    .await;
    let original = path!("/course/Copper.md");
    add(&desk, original, WORKBOOK, cx).await;
    let alias = path!("/course/Copy.md");
    desk.file_system
        .insert_symlink(alias, PathBuf::from(path!("/course/copper.md")))
        .await;
    wait(1500, cx);
    let before = asked(&desk, "walrus", cx);
    assert!(before.contains(&"Copy".to_string()), "{before:?}");
    let note = open_at(&desk, original, cx).await;
    if !note.read_with(cx, |note, _| is_reading(note)) {
        cx.dispatch_action(ToggleReadingMode);
        wait(600, cx);
    }
    cx.dispatch_action(AnExam);
    wait(600, cx);
    press("enter", cx);
    wait(1500, cx);
    assert!(note.read_with(cx, |note, _| suzuri_clock::is_under_way(note)));
    let search = asked(&desk, "walrus", cx);
    let other = open_at(&desk, alias, cx).await;
    let there = shown(&other.downgrade(), cx);
    assert!(
        there.contains("How warm")
            && !there.contains("walrus")
            && !search.contains(&"Copy".to_string()),
        "{there} {search:?}"
    );
}

#[gpui::test]
async fn source_already_open_follows_the_exam(cx: &mut TestAppContext) {
    let (desk, cx) = covering_desk(false, cx).await;
    let path = path!("/course/Source.md");
    add(&desk, path, WORKBOOK, cx).await;
    let note = open_at(&desk, path, cx).await;
    cx.dispatch_action(ToggleReadingMode);
    wait(400, cx);
    let other = second_view(&desk, &note, path, Way::SplitKey, cx).await;
    cx.dispatch_action(markdown_live_preview::ToggleLivePreview);
    wait(500, cx);
    assert!(
        !other
            .update(cx, |note, cx| is_live_preview_enabled(note, cx))
            .expect("source")
    );
    focus_view(&note, cx);
    cx.dispatch_action(AnExam);
    wait(600, cx);
    press("enter", cx);
    wait(700, cx);
    assert!(note.read_with(cx, |note, _| suzuri_clock::is_under_way(note)));
    let there = shown(&other, cx);
    assert!(!there.contains("walrus"), "{there}");
    press("escape", cx);
    press("escape", cx);
    wait(600, cx);
    assert!(shown(&other, cx).contains("walrus"));
    assert!(
        !other
            .update(cx, |note, cx| is_live_preview_enabled(note, cx))
            .expect("source")
    );
}

#[gpui::test]
async fn finishing_an_exam_gives_the_other_window_back_its_page(cx: &mut TestAppContext) {
    let (desk, cx) = covering_desk(true, cx).await;
    let (note, path) = covered(&desk, Cover::Exam, "Answers", cx).await;
    let other = second_view(&desk, &note, &path, Way::OtherWindow, cx).await;
    focus_view(&note, cx);
    assert!(!shown(&other, cx).contains("walrus"));
    for _ in 0..10 {
        press("space", cx);
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("space").expect("a key"),
        });
        wait(500, cx);
        if !note.read_with(cx, |note, _| suzuri_clock::is_under_way(note)) {
            break;
        }
    }
    assert!(!note.read_with(cx, |note, _| suzuri_clock::is_under_way(note)));
    assert!(shown(&note.downgrade(), cx).contains("walrus"));
    let there = shown(&other, cx);
    assert!(
        there.contains("walrus")
            && there.contains("pelican")
            && there.contains("Is the left one cold"),
        "{there}"
    );
}

#[gpui::test]
async fn the_line_hears_of_a_cover_in_a_window_opened_later(cx: &mut TestAppContext) {
    let (desk, cx) = covering_desk(false, cx).await;
    let first = desk.open_note(cx).await;
    let path = path!("/course/Beach.md");
    add(&desk, path, WORKBOOK, cx).await;
    assert!(ask(&desk, "walrus", cx).contains(&"Beach".to_string()));
    let other = second_view(&desk, &first, path, Way::OtherWindow, cx)
        .await
        .upgrade()
        .expect("other window");
    lay_sheet_at(&other, "It is $2", cx);
    wait(900, cx);
    assert!(!shown(&other.downgrade(), cx).contains("walrus"));
    let found = desk.found(cx);
    assert!(!found.contains(&"Beach".to_string()), "{found:?}");
    other.update_in(cx, |note, window, cx| uncover_below(note, window, cx));
    wait(900, cx);
    assert!(desk.found(cx).contains(&"Beach".to_string()));
}

/// Nor does Enter go there, when it was pressed before the answer came.
#[gpui::test]
async fn a_search_under_way_gives_nothing_from_before_a_cover(cx: &mut TestAppContext) {
    let (desk, cx) = covering_desk(false, cx).await;
    let first = desk.open_note(cx).await;
    let path = path!("/course/Beach.md");
    add(&desk, path, &WORKBOOK.replace("walrus", "ocelot"), cx).await;
    assert_eq!(ask(&desk, "ocelot", cx), ["Beach"]);
    let other = second_view(&desk, &first, path, Way::OtherWindow, cx)
        .await
        .upgrade()
        .expect("other window");
    let line = desk.line(cx).expect("the line is open");
    for is_confirmed in [false, true] {
        for typed in ["", "ocelot"] {
            line.update_in(cx, |line, window, cx| {
                let input = line.input.clone();
                input.update(cx, |input, cx| input.set_text(typed, window, cx));
            });
        }
        line.update_in(cx, |line, window, cx| {
            assert!(line.is_asking, "the answer is not there yet");
            if is_confirmed {
                line.confirm_in(Opens::Here, window, cx);
            }
        });
        other.update_in(cx, |note, window, cx| {
            let text = note.buffer().read(cx).snapshot(cx);
            let from = text.text().find("It is $2").expect("the first step");
            lay_sheet(
                note,
                text.anchor_before(MultiBufferOffset(from)),
                window,
                cx,
            );
        });
        wait(1500, cx);
        let found = desk.found(cx);
        assert!(!found.contains(&"Beach".to_string()), "{found:?}");
        other.update_in(cx, |note, window, cx| uncover_below(note, window, cx));
        wait(900, cx);
        assert_eq!(desk.found(cx), ["Beach"]);
    }
}

/// A window on the note alone has its own copy of the text, and is the same note all the same.
#[gpui::test]
async fn a_sheet_in_a_window_of_another_folder_counts_for_the_headings(cx: &mut TestAppContext) {
    let (desk, cx) = covering_desk(false, cx).await;
    let path = path!("/course/Beach.md");
    add(&desk, path, WORKBOOK, cx).await;
    let note = open_at(&desk, path, cx).await;
    let all = ["# A copper rod", "## Question 1", "## Tortoise ends"];
    assert_eq!(asked(&desk, "contents", cx), all);
    let other = second_view(&desk, &note, path, Way::OtherWindow, cx)
        .await
        .upgrade()
        .expect("other window");
    lay_sheet_at(&other, "It is $2", cx);
    wait(900, cx);
    focus_view(&note, cx);
    assert_eq!(asked(&desk, "contents", cx), all[..2]);
}

#[gpui::test]
async fn a_sheet_over_a_link_also_covers_the_original_in_the_line(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::with_files(path!("/course"), false, cx, |_| {}).await;
    let original = path!("/course/Copper.md");
    let alias = path!("/course/Copy.md");
    add(&desk, original, WORKBOOK, cx).await;
    desk.file_system
        .insert_symlink(alias, PathBuf::from(path!("/course/copper.md")))
        .await;
    wait(1500, cx);
    let note = open_at(&desk, alias, cx).await;
    assert!(asked(&desk, "walrus", cx).contains(&"Copper".to_string()));
    lay_sheet_at(&note, "It is $2", cx);
    let found = asked(&desk, "walrus", cx);
    assert!(!found.contains(&"Copper".to_string()), "{found:?}");
}

/// A hint is kept from the list as long as every view of its note keeps it folded.
#[gpui::test]
async fn a_hint_that_one_view_shows_is_found(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    cx.update_global::<SettingsStore, _>(|store, cx| {
        store.update_user_settings(cx, |settings| {
            settings.workspace.autosave = Some(settings::AutosaveSetting::Off);
        });
    });
    let book = "# Zinc\n\n> [!hint]- Try it\n> Zirconium.\n\nRow.\n";
    let mut wrong = Vec::new();
    for is_first_open in [false, true] {
        let name = format!("Zinc {is_first_open}");
        let path = format!("{}/{name}.md", path!("/course"));
        add(&desk, &path, book, cx).await;
        let note = open_at(&desk, &path, cx).await;
        if !note.read_with(cx, |note, _| is_reading(note)) {
            cx.dispatch_action(ToggleReadingMode);
        }
        wait(800, cx);
        let turn = |cx: &mut VisualTestContext| {
            let title = cx.debug_bounds("mdlp-callout-title-Try it").expect("hint");
            cx.simulate_click(title.center(), Modifiers::none());
            wait(500, cx);
        };
        if is_first_open {
            turn(cx);
        }
        // Its title is the one that is drawn last, and so clicked.
        let second = second_view(&desk, &note, &path, Way::SplitKey, cx).await;
        for is_second_open in [false, true] {
            if is_second_open {
                turn(cx);
            }
            for asks in [note.downgrade(), second.clone()] {
                focus_view(&asks.upgrade().expect("open"), cx);
                let is_found = asked(&desk, "zirconium", cx).contains(&name);
                if is_found != (is_first_open || is_second_open) {
                    wrong.push(format!(
                        "open in the first {is_first_open}, in the second {is_second_open}: \
                         found {is_found}"
                    ));
                }
            }
        }
        turn(cx);
        // Words above the hint that are in no file yet move it.
        note.update(cx, |note, cx| {
            note.buffer().update(cx, |buffer, cx| {
                let at = MultiBufferOffset("# Zinc".len());
                buffer.edit([(at..at, "\n\nMore words.".repeat(9))], None, cx);
            });
        });
        wait(500, cx);
        let is_found = asked(&desk, "zirconium", cx).contains(&name);
        let is_dirty = note.read_with(cx, |note, cx| note.buffer().read(cx).is_dirty(cx));
        if is_found != is_first_open || !is_dirty {
            wrong.push(format!(
                "open {is_first_open}, words not saved {is_dirty}: found {is_found}"
            ));
        }
        cx.dispatch_action(workspace::JoinAll);
        cx.dispatch_action(workspace::SaveAll { save_intent: None });
        wait(500, cx);
        drop(note);
        cx.dispatch_action(workspace::CloseAllItemsAndPanes::default());
        wait(1500, cx);
        if asked(&desk, "zirconium", cx).contains(&name) {
            wrong.push(format!("found in a closed file, opened {is_first_open}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What is asked is what the open page says now, and not what its file still says.
#[gpui::test]
async fn words_that_are_not_saved_yet_are_asked(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    cx.update_global::<SettingsStore, _>(|store, cx| {
        store.update_user_settings(cx, |settings| {
            settings.workspace.autosave = Some(settings::AutosaveSetting::Off);
        });
    });
    let mut wrong = Vec::new();
    for (index, (body, old, new, is_kept)) in [
        ("> [!note]- Try it\n> Zirconium.", "note", "hint", true),
        ("> [!note]- Try it\n> Zirconium.", "Try it", "Answer", true),
        ("> [!hint]- Try it\n> Zirconium.", "hint", "note", false),
        ("Row.", "Row", "Zirconium", false),
    ]
    .into_iter()
    .enumerate()
    {
        let name = format!("Metal {index}");
        let path = format!("{}/{name}.md", path!("/course"));
        add(&desk, &path, &format!("# Metal\n\n{body}\n\nEnd.\n"), cx).await;
        let note = open_at(&desk, &path, cx).await;
        if !note.read_with(cx, |note, _| is_reading(note)) {
            cx.dispatch_action(ToggleReadingMode);
        }
        wait(800, cx);
        let before = asked(&desk, "zirconium", cx).contains(&name);
        note.update(cx, |note, cx| {
            let start = note.text(cx).find(old).expect("it is there");
            note.buffer().update(cx, |buffer, cx| {
                let range = MultiBufferOffset(start)..MultiBufferOffset(start + old.len());
                buffer.edit([(range, new)], None, cx);
            });
        });
        wait(800, cx);
        let after = asked(&desk, "zirconium", cx).contains(&name);
        if (before, after) != (is_kept, !is_kept) {
            wrong.push(format!(
                "{old} to {new}: found before {before}, after {after}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Another window can have other words of the same note, and then the same hint stands elsewhere.
#[gpui::test]
async fn a_hint_stays_folded_beside_a_window_with_other_words(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    cx.update_global::<SettingsStore, _>(|store, cx| {
        store.update_user_settings(cx, |settings| {
            settings.workspace.autosave = Some(settings::AutosaveSetting::Off);
        });
    });
    for changes_first in [true, false] {
        let name = format!("Lead {changes_first}");
        let path = format!("{}/{name}.md", path!("/course"));
        let book = "# Lead\n\n> [!hint]- Try it\n> Zirconium.\n\nEnd.\n";
        add(&desk, &path, book, cx).await;
        let note = open_at(&desk, &path, cx).await;
        if !note.read_with(cx, |note, _| is_reading(note)) {
            cx.dispatch_action(ToggleReadingMode);
        }
        wait(800, cx);
        let other = second_view(&desk, &note, &path, Way::OtherWindow, cx).await;
        let other = other.upgrade().expect("open");
        let is_found = asked(&desk, "zirconium", cx).contains(&name);
        assert!(!is_found, "with the same words");
        let changed = if changes_first { &note } else { &other };
        changed.update(cx, |note, cx| {
            note.buffer().update(cx, |buffer, cx| {
                let at = MultiBufferOffset("# Lead".len());
                buffer.edit([(at..at, "\n\nMore words.".repeat(9))], None, cx);
            });
        });
        wait(800, cx);
        let [here, there] = [&note, &other].map(|note| note.read_with(cx, |it, cx| it.text(cx)));
        assert_ne!(here, there);
        let is_found = asked(&desk, "zirconium", cx).contains(&name);
        assert!(
            !is_found,
            "with other words, the first changed {changes_first}"
        );
    }
}
