//! The stand over real notes in a window. The motions are switched off but for
//! the tests that are about them.

use markdown_live_preview::reading::measures::Measures;
use std::{cell::RefCell, path::Path, rc::Rc, sync::Arc, time::Duration};

use editor::{Editor, display_map::ToDisplayPoint as _};
use fs::{FakeFs, Fs as _};
use gpui::{
    App, AppContext as _, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, KeyUpEvent, Keystroke, Pixels,
    PlatformInput, Point, Render, Rgba, Styled as _, TestAppContext, VisualTestContext, Window,
    div, point, px, size,
};
use indoc::indoc;
use language::{Language, LanguageConfig};
use markdown_live_preview::{
    Cover, CoverOf, ToggleSheet, bounds_of, cached_display_formula, choose_row, chosen_row,
    covered_from, lay_cover, lay_sheet,
    reading::{ToggleReadingMode, is_reading},
    thing_containing,
};
use multi_buffer::{MultiBufferOffset, ToOffset as _};
use pretty_assertions::assert_eq;
use project::Project;
use serde_json::json;
use settings::SettingsStore;
use util::path;
use workspace::{Item as _, ModalView, MultiWorkspace, Workspace};

use crate::{TheStand, stand::HOLD};

const ROD: &str = indoc! {r"
    # Hanging steel rod

    ## Question

    A steel rod of length $L = 2\,\text{m}$ carries a load $F$. Find how far its end comes down.

    ### Step 1: Stress

    Spread the force evenly over the section:

    $$
    \sigma = \frac{F}{S}
    $$

    > [!tip] Check the units
    > One newton on a square millimetre is a megapascal.

    ### Step 2: Strain

    Steel stretches in proportion to its stress:

    $$
    \varepsilon = \frac{\sigma}{E} = \frac{120}{210\,000} = 5.7 \cdot 10^{-4} = 0.57 \text{ per thousand of the length of the whole rod}
    $$

    ### Step 3: End

    Every millimetre stretches alike:

    $$
    u = \varepsilon L
    $$
"};

const LECTURE: &str = indoc! {r"
    # Lecture on beams

    ## 1. Assumptions

    Plane sections stay plane.
"};

/// What each number of taps on Space uncovers, from the first step on: the
/// step, and whether its clue and its result show.
const TAPS: [(usize, bool, bool); 7] = [
    (1, false, false),
    (1, true, false),
    (1, true, true),
    (2, false, false),
    (2, false, true),
    (3, false, false),
    (3, false, true),
];

struct Desk {
    workspace: Entity<Workspace>,
    fs: Arc<FakeFs>,
}

impl Desk {
    async fn new(cx: &mut TestAppContext) -> (Self, &mut VisualTestContext) {
        cx.update(|cx| {
            zlog::init_test();
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
            markdown_live_preview::init(cx);
            crate::init(cx);
            cx.set_reduce_motion(true);
        });
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(
            path!("/notes"),
            json!({ "Rod.md": ROD, "Lecture.md": LECTURE }),
        )
        .await;
        let project = Project::test(fs.clone(), [path!("/notes").as_ref()], cx).await;
        project.read_with(cx, |project, _| {
            project.languages().add(language::markdown_lang());
            project.languages().add(Arc::new(Language::new(
                LanguageConfig {
                    name: "Markdown-Inline".into(),
                    hidden: true,
                    ..LanguageConfig::default()
                },
                Some(tree_sitter_md::INLINE_LANGUAGE.into()),
            )));
        });
        let (root, cx) =
            cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
        let workspace = root.read_with(cx, |root, _| root.workspace().clone());
        cx.update(|_, cx| {
            let keymap = settings::DEFAULT_KEYMAP_PATH;
            let keys = settings::KeymapFile::load_asset_allow_partial_failure(keymap, cx);
            cx.bind_keys(keys.expect("the default keymap"));
        });
        resize(1252., 614., cx);
        (Self { workspace, fs }, cx)
    }

    /// Opens the note in reading view.
    async fn read(&self, name: &str, cx: &mut VisualTestContext) -> Entity<Editor> {
        let note = self.open(name, cx).await;
        cx.dispatch_action(ToggleReadingMode);
        draw(cx);
        note
    }

    /// Opens the note to be written.
    async fn open(&self, name: &str, cx: &mut VisualTestContext) -> Entity<Editor> {
        let path = Path::new(path!("/notes")).join(name);
        let item = self
            .workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.open_abs_path(path, workspace::OpenOptions::default(), window, cx)
            })
            .await
            .expect("the note opens");
        draw(cx);
        item.downcast::<Editor>().expect("an editor")
    }

    async fn write(&self, name: &str, text: &str, cx: &mut VisualTestContext) {
        let path = Path::new(path!("/notes")).join(name);
        self.fs.insert_file(path, text.as_bytes().to_vec()).await;
        draw(cx);
    }
}

fn draw(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
}

fn resize(width: f32, height: f32, cx: &mut VisualTestContext) {
    let window = cx.update(|window, _| window.window_handle());
    cx.simulate_window_resize(window, size(px(width), px(height)));
    draw(cx);
}

fn put_cursor(note: &Entity<Editor>, offset: usize, cx: &mut VisualTestContext) {
    note.update_in(cx, |note, window, cx| {
        note.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([MultiBufferOffset(offset)..MultiBufferOffset(offset)]);
        });
    });
    draw(cx);
}

fn cursor(note: &Entity<Editor>, cx: &mut VisualTestContext) -> usize {
    note.update_in(cx, |note, _, cx| {
        let snapshot = note.display_snapshot(cx);
        note.selections
            .newest::<MultiBufferOffset>(&snapshot)
            .head()
            .0
    })
}

fn is_read(note: &Entity<Editor>, cx: &mut VisualTestContext) -> bool {
    note.read_with(cx, |note, _| is_reading(note))
}

fn open_stand(cx: &mut VisualTestContext) {
    cx.dispatch_action(TheStand);
    draw(cx);
}

fn press(cx: &mut VisualTestContext) {
    let keystroke = Keystroke::parse("space").expect("a key");
    cx.update(|window, cx| {
        let event = KeyDownEvent {
            keystroke,
            is_held: false,
            prefer_character_input: false,
        };
        window.dispatch_event(PlatformInput::KeyDown(event), cx);
    });
}

fn release(cx: &mut VisualTestContext) {
    let keystroke = Keystroke::parse("space").expect("a key");
    cx.update(|window, cx| {
        window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
    });
}

fn tap(cx: &mut VisualTestContext) {
    press(cx);
    release(cx);
    draw(cx);
}

fn key(key: &str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(key);
    draw(cx);
}

/// The steps that are drawn, and whether a clue and a result are.
fn shown(cx: &mut VisualTestContext) -> (Vec<usize>, bool, bool) {
    let steps = ["stand-step-1", "stand-step-2", "stand-step-3"];
    let steps = (1..)
        .zip(steps)
        .filter(|(_, step)| cx.debug_bounds(step).is_some())
        .map(|(number, _)| number)
        .collect();
    let clue = cx.debug_bounds("stand-clue").is_some();
    (steps, clue, cx.debug_bounds("stand-result").is_some())
}

fn is_open(cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds("stand").is_some()
}

/// Where every line of the note is that the sheet leaves free.
fn page(note: &Entity<Editor>, cx: &mut VisualTestContext) -> (Vec<Option<Point<Pixels>>>, f64) {
    let sheet = covered(note, cx).map_or(0, |covered| covered.len());
    note.update_in(cx, |editor, window, cx| {
        let snapshot = editor.snapshot(window, cx);
        let text = snapshot.buffer_snapshot().text();
        let free = text[..text.len() - sheet].trim_end().len();
        let lines = text.lines().scan(0, |next, line| {
            let start = *next;
            *next += line.len() + 1;
            Some(start)
        });
        let places = lines
            .take_while(|start| *start < free)
            .map(|start| {
                let start = MultiBufferOffset(start).to_display_point(&snapshot);
                editor.display_to_pixel_point(start, &snapshot, window, cx)
            })
            .collect();
        (places, editor.scroll_position(cx).y)
    })
}

/// What the sheet covers, without the blank lines before it.
fn covered(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Option<String> {
    note.update(cx, |editor, cx| {
        let from = covered_from(editor, cx)?;
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let from = from.to_offset(&snapshot).0;
        Some(snapshot.text()[from..].trim_start().to_string())
    })
}

#[gpui::test]
async fn test_a_note_without_steps_says_so_and_stays_as_it_is(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let note = desk.read("Lecture.md", cx).await;
    let before = page(&note, cx);
    open_stand(cx);
    assert!(!is_open(cx));
    assert_eq!(page(&note, cx), before);
    let said = desk
        .workspace
        .read_with(cx, |workspace, _| workspace.notification_ids().len());
    assert_eq!(said, 1);
}

#[gpui::test]
async fn test_a_note_without_steps_that_is_written_says_so_and_stays_written(
    cx: &mut TestAppContext,
) {
    let (desk, cx) = Desk::new(cx).await;
    let note = desk.open("Lecture.md", cx).await;
    put_cursor(&note, 3, cx);
    open_stand(cx);
    assert!(!is_open(cx));
    assert!(!is_read(&note, cx));
    assert_eq!(cursor(&note, cx), 3);
    assert_eq!(note.read_with(cx, |note, cx| note.text(cx)), LECTURE);
    let said = desk
        .workspace
        .read_with(cx, |workspace, _| workspace.notification_ids().len());
    assert_eq!(said, 1);
}

#[gpui::test]
async fn test_from_writing_the_stand_opens_on_the_step_with_the_cursor(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let note = desk.open("Rod.md", cx).await;
    let second = ROD.find("Steel stretches").expect("the second step");
    put_cursor(&note, second, cx);

    open_stand(cx);
    assert!(is_open(cx));
    assert!(is_read(&note, cx), "the stand lies on a page");
    assert_eq!(shown(cx), (vec![2], false, false));

    key("escape", cx);
    assert!(!is_open(cx));
    assert!(is_read(&note, cx), "Escape gives the page, not the writing");
    assert_eq!(covered(&note, cx), None);
    assert!(cx.update(|window, cx| note.focus_handle(cx).is_focused(window)));
    cx.dispatch_action(ToggleReadingMode);
    draw(cx);
    assert!(!is_read(&note, cx));
    assert_eq!(cursor(&note, cx), second);
    assert_eq!(note.read_with(cx, |note, cx| note.text(cx)), ROD);

    // What was uncovered on the stand covers nothing of the page.
    open_stand(cx);
    tap(cx);
    key("escape", cx);
    assert_eq!(covered(&note, cx), None);
    cx.dispatch_action(ToggleReadingMode);
    draw(cx);
    assert_eq!(cursor(&note, cx), second);
}

#[gpui::test]
async fn test_from_writing_with_the_cursor_in_no_step_the_first_is_shown(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let note = desk.open("Rod.md", cx).await;
    put_cursor(&note, 3, cx);
    open_stand(cx);
    assert_eq!(shown(cx), (vec![1], false, false));
}

#[gpui::test]
async fn test_a_cursor_out_of_sight_is_where_it_was_after_the_stand(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let note = desk.open("Rod.md", cx).await;
    resize(1252., 220., cx);
    let third = ROD.find("Every millimetre").expect("the third step");
    put_cursor(&note, third, cx);
    note.update_in(cx, |editor, window, cx| {
        editor.set_scroll_position(gpui::point(0., 0.), window, cx);
    });
    draw(cx);

    open_stand(cx);
    assert_eq!(shown(cx), (vec![3], false, false));
    key("escape", cx);
    // The page is brought to the place over the next frames.
    for _ in 0..8 {
        frame(cx);
    }
    assert_eq!(cursor(&note, cx), third);
    cx.dispatch_action(ToggleReadingMode);
    draw(cx);
    assert_eq!(cursor(&note, cx), third);
}

#[gpui::test]
async fn test_from_writing_unsaved_words_stay_as_they_are(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let note = desk.open("Rod.md", cx).await;
    let second = ROD.find("Steel stretches").expect("the second step");
    put_cursor(&note, second, cx);
    cx.simulate_input("Now ");
    draw(cx);
    let written = note.read_with(cx, |note, cx| note.text(cx));
    assert!(written.contains("Now Steel stretches"));

    open_stand(cx);
    assert_eq!(shown(cx), (vec![2], false, false));
    key("escape", cx);
    cx.dispatch_action(ToggleReadingMode);
    draw(cx);
    assert_eq!(note.read_with(cx, |note, cx| note.text(cx)), written);
    assert!(
        note.read_with(cx, |note, cx| note.buffer().read(cx).read(cx).len().0
            > ROD.len())
    );
    assert!(note.read_with(cx, |note, cx| note.is_dirty(cx)));
    assert_eq!(cursor(&note, cx), second + "Now ".len());
    let saved = desk.fs.load(path!("/notes/Rod.md").as_ref()).await;
    assert_eq!(saved.expect("the file is there"), ROD);
}

#[gpui::test]
async fn test_the_keys_go_on_and_back_and_never_show_a_result_too_early(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.read("Rod.md", cx).await;
    open_stand(cx);
    let state = |taps: usize| {
        let (step, clue, result) = TAPS[taps];
        (vec![step], clue, result)
    };
    for taps in 0..TAPS.len() {
        assert_eq!(shown(cx), state(taps), "after {taps} taps");
        if taps + 1 < TAPS.len() {
            tap(cx);
        }
    }
    for taps in (0..TAPS.len()).rev() {
        assert_eq!(shown(cx), state(taps), "back to {taps} taps");
        key(if taps % 2 == 0 { "up" } else { "backspace" }, cx);
    }
    assert_eq!(shown(cx), state(0), "there is nothing before the first");

    tap(cx);
    tap(cx);
    key("tab", cx);
    assert_eq!(shown(cx), state(0), "covered to be written once more");
}

#[gpui::test]
async fn test_space_held_shows_the_question_and_does_not_go_on(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.read("Rod.md", cx).await;
    open_stand(cx);
    let before = shown(cx);
    press(cx);
    cx.executor().advance_clock(HOLD - Duration::from_millis(1));
    draw(cx);
    assert_eq!(cx.debug_bounds("stand-look"), None);
    cx.executor().advance_clock(Duration::from_millis(1));
    draw(cx);
    assert!(cx.debug_bounds("stand-look").is_some());
    release(cx);
    draw(cx);
    assert_eq!(cx.debug_bounds("stand-look"), None);
    assert_eq!(shown(cx), before);
}

#[gpui::test]
async fn test_escape_gives_the_page_back_from_anywhere(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let note = desk.read("Rod.md", cx).await;
    note.update_in(cx, |editor, window, cx| {
        editor.set_scroll_position(gpui::point(0., 1.5), window, cx);
    });
    draw(cx);
    let before = page(&note, cx);
    for taps in 0..TAPS.len() {
        open_stand(cx);
        for _ in 0..taps {
            tap(cx);
        }
        key("escape", cx);
        assert!(!is_open(cx), "after {taps} taps");
        assert_eq!(covered(&note, cx), None, "after {taps} taps");
        assert_eq!(page(&note, cx), before, "after {taps} taps");
        assert!(cx.update(|window, cx| note.focus_handle(cx).is_focused(window)));
    }
    assert_eq!(note.read_with(cx, |note, cx| note.text(cx)), ROD);
}

#[gpui::test]
async fn test_other_keys_leave_no_trace_in_the_note(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let note = desk.read("Rod.md", cx).await;
    let state = |cx: &mut VisualTestContext| {
        let place = note.read_with(cx, |note, _| *note.selections.newest_anchor());
        (page(&note, cx), place)
    };
    let before = state(cx);
    open_stand(cx);
    for other in [
        "down",
        "left",
        "right",
        "pagedown",
        "end",
        "home",
        "ctrl-end",
        "ctrl-down",
        "enter",
        "j",
        "shift-space",
        "shift-down",
        "ctrl-a",
        "delete",
    ] {
        key(other, cx);
        assert_eq!(shown(cx), (vec![1], false, false), "{other}");
    }
    key("escape", cx);
    assert_eq!(state(cx), before);
    assert_eq!(note.read_with(cx, |note, cx| note.text(cx)), ROD);
}

#[gpui::test]
async fn test_the_stand_leaves_a_sheet_as_it_lay(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let note = desk.read("Rod.md", cx).await;
    // A sheet after step 1, which says where to begin.
    let after_step_1 = ROD.find("is a megapascal.").expect("end of step 1");
    note.update_in(cx, |note, window, cx| {
        let snapshot = note.buffer().read(cx).snapshot(cx);
        let below = snapshot.anchor_after(MultiBufferOffset(after_step_1));
        lay_sheet(note, below, window, cx);
    });
    draw(cx);
    let lay = covered(&note, cx);
    assert!(lay.is_some());

    open_stand(cx);
    assert_eq!(shown(cx), (vec![2], false, false));
    tap(cx);
    tap(cx);
    key("escape", cx);
    assert_eq!(covered(&note, cx), lay, "after uncovering and Escape");

    // Gone through to the end, the page is as it was all the same.
    open_stand(cx);
    for _ in 0..4 {
        assert!(is_open(cx));
        tap(cx);
    }
    assert!(!is_open(cx));
    assert_eq!(covered(&note, cx), lay, "after the last step");
}

#[gpui::test]
async fn test_keys_for_the_page_do_nothing_on_the_stand(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    cx.update(|_, cx| {
        command_palette_hooks::init(cx);
        suzuri_asked::init(cx);
    });
    let note = desk.read("Rod.md", cx).await;
    open_stand(cx);
    key("?", cx);
    tap(cx);
    assert_eq!(shown(cx), (vec![1], true, false));
    key("tab", cx);
    let reading = if cfg!(target_os = "macos") {
        "cmd-e"
    } else {
        "ctrl-e"
    };
    for other in ["?", "a", "f7", "shift-f7", reading, "enter"] {
        key(other, cx);
        assert!(is_open(cx), "{other}");
        assert!(is_read(&note, cx), "{other}");
        assert_eq!(covered(&note, cx), None, "{other}");
    }
    // Run from elsewhere than a key, the question does not open under the stand
    // and take the keys from it.
    cx.dispatch_action(suzuri_asked::AskHere);
    draw(cx);
    tap(cx);
    assert_eq!(shown(cx), (vec![1], true, false));
    key("tab", cx);
    assert_eq!(shown(cx), (vec![1], false, false));
    tap(cx);
    assert_eq!(shown(cx), (vec![1], true, false));
    key("escape", cx);
    assert!(!is_open(cx));
}

/// Stands for the file finder, or anything else that lies over the window.
struct Over(FocusHandle);

gpui::actions!(stand_test, [OpenOver]);

impl EventEmitter<DismissEvent> for Over {}

impl Focusable for Over {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.0.clone()
    }
}

impl ModalView for Over {}

impl Render for Over {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().track_focus(&self.0)
    }
}

#[gpui::test]
async fn test_the_stand_has_its_keys_again_after_something_over_it(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.read("Rod.md", cx).await;
    open_stand(cx);
    let shortcut = if cfg!(target_os = "macos") {
        "cmd-p"
    } else {
        "ctrl-p"
    };
    desk.workspace.update(cx, |workspace, cx| {
        cx.bind_keys([gpui::KeyBinding::new(shortcut, OpenOver, Some("Workspace"))]);
        workspace.register_action(|workspace, _: &OpenOver, window, cx| {
            workspace.toggle_modal(window, cx, |_, cx| Over(cx.focus_handle()));
        });
        cx.notify();
    });
    draw(cx);
    key(shortcut, cx);
    assert!(desk.workspace.read_with(cx, |workspace, cx| {
        workspace.active_modal::<Over>(cx).is_some()
    }));
    key(shortcut, cx);
    assert!(desk.workspace.read_with(cx, |workspace, cx| {
        workspace.active_modal::<Over>(cx).is_none()
    }));
    tap(cx);
    assert_eq!(shown(cx), (vec![1], true, false));
    key("escape", cx);
    assert!(!is_open(cx));
}

#[gpui::test]
async fn test_all_steps_have_one_size_of_letters_and_nothing_is_cut(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    // No step has anything from another, so that the only formula drawn is the result.
    let note = ROD
        .replace(r"\frac{\sigma}{E}", r"\frac{s}{E}")
        .replace(r"\varepsilon L", "e l");
    desk.write("Bars.md", &note, cx).await;
    desk.read("Bars.md", cx).await;
    for (width, height) in [(1252., 614.), (1900., 1000.), (640., 720.)] {
        resize(width, height, cx);
        open_stand(cx);
        let mut letters = Vec::new();
        for latex in [
            r"\sigma = \frac{F}{S}",
            r"\varepsilon = \frac{s}{E} = \frac{120}{210\,000} = 5.7 \cdot 10^{-4} = 0.57 \text{ per thousand of the length of the whole rod}",
            "u = e l",
        ] {
            while !shown(cx).2 {
                tap(cx);
            }
            let formula = cx.update(|_, cx| cached_display_formula(latex, cx));
            let formula = formula.expect("it is typeset");
            let bounds = cx.debug_bounds("mdlp-layer-formula").expect("it is drawn");
            assert!(bounds.right() < px(width) && bounds.left() > px(0.));
            letters.push(bounds.size.height / px(formula.height_em));
            let ledge = cx.debug_bounds("stand-ledge").expect("a ledge");
            assert!(bounds.bottom() < ledge.top());
            tap(cx);
        }
        // The window puts them on whole pixels.
        let rounding = letters[0] * 0.02;
        assert!((letters[0] - letters[2]).abs() < rounding, "{letters:?}");
        // The widest is made smaller by itself where the others would get too small to be
        // read.
        assert!(letters[1] <= letters[0] + rounding, "{letters:?}");
        assert!(
            width < 1000. || letters[1] > letters[0] * 0.85,
            "{letters:?}"
        );
    }
}

#[gpui::test]
async fn test_the_foot_says_how_to_go_back(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.read("Rod.md", cx).await;
    open_stand(cx);
    let is_there = |name: &'static str, cx: &mut VisualTestContext| {
        draw(cx);
        cx.debug_bounds(name).is_some()
    };
    assert!(!is_there("stand-back", cx), "nothing is behind");
    assert!(is_there("stand-held", cx));
    tap(cx);
    tap(cx);
    tap(cx);
    assert_eq!(shown(cx), (vec![2], false, false));
    for (width, height) in [(1252., 614.), (640., 720.)] {
        resize(width, height, cx);
        let mut ends = px(0.);
        let mut line = None;
        for name in ["stand-on", "stand-back", "stand-held", "stand-close"] {
            let Some(words) = cx.debug_bounds(name) else {
                assert!(name == "stand-held" && width < 900., "{name} at {width}");
                continue;
            };
            assert!(words.left() >= ends, "{name} at {width}");
            let line = *line.get_or_insert(words.size.height);
            assert_eq!(words.size.height, line, "{name} at {width} has one line");
            ends = words.right();
        }
        assert!(ends <= px(width), "{ends:?} at {width}");
    }
    key("left", cx);
    assert_eq!(shown(cx), (vec![1], true, true));
    let words = cx.debug_bounds("stand-back").expect("the words");
    cx.simulate_click(words.center(), gpui::Modifiers::default());
    draw(cx);
    assert_eq!(shown(cx), (vec![1], true, false));
}

#[gpui::test]
async fn test_formulas_are_there_in_the_first_frame(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.read("Rod.md", cx).await;
    cx.update(|window, cx| {
        window.dispatch_action(Box::new(TheStand), cx);
    });
    // Without a turn for the background, which is where formulas are typeset.
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
    });
    assert!(is_open(cx));
    tap(cx);
    tap(cx);
    assert!(cx.debug_bounds("mdlp-layer-formula").is_some());
    assert_eq!(cx.debug_bounds("mdlp-layer-latex"), None);
}

#[gpui::test]
async fn test_what_a_step_needs_stands_at_the_side_or_at_the_foot(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.read("Rod.md", cx).await;
    open_stand(cx);
    for _ in 0..3 {
        tap(cx);
    }
    // The stress that the note finds in the step before, also without a second file.
    assert!(cx.debug_bounds("stand-need-1").is_some());
    key("escape", cx);

    let study = json!({ "list": [r"\sigma  stress", r"E  stiffness  value: $210$ GPa"] });
    desk.write("Rod.study", &study.to_string(), cx).await;
    open_stand(cx);
    for _ in 0..3 {
        tap(cx);
    }
    assert_eq!(shown(cx).0, [2]);
    let need = cx.debug_bounds("stand-need-1").expect("what it needs");
    let step = cx.debug_bounds("stand-step-2").expect("the step");
    let ledge = cx.debug_bounds("stand-ledge").expect("the ledge");
    assert!(need.left() >= step.right() && need.bottom() < ledge.top());

    resize(640., 720., cx);
    let need = cx.debug_bounds("stand-need-1").expect("what it needs");
    let ledge = cx.debug_bounds("stand-ledge").expect("the ledge");
    assert!(need.top() > ledge.bottom() && need.right() < px(640.));
}

/// Two laws of one box have its name under them once, and at the foot each has its own.
#[gpui::test]
async fn things_from_one_place_share_their_caption(cx: &mut TestAppContext) {
    let note = "# Pipe\n\n## Question\n\nFind the loss.\n\n> [!info] Formulas used\n> $$\n\
                > v = Q / S\n> $$\n>\n> $$\n> h = k v^2\n> $$\n\n### Step 1: Put in\n\n\
                Both laws:\n\n$$\nv = 12,\\quad h = 48\n$$\n";
    let (desk, cx) = Desk::new(cx).await;
    desk.write("Pipe.md", note, cx).await;
    desk.read("Pipe.md", cx).await;
    open_stand(cx);
    let height = |name: &'static str, cx: &mut VisualTestContext| {
        cx.debug_bounds(name).expect("a law").size.height
    };
    resize(1280., 900., cx);
    let [first, second] = ["stand-need-1", "stand-need-2"].map(|name| height(name, cx));
    assert!(first + px(10.) < second, "{first:?} {second:?}");
    resize(700., 900., cx);
    let [first, second] = ["stand-need-1", "stand-need-2"].map(|name| height(name, cx));
    assert!(first + px(10.) > second, "{first:?} {second:?}");
}

/// All of it can be read there, and nothing has to be pushed sideways.
#[gpui::test]
async fn test_a_table_that_a_step_goes_on_from_stands_at_the_side(cx: &mut TestAppContext) {
    let note = indoc! {r"
        # Springs

        ## Question

        Find the pull of the springs.

        ### Step 1: List them

        | Spring | $L_s$ | $k_s$ | Colour of the paint | Kept in |
        | --- | --- | --- | --- | --- |
        | 1 | $L$ | $k$ | red with a blue band | the left box |
        | 2 | $2 L$ | $k/2$ | blue with a red band | the right box |

        ### Step 2: Stretch them

        Each one is longer by $L_s / 10$:

        $$
        F_s = k_s L_s / 10
        $$
    "};
    let (desk, cx) = Desk::new(cx).await;
    desk.write("Springs.md", note, cx).await;
    desk.read("Springs.md", cx).await;
    open_stand(cx);
    for _ in 0..4 {
        if cx.debug_bounds("stand-step-2").is_some() {
            break;
        }
        tap(cx);
    }
    for (width, height) in [(1280., 900.), (700., 900.)] {
        resize(width, height, cx);
        let need = cx.debug_bounds("stand-need-1").expect("the table");
        assert!(need.size.height > px(60.), "three rows: {need:?}");
        assert!(need.left() > px(0.) && need.right() < px(width));
        assert_eq!(cx.debug_bounds("stand-sideways"), None);
    }
}

#[gpui::test]
async fn test_the_stand_shows_the_picture_that_the_book_keeps(cx: &mut TestAppContext) {
    const DRAWING: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="40"/>"#;
    let (desk, cx) = Desk::new(cx).await;
    let study = json!({ "beside": [
        { "at": "Spread the force", "book": "Formula Book#Stress" },
    ] });
    let book = "# Formula Book\n\n## Stress\n\n![[stress.svg]]\n\n## Strain\n\nNone.\n";
    // Pictures are read from the disk, notes from the project.
    let folder = tempfile::tempdir().expect("a folder");
    let folder = std::fs::canonicalize(folder.path()).expect("its own name");
    desk.fs.create_dir(&folder).await.expect("a folder");
    let study = study.to_string();
    for (name, text) in [
        ("Rod.md", ROD),
        ("Rod.study", &study),
        ("Formula Book.md", book),
        ("stress.svg", DRAWING),
    ] {
        std::fs::write(folder.join(name), text).expect("a file");
        desk.fs
            .insert_file(folder.join(name), text.as_bytes().to_vec())
            .await;
    }
    desk.read(folder.join("Rod.md").to_str().expect("a path"), cx)
        .await;
    open_stand(cx);
    // What the working leans on comes with its result at the latest.
    for _ in 0..2 {
        if cx.debug_bounds("stand-need-picture").is_some() {
            break;
        }
        tap(cx);
    }
    assert!(cx.debug_bounds("stand-need-picture").is_some());
    assert_eq!(shown(cx).0, [1]);
}

#[gpui::test]
async fn test_the_stand_brings_what_a_step_takes_over(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let strain = r"\varepsilon = \frac{\sigma}{E} = \frac{120}{210\,000} = 5.7 \cdot 10^{-4} = 0.57 \text{ per thousand of the length of the whole rod}";
    let study = json!({ "uses": [{ "from": strain, "at": [{ "at": "Every millimetre" }] }] });
    desk.write("Rod.study", &study.to_string(), cx).await;
    desk.read("Rod.md", cx).await;
    open_stand(cx);
    while shown(cx).0 != [3] {
        tap(cx);
    }
    assert!(cx.debug_bounds("stand-need-1").is_some());
}

/// What says the result of a step does not walk over to it before the result is asked for.
#[gpui::test]
async fn test_what_says_the_result_does_not_walk_over_before_it(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let note = "# Rod\n\n## Question\n\nFind the end.\n\n### Step 1: End\n\nStretch it:\n\n\
        $$\nu = \\varepsilon L\n$$\n\n### Step 2: Check\n\nSo once more:\n\n$$\nu = \\varepsilon L\n$$\n";
    let study = json!({ "uses": [{ "from": r"u = \varepsilon L", "nth": [1, 2], "at": [
        { "at": "So once more:" },
    ] }] });
    desk.write("Lecture.md", note, cx).await;
    desk.write("Lecture.study", &study.to_string(), cx).await;
    desk.read("Lecture.md", cx).await;
    cx.update(|_, cx| cx.set_reduce_motion(false));
    cx.update(|window, cx| window.dispatch_action(Box::new(TheStand), cx));
    let settle = |cx: &mut VisualTestContext| {
        for _ in 0..80 {
            frame(cx);
        }
    };
    settle(cx);
    // The result of the first step, and on to the second.
    tap(cx);
    settle(cx);
    press(cx);
    release(cx);
    for _ in 0..80 {
        frame(cx);
        assert_eq!(cx.debug_bounds("stand-walk"), None);
        assert_eq!(cx.debug_bounds("stand-need-1"), None);
    }
    assert!(cx.debug_bounds("stand-step-2").is_some());
    tap(cx);
    settle(cx);
    assert!(cx.debug_bounds("stand-need-1").is_some());
}

#[gpui::test]
async fn test_another_text_puts_the_stand_away(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let note = desk.read("Rod.md", cx).await;
    open_stand(cx);
    tap(cx);
    note.update(cx, |note, cx| {
        note.buffer().update(cx, |buffer, cx| {
            let start = MultiBufferOffset(0)..MultiBufferOffset(0);
            buffer.edit([(start, "\n")], None, cx);
            buffer.undo(cx);
        });
    });
    draw(cx);
    assert!(!is_open(cx));
    assert!(cx.update(|window, cx| note.focus_handle(cx).is_focused(window)));

    open_stand(cx);
    assert!(is_open(cx));
    desk.write("Rod.md", &ROD.replace("Step 3", "Step 4"), cx)
        .await;
    assert!(!is_open(cx));
    assert_eq!(covered(&note, cx), None);
}

/// Goes through every key at many moments of the movement before, and looks at
/// every frame.
#[gpui::test]
async fn test_no_two_things_are_in_one_place_while_they_move(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let study = json!({
        "list": [r"\sigma  stress", r"\varepsilon  strain", "E  stiffness  value: 210", "L  length  value: 2"],
        "beside": [{ "at": "Steel stretches", "book": "Book#Hooke", "formula": r"\sigma = E \varepsilon" }],
    });
    desk.write("Rod.study", &study.to_string(), cx).await;
    let note = desk.read("Rod.md", cx).await;
    let before = page(&note, cx);
    cx.update(|_, cx| cx.set_reduce_motion(false));
    let mut has_walked = false;
    for frames in [1, 7, 16, 40] {
        cx.update(|window, cx| window.dispatch_action(Box::new(TheStand), cx));
        for key in [
            "space",
            "space",
            "space",
            "backspace",
            "space",
            "space",
            "space",
            "up",
            "up",
            "space",
            "tab",
            "space",
            "space",
            "escape",
        ] {
            for _ in 0..frames {
                frame(cx);
                let things = [
                    "stand-step-1",
                    "stand-step-2",
                    "stand-step-3",
                    "stand-result",
                    "stand-clue",
                    "stand-need-1",
                    "stand-need-2",
                    "stand-need-3",
                    "stand-walk",
                ];
                let places = things
                    .into_iter()
                    .filter_map(|thing| Some((thing, cx.debug_bounds(thing)?)))
                    .collect::<Vec<_>>();
                has_walked |= cx.debug_bounds("stand-walk").is_some();
                for (index, (thing, place)) in places.iter().enumerate() {
                    for (other, other_place) in &places[index + 1..] {
                        assert!(
                            !place.intersects(other_place),
                            "{thing} {place:?} and {other} {other_place:?} before {key}, {frames} frames each"
                        );
                    }
                }
            }
            if key == "space" {
                press(cx);
                release(cx);
            } else {
                cx.simulate_keystrokes(key);
            }
        }
        for _ in 0..20 {
            frame(cx);
        }
        draw(cx);
        assert!(!is_open(cx));
        assert_eq!(covered(&note, cx), None);
        assert_eq!(page(&note, cx), before);
    }
    assert!(has_walked);
}

fn frame(cx: &mut VisualTestContext) {
    cx.executor().advance_clock(Duration::from_millis(16));
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.simulate_next_frame(cx);
        window.draw(cx).clear(cx);
    });
}

/// A figure stands on the stand in the light of the lamp, as on the page: the one of a step, and
/// the one of the question while Space is held.
#[gpui::test]
async fn test_the_lamp_lights_the_pictures_of_the_stand(cx: &mut TestAppContext) {
    use gpui::{Hsla, rgb};
    use pdf_viewer::lamp_pictures::{self, Lines, PictureLight};

    const DRAWING: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="#fff"/></svg>"##;
    const NOTE: &str = "# Beam\n\n## Question\n\nSee the drawing.\n\n![](q.svg)\n\n\
                        ### Step 1\n\nThe loads:\n\n![](a.svg)\n\nThey balance.\n";

    let (desk, cx) = Desk::new(cx).await;
    // Pictures are read from the disk, the note from the project.
    let folder = tempfile::tempdir().expect("a folder");
    let folder = std::fs::canonicalize(folder.path()).expect("its own name");
    desk.fs.create_dir(&folder).await.expect("a folder");
    for (name, text) in [("Beam.md", NOTE), ("a.svg", DRAWING), ("q.svg", DRAWING)] {
        std::fs::write(folder.join(name), text).expect("a file");
        desk.fs
            .insert_file(folder.join(name), text.as_bytes().to_vec())
            .await;
    }
    desk.read(folder.join("Beam.md").to_str().expect("a path"), cx)
        .await;

    let card = Hsla::from(rgb(0x12ab34));
    cx.update(|_, cx| {
        let light = PictureLight {
            lines: Lines::Light,
            paper: gpui::white(),
            rim: None,
            card,
            drawing_opacity: 0.9,
            photo_opacity: 0.6,
            both: false,
        };
        lamp_pictures::set_light(Some(light), cx);
    });
    // Whether a card is painted in the middle of the stand's picture.
    let has_card = |cx: &mut VisualTestContext| {
        draw(cx);
        let picture = cx.debug_bounds("stand-picture").expect("a figure");
        cx.update(|window, _| {
            let scale = window.scale_factor();
            window
                .painted_quads()
                .iter()
                .filter(|quad| quad.background == card.into())
                .any(|quad| {
                    let middle = quad.bounds.center();
                    let middle = gpui::point(px(middle.x.0 / scale), px(middle.y.0 / scale));
                    let off = middle - picture.center();
                    off.x.abs() < px(2.) && off.y.abs() < px(2.)
                })
        })
    };

    open_stand(cx);
    assert!(is_open(cx), "the stand");
    press(cx);
    cx.executor().advance_clock(HOLD);
    assert!(has_card(cx), "the figure that is looked at");
    release(cx);

    // On, until the step shows its own.
    for _ in 0..3 {
        if cx.debug_bounds("stand-picture").is_some() {
            break;
        }
        tap(cx);
    }
    assert!(has_card(cx), "the figure of the step");
}

/// With a drawing of its own a step does not hide that of the statement.
#[gpui::test]
async fn test_tab_goes_on_to_the_drawing_of_the_statement(cx: &mut TestAppContext) {
    const NOTE: &str = "# Beam\n\n## Question\n\nFind the force.\n\n![](q.svg)\n\n\
                        ### Step 1\n\nCut here:\n\n![](a.svg)\n\n$$\nN = F\n$$\n\n\
                        ### Step 2\n\nDivide:\n\n$$\ns = N / S\n$$\n";
    let (desk, cx) = Desk::new(cx).await;
    let folder = tempfile::tempdir().expect("a folder");
    let folder = std::fs::canonicalize(folder.path()).expect("its own name");
    desk.fs.create_dir(&folder).await.expect("a folder");
    let drawing = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"/>"##;
    for (name, text) in [("Beam.md", NOTE), ("a.svg", drawing), ("q.svg", drawing)] {
        std::fs::write(folder.join(name), text).expect("a file");
        desk.fs
            .insert_file(folder.join(name), text.as_bytes().to_vec())
            .await;
    }
    desk.read(folder.join("Beam.md").to_str().expect("a path"), cx)
        .await;
    open_stand(cx);
    let looks_at = |cx: &mut VisualTestContext| {
        draw(cx);
        let names = ["stand-look-at-a.svg", "stand-look-at-q.svg"];
        names.map(|name| cx.debug_bounds(name).is_some())
    };
    press(cx);
    cx.executor().advance_clock(HOLD);
    assert_eq!(looks_at(cx), [true, false], "that of the step");
    key("tab", cx);
    assert_eq!(looks_at(cx), [false, true], "that of the statement");
    key("tab", cx);
    assert_eq!(looks_at(cx), [false, false], "the words");
    key("tab", cx);
    assert_eq!(looks_at(cx), [true, false], "and the first again");
    release(cx);
}

/// Runs what it is given as it is drawn, as a view of its own.
struct Probe(Rc<dyn Fn(&mut Window, &mut App)>);

impl Render for Probe {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let paint = self.0.clone();
        gpui::canvas(move |_, window, cx| paint(window, cx), |_, _, _, _| {}).size_full()
    }
}

/// A drawing made with dark ink is fitted to the dark page on the stand too: the stand shows the
/// pictures of the page, and does not load them a way of its own.
#[gpui::test]
async fn test_the_stand_shows_a_dark_drawing_on_a_dark_page(cx: &mut TestAppContext) {
    const DRAWING: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><path d="M0 10H40" stroke="#1b1b2b" stroke-width="6"/></svg>"##;
    // Far down, so that the page itself has not asked for the drawing.
    let before = "A line of the lecture.\n\n".repeat(80);
    let note = format!(
        "# Beam\n\n{before}## Question\n\nFind the load.\n\n### Step 1\n\nThe loads:\n\n\
         ![](a.svg)\n\nThey balance.\n"
    );

    let (desk, cx) = Desk::new(cx).await;
    // Pictures are read from the disk, the note from the project.
    let folder = tempfile::tempdir().expect("a folder");
    let folder = std::fs::canonicalize(folder.path()).expect("its own name");
    desk.fs.create_dir(&folder).await.expect("a folder");
    for (name, text) in [("Beam.md", note.as_str()), ("a.svg", DRAWING)] {
        std::fs::write(folder.join(name), text).expect("a file");
        desk.fs
            .insert_file(folder.join(name), text.as_bytes().to_vec())
            .await;
    }
    let note = desk
        .read(folder.join("Beam.md").to_str().expect("a path"), cx)
        .await;
    open_stand(cx);
    for _ in 0..3 {
        if cx.debug_bounds("stand-picture").is_some() {
            break;
        }
        tap(cx);
    }
    draw(cx);
    cx.debug_bounds("stand-picture").expect("the figure");

    // Asked for in one frame and without waiting: only what the stand has had made is there.
    let path = folder.join("a.svg");
    let source = cx.update(|_, cx| markdown_live_preview::picture_source(&note, &path, cx));
    let gpui::ImageSource::Custom(load) = source else {
        panic!("a picture of the note");
    };
    let picture = Rc::new(RefCell::new(None));
    let probe = cx.update(|_, cx| {
        let picture = picture.clone();
        cx.new(|_| {
            Probe(Rc::new(move |window, cx| {
                *picture.borrow_mut() = load(window, cx);
            }))
        })
    });
    cx.draw(point(px(0.), px(0.)), size(px(40.), px(20.)), |_, _| {
        probe.into_any_element()
    });
    let picture = picture.borrow().clone();
    let picture = picture.expect("made for the stand").expect("a drawing");

    cx.update(|_, cx| {
        let page = markdown_live_preview::page_colors(cx);
        assert!(page.is_dark());
        assert_eq!(suzuri_ink::made_for(picture.id, cx), Some(page));
        let pixels = picture.as_bytes(0).expect("pixels");
        let width = i32::from(picture.size(0).width) as usize;
        let middle = (picture.size(0).height.0 as usize / 2 * width + width / 2) * 4;
        let line = Hsla::from(Rgba {
            r: f32::from(pixels[middle + 2]) / 255.,
            g: f32::from(pixels[middle + 1]) / 255.,
            b: f32::from(pixels[middle]) / 255.,
            a: 1.,
        });
        let ratio = suzuri_ink::contrast(line, page.ground);
        assert!(ratio >= 3., "the line on the dark page: {ratio:.2}");
    });
}

/// Which of the first twelve pieces of a result are in sight.
fn pieces_in_sight(cx: &mut VisualTestContext) -> Vec<usize> {
    const PIECES: [&str; 12] = [
        "stand-piece-1",
        "stand-piece-2",
        "stand-piece-3",
        "stand-piece-4",
        "stand-piece-5",
        "stand-piece-6",
        "stand-piece-7",
        "stand-piece-8",
        "stand-piece-9",
        "stand-piece-10",
        "stand-piece-11",
        "stand-piece-12",
    ];
    (1..)
        .zip(PIECES)
        .filter(|(_, piece)| cx.debug_bounds(piece).is_some())
        .map(|(number, _)| number)
        .collect()
}

async fn open_long<'a>(
    note: &str,
    cx: &'a mut TestAppContext,
) -> (Desk, &'a mut VisualTestContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.write("Long.md", note, cx).await;
    desk.read("Long.md", cx).await;
    (desk, cx)
}

#[gpui::test]
async fn test_a_long_result_is_turned_to_and_nothing_of_it_is_lost(cx: &mut TestAppContext) {
    let formulas = (1..=5)
        .map(|index| format!("$$\na_{index} = \\frac{{b}}{{c}}\n$$\n\n"))
        .collect::<String>();
    let paragraphs = (0..6)
        .map(|index| format!("Paragraph {index} says more about the load than anybody asked.\n\n"))
        .collect::<String>();
    let note = format!(
        "# Girder\n\n## Question\n\nFind the reaction.\n\n### Step 1\n\nThe girder:\n\n\
         {formulas}{paragraphs}### Step 2\n\nDone.\n"
    );
    let (_desk, cx) = open_long(&note, cx).await;
    let page = cx.update(|_, cx| Measures::new(cx).text_size());
    resize(1252., 430., cx);
    open_stand(cx);
    tap(cx);

    let mut leaves = vec![pieces_in_sight(cx)];
    while cx.debug_bounds("stand-more").is_some() {
        let ledge = cx.debug_bounds("stand-ledge").expect("a ledge");
        let result = cx.debug_bounds("stand-result").expect("a result");
        assert!(result.bottom() < ledge.top(), "{result:?} {ledge:?}");
        let say = cx.debug_bounds("stand-say").expect("the head");
        assert!(say.bottom() <= result.top(), "{say:?} {result:?}");
        assert!(leaves.len() < 12, "{leaves:?}");
        tap(cx);
        leaves.push(pieces_in_sight(cx));
    }
    assert!(leaves.len() > 1, "{leaves:?}");
    let seen = leaves.concat();
    assert_eq!(seen, (1..=11).collect::<Vec<_>>(), "{leaves:?}");
    let mark = cx.debug_bounds("stand-say").expect("the head");
    assert!(mark.size.height < page * 3., "{mark:?}");

    // Back a leaf at a time, and on again, and then the next step.
    key("backspace", cx);
    assert_eq!(pieces_in_sight(cx), leaves[leaves.len() - 2]);
    tap(cx);
    assert_eq!(pieces_in_sight(cx), leaves[leaves.len() - 1]);
    tap(cx);
    assert_eq!(shown(cx), (vec![2], false, false));
    key("backspace", cx);
    assert_eq!(pieces_in_sight(cx), leaves[leaves.len() - 1]);
    key("tab", cx);
    assert_eq!(shown(cx), (vec![1], false, false));

    // From the last leaf of a small window, a large one has fewer before it.
    tap(cx);
    for _ in 1..leaves.len() {
        tap(cx);
    }
    resize(1252., 900., cx);
    assert_eq!(cx.debug_bounds("stand-more"), None);
    let on_one_leaf = pieces_in_sight(cx);
    key("backspace", cx);
    assert!(
        !shown(cx).2 || pieces_in_sight(cx) != on_one_leaf,
        "one key goes back by one: {on_one_leaf:?}"
    );
}

/// One key brings one result: words that lead to another are read first, as a task.
#[gpui::test]
async fn test_a_second_result_of_a_step_is_asked_for_by_itself(cx: &mut TestAppContext) {
    let derivation = (1..=3)
        .map(|index| {
            format!("Then comes the next line:\n\n$$\na_{index} = \\frac{{b}}{{c}}\n$$\n\n")
        })
        .collect::<String>();
    let note = format!(
        "# Girder\n\n## Question\n\nFind the reaction.\n\n### Step 1\n\nThe girder:\n\n\
         $$\na_0 = b\n$$\n\n{derivation}### Step 2\n\nThe end:\n\n$$\na = 0\n$$\n"
    );
    let (_desk, cx) = open_long(&note, cx).await;
    open_stand(cx);
    for task in 1..=4 {
        assert!(task == 4 || shown(cx).0 == [task]);
        assert!(!shown(cx).2, "the words of task {task} come first");
        tap(cx);
        assert_eq!(pieces_in_sight(cx), [1], "task {task}");
        assert!(shown(cx).2);
        tap(cx);
    }
    // The last one, and back through the results.
    assert!(!shown(cx).2);
    key("backspace", cx);
    assert!(shown(cx).2);
    key("backspace", cx);
    assert!(!shown(cx).2);
}

/// A step in words has its line, and one without any is there once on each way.
#[gpui::test]
async fn every_key_shows_something_else_where_steps_have_few_words(cx: &mut TestAppContext) {
    let note = "# Rod\n\n## Question\n\nFind the ends.\n\n### Step 1: Left end\n\n\
                The wall holds it, so $A = 0$.\n\n### Step 2: Turn the page\n\n\
                ### Step 3: Both\n\n$$\nu = B x,\\quad A = 0\n$$\n";
    let (_desk, cx) = open_long(note, cx).await;
    open_stand(cx);
    let states = [(1, false), (1, true), (2, false), (3, false), (3, true)];
    let state = |(step, result)| (vec![step], false, result);
    for (taps, at) in states.into_iter().enumerate() {
        assert_eq!(shown(cx), state(at), "after {taps} taps");
        if taps + 1 < states.len() {
            tap(cx);
        }
    }
    for at in states.into_iter().rev().skip(1) {
        key("left", cx);
        assert_eq!(shown(cx), state(at), "on the way back");
    }
}

#[gpui::test]
async fn test_a_drawing_without_room_beside_the_step_takes_the_stand(cx: &mut TestAppContext) {
    let formulas = (1..=9)
        .map(|index| format!("$$\na_{index} = \\frac{{b}}{{c}}\n$$\n\n"))
        .collect::<String>();
    let note = format!(
        "# Girder\n\n## Question\n\nFind the reaction.\n\n### Step 1\n\n![A girder](girder.svg)\n\n\
         {formulas}and that is all of it.\n"
    );
    let (desk, cx) = Desk::new(cx).await;
    // Pictures are read from the disk, the note from the project.
    let folder = tempfile::tempdir().expect("a folder");
    let folder = std::fs::canonicalize(folder.path()).expect("its own name");
    desk.fs.create_dir(&folder).await.expect("a folder");
    let drawing = r#"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="300"><rect width="400" height="20"/></svg>"#;
    for (name, text) in [("Girder.md", note.as_str()), ("girder.svg", drawing)] {
        std::fs::write(folder.join(name), text).expect("a file");
        desk.fs
            .insert_file(folder.join(name), text.as_bytes().to_vec())
            .await;
    }
    desk.read(folder.join("Girder.md").to_str().expect("a path"), cx)
        .await;
    open_stand(cx);
    tap(cx);
    press(cx);
    cx.executor().advance_clock(HOLD);
    draw(cx);
    let look = cx.debug_bounds("stand-picture").expect("the drawing");
    let window = cx.update(|window, _| window.viewport_size());
    assert!(look.size.height > window.height * 0.6, "{look:?}");
}

#[gpui::test]
async fn test_long_words_are_turned_through_before_the_result(cx: &mut TestAppContext) {
    let paragraphs = (0..30)
        .map(|index| format!("Paragraph {index} says more about the load than anybody asked.\n\n"))
        .collect::<String>();
    let note = format!(
        "# Girder\n\n## Question\n\nFind the reaction.\n\n### Step 1\n\n{paragraphs}\
         $$\nR = q\n$$\n"
    );
    let (_desk, cx) = open_long(&note, cx).await;
    let page = cx.update(|_, cx| Measures::new(cx).text_size());
    open_stand(cx);
    let mut turns = 0;
    while cx.debug_bounds("stand-more").is_some() {
        assert_eq!(shown(cx), (vec![1], false, false), "after {turns} turns");
        let say = cx.debug_bounds("stand-say").expect("what is said");
        let ledge = cx.debug_bounds("stand-ledge").expect("a ledge");
        assert!(say.bottom() < ledge.top(), "{say:?} {ledge:?}");
        assert!(say.size.height >= page * 3., "{say:?}");
        tap(cx);
        turns += 1;
        assert!(turns < 12);
    }
    assert!(turns > 1, "{turns}");
    tap(cx);
    assert!(shown(cx).2);
}

#[gpui::test]
async fn test_a_paragraph_higher_than_the_stand_is_turned_through(cx: &mut TestAppContext) {
    let words = "the load goes down through the girder into the ground, ".repeat(60);
    let note =
        format!("# Girder\n\n## Question\n\nFind the reaction.\n\n### Step 1\n\nAll of {words}\n");
    let (_desk, cx) = open_long(&note, cx).await;
    open_stand(cx);
    // Words alone stay covered until they are asked for.
    tap(cx);
    let mut turns = 0;
    loop {
        let window = cx.debug_bounds("stand-window").expect("a part of it");
        let ledge = cx.debug_bounds("stand-ledge").expect("a ledge");
        assert!(window.bottom() < ledge.top(), "{window:?} {ledge:?}");
        if cx.debug_bounds("stand-more").is_none() {
            break;
        }
        tap(cx);
        turns += 1;
        assert!(turns < 20);
    }
    assert!(turns > 0);
}

#[gpui::test]
async fn test_a_long_step_does_not_make_the_others_small(cx: &mut TestAppContext) {
    let short = "# Girder\n\n## Question\n\nFind the reaction.\n\n### Step 1\n\nThe girder:\n\n\
                 $$\nR = q\n$$\n\n### Step 2\n\nThe rest:\n\n$$\nS = R\n$$\n";
    let paragraphs = (0..30)
        .map(|index| format!("Paragraph {index} says more about the load than anybody asked.\n\n"))
        .collect::<String>();
    let long = format!("{short}\n{paragraphs}");
    let (desk, cx) = open_long(short, cx).await;
    open_stand(cx);
    let title = cx.debug_bounds("stand-say").expect("what is said");
    key("escape", cx);
    desk.write("Long.md", &long, cx).await;
    open_stand(cx);
    let beside_a_long_one = cx.debug_bounds("stand-say").expect("what is said");
    assert_eq!(beside_a_long_one, title);
}

#[gpui::test]
async fn test_a_long_question_is_read_whole(cx: &mut TestAppContext) {
    let ask = "Find how far the end of the rod comes down when the load is put on it slowly, \
               and then once more when the same load is let fall on it from a small height, \
               and say which of the two is larger and by how much.";
    let note = format!(
        "# Rod\n\n## Question\n\n{ask}\n\n### Step 1: End\n\nStretch it:\n\n$$\nu = L\n$$\n"
    );
    let (_desk, cx) = open_long(&note, cx).await;
    let page = cx.update(|_, cx| Measures::new(cx).text_size());
    for (width, height) in [(1252., 614.), (640., 720.)] {
        resize(width, height, cx);
        open_stand(cx);
        let ask = cx.debug_bounds("stand-ask").expect("the question");
        assert!(ask.size.height > page * 2.5, "{ask:?}");
        assert!(ask.right() <= px(width), "{ask:?}");
        let step = cx.debug_bounds("stand-step-1").expect("the step");
        assert!(step.top() >= ask.bottom(), "{ask:?} {step:?}");
        key("escape", cx);
    }
}

#[gpui::test]
async fn test_a_long_question_held_takes_the_stand(cx: &mut TestAppContext) {
    let question = (0..8)
        .map(|index| {
            format!("Part {index} of the question says what is asked of the girder here.\n\n")
        })
        .collect::<String>();
    let note = format!(
        "# Girder\n\n## Question\n\n{question}### Step 1\n\nThe girder:\n\n$$\nR = q\n$$\n"
    );
    let (_desk, cx) = open_long(&note, cx).await;
    open_stand(cx);
    press(cx);
    cx.executor().advance_clock(HOLD);
    draw(cx);
    let look = cx.debug_bounds("stand-look").expect("the question");
    let ledge = cx.debug_bounds("stand-ledge");
    let window = cx.update(|window, _| window.viewport_size());
    assert!(look.bottom() <= window.height, "{look:?}");
    assert!(look.size.width > window.width * 0.5, "{look:?} {ledge:?}");
    release(cx);
    draw(cx);
    assert_eq!(cx.debug_bounds("stand-look"), None);
    assert_eq!(shown(cx), (vec![1], false, false));
}

#[gpui::test]
async fn test_a_formula_too_wide_to_be_read_is_pushed_sideways(cx: &mut TestAppContext) {
    let terms = (1..40)
        .map(|index| format!("a_{{{index}}}"))
        .collect::<Vec<_>>()
        .join(" + ");
    let note =
        format!("# Sum\n\n## Question\n\nAdd them.\n\n### Step 1\n\nAll:\n\n$$\nS = {terms}\n$$\n");
    let (_desk, cx) = open_long(&note, cx).await;
    let page = cx.update(|_, cx| Measures::new(cx).text_size());
    resize(640., 720., cx);
    open_stand(cx);
    tap(cx);
    let room = cx
        .debug_bounds("stand-sideways")
        .expect("a room to push it in");
    assert!(room.right() <= px(640.), "{room:?}");
    let formula = cx.debug_bounds("mdlp-layer-formula").expect("it is drawn");
    assert!(formula.right() > room.right(), "{formula:?} {room:?}");
    let latex = format!("S = {terms}");
    let typeset = cx.update(|_, cx| cached_display_formula(&latex, cx));
    let typeset = typeset.expect("it is typeset");
    let letters = formula.size.height / px(typeset.height_em);
    assert!(letters >= page.as_f32() * 0.8, "{letters} for {page:?}");
}

/// The keys of a cell are those of the cell, so the stand has to be asked for there as well.
#[gpui::test]
async fn test_f9_in_a_cell_of_a_table_opens_the_stand(cx: &mut TestAppContext) {
    let note_text = ROD.replace(
        "Steel stretches in proportion to its stress:\n",
        "Steel stretches in proportion to its stress:\n\n| Steel | Modulus of this |\n| --- | --- |\n| mild | 210 thousand megapascal |\n",
    );
    let (desk, cx) = Desk::new(cx).await;
    desk.write("Table.md", &note_text, cx).await;
    let note = desk.open("Table.md", cx).await;
    put_cursor(&note, 0, cx);
    let start = note_text.find("| Steel |").expect("the table");
    let range = note.read_with(cx, |note, cx| {
        let snapshot = note.buffer().read(cx).snapshot(cx);
        snapshot.anchor_after(MultiBufferOffset(start))
            ..snapshot.anchor_before(MultiBufferOffset(start + 8))
    });
    let table = cx.update(|_, cx| {
        let thing = thing_containing(&note, range, cx).expect("a table");
        bounds_of(&note, &thing, cx).expect("it is drawn")
    });
    // A press on the last row, somewhere along it.
    let is_in_note = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| note.focus_handle(cx).is_focused(window))
    };
    for step in 1..20 {
        let at = gpui::point(
            table.left() + table.size.width * (step as f32 / 20.),
            table.bottom() - px(12.),
        );
        cx.simulate_click(at, gpui::Modifiers::none());
        draw(cx);
        if !is_in_note(cx) {
            break;
        }
    }
    assert!(!is_in_note(cx), "a cell has the keys");

    key("f9", cx);
    assert!(is_open(cx), "the stand");
    assert_eq!(shown(cx), (vec![2], false, false));
    assert!(is_read(&note, cx));
    assert_eq!(note.read_with(cx, |note, cx| note.text(cx)), note_text);
}

#[gpui::test]
async fn test_a_step_that_fits_has_no_mark(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.read("Rod.md", cx).await;
    open_stand(cx);
    for _ in 0..TAPS.len() - 1 {
        tap(cx);
        assert_eq!(cx.debug_bounds("stand-more"), None);
    }
    assert!(cx.debug_bounds("stand-result").is_some(), "the last result");
}

fn choose_text(note: &Entity<Editor>, needle: &str, cx: &mut VisualTestContext) {
    let range = note.read_with(cx, |note, cx| {
        let snapshot = note.buffer().read(cx).snapshot(cx);
        let start = snapshot
            .text()
            .find(needle)
            .expect("the text is in the note");
        let start = snapshot.anchor_after(MultiBufferOffset(start));
        start..start
    });
    let chosen = cx.update(|window, cx| choose_row(note, range, window, cx));
    assert!(chosen, "could not choose {needle}");
    draw(cx);
}

fn chosen_text(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Option<String> {
    note.read_with(cx, |note, cx| {
        let row = chosen_row(note)?;
        let snapshot = note.buffer().read(cx).snapshot(cx);
        Some(snapshot.text_for_range(row.range.clone()).collect())
    })
}

fn has_row_line(note: &Entity<Editor>, needle: &str, cx: &mut VisualTestContext) -> bool {
    let range = note.read_with(cx, |note, cx| {
        let snapshot = note.buffer().read(cx).snapshot(cx);
        let start = snapshot
            .text()
            .find(needle)
            .expect("the text is in the note");
        let start = snapshot.anchor_after(MultiBufferOffset(start));
        start..start
    });
    let row = cx
        .update(|_, cx| {
            let thing = thing_containing(note, range, cx)?;
            bounds_of(note, &thing, cx)
        })
        .expect("the row is drawn");
    cx.update(|window, cx| {
        let accent = theme::ActiveTheme::theme(cx).colors().text_accent;
        let scale = window.scale_factor();
        window
            .painted_quads()
            .iter()
            .filter(|quad| quad.background == accent.into())
            .any(|quad| {
                let left = px(quad.bounds.origin.x.0 / scale);
                let top = px(quad.bounds.origin.y.0 / scale);
                let width = px(quad.bounds.size.width.0 / scale);
                let height = px(quad.bounds.size.height.0 / scale);
                width <= px(3.)
                    && left <= row.left()
                    && row.left() - left <= px(20.)
                    && (top - row.top()).abs() <= px(4.)
                    && (height - row.size.height).abs() <= px(4.)
            })
    })
}

#[gpui::test]
async fn test_f9_opens_at_the_step_with_the_chosen_row(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let note = desk.read("Rod.md", cx).await;

    // Step 1 is in the upper half, but a chosen row in step 3 decides.
    choose_text(&note, r"u = \varepsilon L", cx);
    open_stand(cx);
    assert_eq!(shown(cx), (vec![3], false, false));
    key("escape", cx);

    // Lay a sheet after step 1 (covering steps 2 and 3).
    let after_step_1 = ROD.find("is a megapascal.").expect("end of step 1");
    note.update_in(cx, |note, window, cx| {
        let snapshot = note.buffer().read(cx).snapshot(cx);
        let below = snapshot.anchor_after(MultiBufferOffset(after_step_1));
        lay_sheet(note, below, window, cx);
    });
    draw(cx);
    assert!(covered(&note, cx).is_some());

    // Choosing a row in step 1 beats the sheet lying further down.
    choose_text(&note, r"\sigma = \frac{F}{S}", cx);
    open_stand(cx);
    assert_eq!(shown(cx), (vec![1], false, false));
    key("escape", cx);

    // Without a chosen row the sheet still decides.
    note.update(cx, markdown_live_preview::let_go_of_row);
    draw(cx);
    assert_eq!(chosen_text(&note, cx), None);
    assert!(covered(&note, cx).is_some());
    open_stand(cx);
    assert_eq!(shown(cx), (vec![2], false, false));
    key("escape", cx);

    // A pointer on step 1 does not beat the sheet.
    let step_1_formula = cx.update(|_, cx| {
        let snapshot = note.read(cx).buffer().read(cx).snapshot(cx);
        let start = snapshot
            .text()
            .find(r"\sigma = \frac{F}{S}")
            .expect("step 1 formula");
        let start = snapshot.anchor_after(MultiBufferOffset(start));
        let thing = thing_containing(&note, start..start, cx).expect("a formula");
        bounds_of(&note, &thing, cx).expect("drawn")
    });
    cx.simulate_mouse_move(step_1_formula.center(), None, gpui::Modifiers::none());
    draw(cx);
    open_stand(cx);
    assert_eq!(shown(cx), (vec![2], false, false));
    key("escape", cx);

    // Without a sheet or choice, the row under the pointer beats the upper half.
    cx.dispatch_action(ToggleSheet);
    draw(cx);
    assert_eq!(covered(&note, cx), None);
    open_stand(cx);
    assert_eq!(shown(cx), (vec![1], false, false), "upper half is step 1");
    key("escape", cx);
    let step_2_formula = cx.update(|_, cx| {
        let snapshot = note.read(cx).buffer().read(cx).snapshot(cx);
        let start = snapshot
            .text()
            .find(r"\varepsilon = \frac{\sigma}{E}")
            .expect("step 2 formula");
        let start = snapshot.anchor_after(MultiBufferOffset(start));
        let thing = thing_containing(&note, start..start, cx).expect("a formula");
        bounds_of(&note, &thing, cx).expect("drawn")
    });
    cx.simulate_mouse_move(step_2_formula.center(), None, gpui::Modifiers::none());
    draw(cx);
    open_stand(cx);
    assert_eq!(shown(cx), (vec![2], false, false));
    key("escape", cx);
}

#[gpui::test]
async fn test_the_choice_is_there_after_the_stand(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let note = desk.read("Rod.md", cx).await;

    let step_2 = r"\varepsilon = \frac{\sigma}{E}";
    choose_text(&note, step_2, cx);
    assert!(chosen_text(&note, cx).is_some_and(|text| text.contains(step_2)));
    assert!(has_row_line(&note, step_2, cx), "the line shows before F9");

    // While the stand is open the line is hidden.
    open_stand(cx);
    assert_eq!(shown(cx), (vec![2], false, false));
    assert!(
        !has_row_line(&note, step_2, cx),
        "the line is hidden on the stand"
    );

    // Closing without laying a sheet leaves the choice and brings the line back.
    key("escape", cx);
    assert!(!is_open(cx));
    assert_eq!(covered(&note, cx), None);
    assert!(chosen_text(&note, cx).is_some_and(|text| text.contains(step_2)));
    assert!(
        has_row_line(&note, step_2, cx),
        "the line is back after Esc"
    );

    // So does closing after something was uncovered.
    open_stand(cx);
    tap(cx);
    key("escape", cx);
    assert!(!is_open(cx));
    assert_eq!(covered(&note, cx), None);
    assert!(chosen_text(&note, cx).is_some_and(|text| text.contains(step_2)));
    assert!(has_row_line(&note, step_2, cx));
}

fn click_words(name: &'static str, cx: &mut VisualTestContext) {
    let at = cx
        .debug_bounds(name)
        .unwrap_or_else(|| panic!("missing {name}"))
        .center();
    cx.simulate_click(at, gpui::Modifiers::none());
    draw(cx);
}

fn right_click(at: gpui::Point<gpui::Pixels>, cx: &mut VisualTestContext) {
    cx.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    cx.simulate_mouse_up(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    draw(cx);
}

#[gpui::test]
async fn the_mouse_takes_one_step_at_a_time_on_the_stand(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let note = desk.read("Rod.md", cx).await;
    open_stand(cx);
    click_words("stand-step-1", cx);
    assert_eq!(shown(cx), (vec![1], true, false));
    click_words("stand-on", cx);
    assert_eq!(shown(cx), (vec![1], true, true));
    click_words("stand-close", cx);
    assert!(!is_open(cx));
    assert_eq!(note.read_with(cx, |note, cx| note.text(cx)), ROD);
}

/// The words that say what Space shows while it is held do the same for the mouse.
#[gpui::test]
async fn the_mouse_held_on_the_words_shows_what_space_does(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.read("Rod.md", cx).await;
    open_stand(cx);
    tap(cx);
    let before = shown(cx);
    let words = cx.debug_bounds("stand-held").expect("the words").center();
    let none = gpui::Modifiers::none();
    for (up_at, taps_space) in [
        (words, false),
        (point(px(300.), px(200.)), false),
        (words, true),
    ] {
        cx.simulate_mouse_down(words, gpui::MouseButton::Left, none);
        draw(cx);
        assert!(cx.debug_bounds("stand-look").is_some(), "at once");
        assert_eq!(shown(cx), before);
        if taps_space {
            tap(cx);
            assert!(cx.debug_bounds("stand-look").is_some(), "still held");
        }
        cx.simulate_mouse_up(up_at, gpui::MouseButton::Left, none);
        draw(cx);
        assert_eq!(cx.debug_bounds("stand-look"), None);
        assert_eq!(shown(cx), before, "it does not go on");
    }
    tap(cx);
    assert_ne!(shown(cx), before, "the key is free again");
}

/// The question of the next step does not stand over the heading that is still going.
#[gpui::test]
async fn a_new_question_waits_for_the_old_step_to_go(cx: &mut TestAppContext) {
    let long =
        "Find the force in the rod for every one of the loads in the table above. ".repeat(3);
    let note = format!(
        "# Rod\n\n## Question 1\n\nFind it.\n\n### Step 1\n\nAdd:\n\n$$\nN = F\n$$\n\n\
         ## Question 2\n\n{long}\n\n### Step 1: Divide\n\nSpread it:\n\n$$\ns = N / S\n$$\n"
    );
    let two = note.replace("## Question 1\n\nFind it.", "## Question\n\n1. Find it.");
    let two = two.replace("### Step 1\n", "## 1. Force\n\n### Step 1\n");
    let two = two.replace(&format!("## Question 2\n\n{long}"), "## 2. Stress");
    let two = two.replace("1. Find it.", &format!("1. Find it.\n2. {long}"));
    let (_desk, cx) = open_long(&two, cx).await;
    open_stand(cx);
    let height = |cx: &mut VisualTestContext| {
        let ask = cx.debug_bounds("stand-ask").expect("the question");
        ask.size.height
    };
    let short = height(cx);
    tap(cx);
    cx.update(|_, cx| cx.set_reduce_motion(false));
    press(cx);
    release(cx);
    for _ in 0..60 {
        frame(cx);
        let ask = cx.debug_bounds("stand-ask").expect("the question");
        for step in ["stand-step-1", "stand-step-2"] {
            let step = cx.debug_bounds(step);
            assert!(
                step.is_none_or(|step| !step.intersects(&ask)),
                "{step:?} {ask:?}"
            );
        }
    }
    assert!(height(cx) > short * 1.5, "it is another question");
}

/// The stand shows the whole note, so it goes when another window covers any of it, or when the
/// text is another one. The reader is then where they were before it, wherever the keys that are
/// not the stand's own have taken the page meanwhile.
#[gpui::test]
async fn the_stand_goes_with_the_reader_where_they_were(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let note = desk.read("Rod.md", cx).await;
    let project = Project::test(desk.fs.clone(), [path!("/notes").as_ref()], cx).await;
    project.read_with(cx, |project, _| {
        project.languages().add(language::markdown_lang())
    });
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let mut there = VisualTestContext::from_window(window.into(), &cx.cx);
    let workspace = window
        .read_with(&there, |root, _| root.workspace().clone())
        .expect("the window is there");
    let opened = workspace.update_in(&mut there, |workspace, window, cx| {
        let path = Path::new(path!("/notes/Rod.md")).to_path_buf();
        workspace.open_abs_path(path, workspace::OpenOptions::default(), window, cx)
    });
    let other = opened.await.expect("it opens").downcast::<Editor>();
    let other = other.expect("in an editor");
    draw(&mut there);
    let cover = |is_on: bool, is_night: bool, there: &mut VisualTestContext| {
        other.update_in(there, |editor, window, cx| {
            if is_night {
                let night = is_on.then_some(Cover::All);
                return lay_cover(editor, CoverOf::GoodNight, night, window, cx);
            }
            let text = editor.buffer().read(cx).snapshot(cx);
            let from = text.text().find("$$").expect("a result");
            let covered = text.anchor_after(MultiBufferOffset(from))
                ..text.anchor_before(MultiBufferOffset(text.len().0));
            let covered = Vec::from_iter(is_on.then_some(covered));
            lay_cover(
                editor,
                CoverOf::Exam,
                Cover::parts(covered, vec![]),
                window,
                cx,
            );
        });
        draw(there);
    };

    put_cursor(&note, 30, cx);
    note.update_in(cx, |note, window, cx| {
        note.set_scroll_position(point(0., 1.5), window, cx);
    });
    draw(cx);
    let place = |cx: &mut VisualTestContext| {
        let lines = page(&note, cx).0;
        let last = lines.last().copied().flatten().map(|line| line.y);
        (last.expect("the end is laid out"), cursor(&note, cx))
    };
    let before = place(cx);
    for goes_to_end in [false, true] {
        for is_night in [false, true] {
            let row = format!("goes to the end: {goes_to_end}, Good Night: {is_night}");
            open_stand(cx);
            if goes_to_end {
                key("ctrl-end", cx);
            }
            assert!(is_open(cx), "{row}");
            cover(true, is_night, &mut there);
            draw(cx);
            assert!(!is_open(cx), "{row}");
            assert!(cx.update(|window, cx| note.focus_handle(cx).is_focused(window)));
            open_stand(cx);
            assert!(!is_open(cx), "it does not open on a note that is covered");
            cover(false, is_night, &mut there);
            draw(cx);
            assert_eq!(place(cx), before, "{row}");
        }
    }

    // A sheet lies on its own view only, also when that has other words.
    open_stand(cx);
    other.update_in(&mut there, |editor, window, cx| {
        editor.insert("Mine. ", window, cx);
    });
    draw(&mut there);
    other.update_in(&mut there, |editor, window, cx| {
        let text = editor.buffer().read(cx).snapshot(cx);
        let from = text.text().find("### Step 2").expect("a step");
        lay_sheet(
            editor,
            text.anchor_before(MultiBufferOffset(from)),
            window,
            cx,
        );
    });
    draw(&mut there);
    draw(cx);
    assert!(covered(&other, &mut there).is_some());
    assert!(is_open(cx), "a sheet in another window");
    key("escape", cx);

    open_stand(cx);
    key("ctrl-end", cx);
    let new = "It is new.\n\n";
    note.update(cx, |note, cx| {
        note.buffer().update(cx, |text, cx| {
            let start = MultiBufferOffset(0)..MultiBufferOffset(0);
            text.edit([(start, new)], None, cx)
        });
    });
    draw(cx);
    assert!(!is_open(cx));
    assert_eq!(place(cx), (before.0, before.1 + new.len()));
}

#[gpui::test]
async fn the_mouse_menu_on_the_stand(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let note = desk.read("Rod.md", cx).await;
    open_stand(cx);
    let at = cx.debug_bounds("stand").expect("page").center();
    for (name, expected) in [
        ("MENU_ITEM-Clue", 1),
        ("MENU_ITEM-Next", 2),
        ("MENU_ITEM-Back", 1),
    ] {
        right_click(at, cx);
        click_words(name, cx);
        let (step, clue, result) = TAPS[expected];
        assert_eq!(shown(cx), (vec![step], clue, result));
    }
    right_click(at, cx);
    click_words("MENU_ITEM-Close", cx);
    assert!(!is_open(cx));
    assert!(cx.update(|window, cx| note.focus_handle(cx).is_focused(window)));
}

#[gpui::test]
async fn closing_the_menu_does_not_go_on(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.read("Rod.md", cx).await;
    open_stand(cx);
    let at = cx.debug_bounds("stand").expect("page").center();
    right_click(at, cx);
    assert!(cx.debug_bounds("MENU_ITEM-Next").is_some());
    cx.simulate_click(
        at - gpui::point(px(100.), px(100.)),
        gpui::Modifiers::none(),
    );
    draw(cx);
    assert!(cx.debug_bounds("MENU_ITEM-Next").is_none());
    assert_eq!(shown(cx), (vec![1], false, false));
    right_click(at, cx);
    click_words("stand-on", cx);
    assert!(cx.debug_bounds("MENU_ITEM-Next").is_none());
    assert_eq!(shown(cx), (vec![1], false, false));
    click_words("stand-on", cx);
    assert_eq!(shown(cx), (vec![1], true, false));
}

#[gpui::test]
async fn opening_the_stand_closes_the_question_at_the_foot(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    cx.update(|_, cx| {
        command_palette_hooks::init(cx);
        suzuri_asked::init(cx);
    });
    resize(700., 900., cx);
    let note = desk.read("Rod.md", cx).await;
    choose_text(&note, r"\sigma = \frac{F}{S}", cx);
    cx.dispatch_action(suzuri_asked::AskHere);
    draw(cx);
    key("enter", cx);
    assert!(cx.debug_bounds("asked-question").is_some());
    cx.deactivate_window();
    open_stand(cx);
    assert!(is_open(cx));
    cx.update(|window, _| window.activate_window());
    draw(cx);
    assert!(cx.debug_bounds("asked-question").is_none());
    click_words("stand-close", cx);
    assert!(cx.debug_bounds("asked-question").is_none());
}

#[gpui::test]
async fn the_stand_says_when_the_next_click_will_close_it(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.read("Rod.md", cx).await;
    open_stand(cx);
    for _ in 1..TAPS.len() {
        click_words("stand-on", cx);
    }
    assert_eq!(shown(cx), (vec![3], false, true));
    let at = cx.debug_bounds("stand").expect("page").center();
    right_click(at, cx);
    assert!(cx.debug_bounds("MENU_ITEM-Next").is_none());
    click_words("MENU_ITEM-Back", cx);
    click_words("stand-on", cx);
    click_words("stand-finish", cx);
    assert!(!is_open(cx));
}

#[gpui::test]
async fn the_sheet_still_says_how_to_lift_it_after_the_stand(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    resize(1280., 900., cx);
    let note = desk.read("Rod.md", cx).await;
    choose_text(&note, r"\sigma = \frac{F}{S}", cx);
    key("f7 down", cx);
    let edge = covered(&note, cx);
    assert!(edge.is_some() && cx.debug_bounds("sheet-lift").is_some());
    open_stand(cx);
    assert!(is_open(cx));
    click_words("stand-close", cx);
    assert_eq!(covered(&note, cx), edge);
    let lift = cx
        .debug_bounds("sheet-lift")
        .expect("the sheet still lies here");
    assert!(
        lift.bottom() <= px(900.) && lift.top() >= px(0.),
        "{lift:?}"
    );
    click_words("sheet-lift", cx);
    assert!(covered(&note, cx).is_none());
}

#[gpui::test]
async fn holding_space_does_not_show_a_linked_drawing_under_the_sheet(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let folder = tempfile::tempdir().expect("a folder");
    let folder = std::fs::canonicalize(folder.path()).expect("its own name");
    desk.fs.create_dir(&folder).await.expect("a folder");
    let drawing = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"/>"##;
    let text = "## Question\n\nFind the load.\n\n### Step 1: Cut\n\nNow draw:\n\n![](cut.svg)\n\n$$\nF=1\n$$";
    for (name, data) in [("Cut.md", text), ("cut.svg", drawing)] {
        std::fs::write(folder.join(name), data).expect("a file");
        desk.fs
            .insert_file(folder.join(name), data.as_bytes().to_vec())
            .await;
    }
    let note = desk
        .read(folder.join("Cut.md").to_str().expect("a path"), cx)
        .await;
    note.update_in(cx, |editor, window, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let below = snapshot.anchor_after(MultiBufferOffset(
            text.find("Now draw").expect("the paragraph above"),
        ));
        lay_sheet(editor, below, window, cx);
    });
    draw(cx);
    let sheet = covered(&note, cx);
    assert!(
        sheet.as_deref().is_some_and(|text| text.starts_with("![]")),
        "{sheet:?}"
    );
    open_stand(cx);
    assert!(is_open(cx));
    press(cx);
    cx.executor().advance_clock(HOLD);
    draw(cx);
    assert!(
        cx.debug_bounds("stand-look-at-cut.svg").is_none(),
        "covered picture"
    );
    assert!(
        cx.debug_bounds("stand-look").is_some(),
        "the question remains available"
    );
    release(cx);
    key("escape", cx);
    assert_eq!(covered(&note, cx), sheet);
    note.update(cx, |editor, cx| {
        assert_eq!(editor.buffer().read(cx).snapshot(cx).text(), text)
    });
}

pub(crate) const TWO_PARTS: &str = indoc! {r"
    ## Question

    | Sign | Value |
    | --- | --- |
    | $L$ | 13 mm |
    | $B$ | 7 mm |

    a) Find the perimeter.

    b) Find twice the perimeter.

    ## a) Perimeter

    ### Step 1: Add

    $$
    P = 2(L+B) = 40
    $$

    ## b) Double

    ### Step 1: Multiply

    $$
    T = 2P = 80
    $$
"};

#[gpui::test]
async fn both_parts_open_with_what_they_need(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let text = format!(
        "{TWO_PARTS}\n## Question 2\n\nFind the area.\n\n### Step 1: Area\n\n$$\nA = L B = 91\n$$"
    );
    desk.write("Sheet.md", &text, cx).await;
    let note = desk.read("Sheet.md", cx).await;
    resize(700., 900., cx);
    choose_text(&note, "P = 2(L+B)", cx);
    open_stand(cx);
    for step in [1, 2] {
        assert_eq!(shown(cx), (vec![step], false, false));
        let need = cx.debug_bounds("stand-need-1").expect("what the part uses");
        assert!(
            need.left() >= px(0.) && need.right() <= px(700.) && need.bottom() <= px(900.),
            "{need:?}"
        );
        tap(cx);
        tap(cx);
    }
    assert!(!is_open(cx));
    choose_text(&note, "T = 2P", cx);
    open_stand(cx);
    assert_eq!(shown(cx).0, [2]);
    assert!(cx.debug_bounds("stand-need-1").is_some());
    key("left", cx);
    assert_eq!(shown(cx).0, [1]);
    key("escape", cx);
    assert_eq!(note.read_with(cx, |note, cx| note.text(cx)), text);
}

#[gpui::test]
async fn escape_in_the_stand_closes_the_tool_above_it_first(cx: &mut TestAppContext) {
    use markdown_live_preview::{LayerElements, LayerOwner, PageLayer, set_page_layer};

    struct Offer(gpui::WeakEntity<Editor>);
    impl PageLayer for Offer {
        fn draw(
            &self,
            _: &editor::TextOverlayContext,
            _: &Entity<Editor>,
            _: &mut Window,
            _: &mut App,
        ) -> LayerElements {
            LayerElements {
                foot: Some(
                    div()
                        .w_full()
                        .h(px(60.))
                        .debug_selector(|| "offer".into())
                        .into_any_element(),
                ),
                over_page: None,
            }
        }

        fn dismiss(&self, _: &mut Window, cx: &mut App) -> bool {
            self.0
                .update(cx, |editor, cx| {
                    set_page_layer(editor, LayerOwner::Voice, None, cx)
                })
                .is_ok()
        }
    }

    let (desk, cx) = Desk::new(cx).await;
    let note = desk.read("Rod.md", cx).await;
    open_stand(cx);
    note.update(cx, |editor, cx| {
        set_page_layer(
            editor,
            LayerOwner::Voice,
            Some(Rc::new(Offer(note.downgrade()))),
            cx,
        );
    });
    draw(cx);
    assert!(cx.debug_bounds("offer").is_some());
    key("escape", cx);
    assert!(cx.debug_bounds("offer").is_none());
    assert!(is_open(cx));
    key("escape", cx);
    assert!(!is_open(cx));
}
