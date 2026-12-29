//! Questions on real notes in a window. The motions are switched off.

use std::{path::Path, sync::Arc, time::Duration};

use editor::{Editor, actions::Undo};
use fs::{FakeFs, Fs as _};
use gpui::{
    Bounds, Entity, Focusable as _, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton,
    MouseDownEvent, MouseUpEvent, Pixels, PlatformInput, Point, TestAppContext, VisualTestContext,
    point, px, size,
};
use indoc::indoc;
use language::{Capability, Language, LanguageConfig};
use markdown_live_preview::{
    chosen_row, covered_from, formulas_on_page, reading::ToggleReadingMode,
};
use multi_buffer::ToOffset as _;
use pretty_assertions::assert_eq;
use project::Project;
use serde_json::json;
use settings::SettingsStore;
use suzuri_study::BEFORE_YES;
use util::path;
use workspace::{MultiWorkspace, OpenOptions};

use crate::{
    asked::{AskedAddon, HOLD, NoteAsked, Stage, place_of_cut},
    read::Answer,
};

mod agent;
mod chat;
mod enter;
mod guard;
mod keep;
mod later;
mod margin;
mod privacy;
mod row;
mod strip;

const NOTE: &str = indoc! {r"
    # Swing

    ## Question

    A gate swings on its hinge, where $J$ is the inertia of the gate and $c$ is the drag of the hinge.

    ## Step 1

    Balance the moments about the hinge:

    $$
    J \ddot{\theta} + c \dot{\theta} = P b
    $$

    Now $b$ and $P$ stay.  
"};

const NAMES: &str = r#"{ "study": 1, "list": ["b  arm of the push", "P  push of the hand"] }"#;

struct Desk<'a> {
    note: Entity<Editor>,
    fs: Arc<FakeFs>,
    cx: &'a mut VisualTestContext,
}

impl<'a> Desk<'a> {
    async fn open(cx: &'a mut TestAppContext, note: &str) -> Self {
        Self::open_with(cx, note, NAMES).await
    }

    async fn open_with(cx: &'a mut TestAppContext, note: &str, study: &str) -> Self {
        Self::open_named(cx, "Swing.md", note, study).await
    }

    async fn open_named(cx: &'a mut TestAppContext, name: &str, note: &str, study: &str) -> Self {
        cx.update(|cx| {
            zlog::init_test();
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
            markdown_live_preview::init(cx);
            cx.set_global(db::AppDatabase::test_new());
            command_palette_hooks::init(cx);
            command_palette::init(cx);
            suzuri_study::init(cx);
            suzuri_stand::init(cx);
            suzuri_clock::init(cx);
            suzuri_evening::init(cx);
            suzuri_paper::init(cx);
            crate::init(cx);
            let keymap = settings::DEFAULT_KEYMAP_PATH;
            let keys = settings::KeymapFile::load_asset_allow_partial_failure(keymap, cx);
            cx.bind_keys(keys.expect("the default keymap"));
            cx.set_reduce_motion(true);
        });
        let fs = FakeFs::new(cx.executor());
        let files = json!({ name: note, "Swing.study": study });
        fs.insert_tree(path!("/notes"), files).await;
        Self::window(cx, fs, name).await
    }

    async fn window(cx: &'a mut TestAppContext, fs: Arc<FakeFs>, name: &str) -> Self {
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
        cx.simulate_resize(size(px(1252.), px(700.)));
        let workspace = root.read_with(cx, |root, _| root.workspace().clone());
        let item = workspace
            .update_in(cx, |workspace, window, cx| {
                let path = Path::new(path!("/notes")).join(name);
                workspace.open_abs_path(path, OpenOptions::default(), window, cx)
            })
            .await
            .expect("the note opens");
        let note = item.downcast::<Editor>().expect("an editor");
        let mut desk = Self { note, fs, cx };
        desk.draw();
        if !desk.is_read() {
            desk.cx.dispatch_action(ToggleReadingMode);
            desk.draw();
        }
        desk
    }

    fn draw(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        self.cx.run_until_parked();
    }

    fn wait(&mut self, time: Duration) {
        self.cx.executor().advance_clock(time);
        self.draw();
    }

    /// Enter is let go of before the next one. Of the others it does not matter.
    fn keys(&mut self, keys: &str) {
        for key in keys.split(' ') {
            self.cx.simulate_keystrokes(key);
            if key == "enter" {
                let keystroke = Keystroke::parse("enter").expect("a key");
                self.cx.simulate_event(KeyUpEvent { keystroke });
            }
        }
        self.draw();
    }

    fn write(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.draw();
    }

    fn space(&mut self, is_down: bool) {
        let keystroke = Keystroke::parse("space").expect("a key");
        self.cx.update(|window, cx| {
            let event = if is_down {
                PlatformInput::KeyDown(KeyDownEvent {
                    keystroke,
                    is_held: false,
                    prefer_character_input: false,
                })
            } else {
                PlatformInput::KeyUp(KeyUpEvent { keystroke })
            };
            window.dispatch_event(event, cx);
        });
        self.draw();
    }

    fn point_at(&mut self, at: Point<Pixels>) {
        self.cx.simulate_mouse_move(at, None, Modifiers::none());
        self.draw();
    }

    fn click(&mut self, at: Point<Pixels>) {
        self.point_at(at);
        self.cx
            .simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        self.cx
            .simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        self.draw();
    }

    /// Moves 3 by 3 pixels with the button down, which is not a click.
    fn drag(&mut self, at: Point<Pixels>) {
        self.point_at(at);
        self.cx
            .simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        let to = at + point(px(3.), px(3.));
        self.cx
            .simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        self.draw();
    }

    /// Both within the time of a double click, which the system counts.
    fn double_click(&mut self, at: Point<Pixels>) {
        self.click(at);
        self.cx.simulate_event(MouseDownEvent {
            position: at,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count: 2,
            first_mouse: false,
        });
        self.cx.simulate_event(MouseUpEvent {
            position: at,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count: 2,
        });
        self.draw();
    }

    /// The first click chooses the row, and the second asks about the sign.
    fn click_sign(&mut self, at: Point<Pixels>) {
        self.click(at);
        self.click(at);
    }

    /// Where a sign of the first formula is on the page.
    fn sign(&mut self, text: &str) -> Bounds<Pixels> {
        let note = self.note.clone();
        let drawn = self.cx.read(|cx| formulas_on_page(&note, cx).remove(0));
        let start = drawn.source.find(text).expect("a sign of the formula");
        let signs = math_render::sign_places(&drawn.source, math_render::MathStyle::Display);
        let mut signs = signs.into_iter().flatten();
        let sign = signs.find(|sign| sign.source.start == start);
        let sign = sign.expect("it is drawn");
        let em = drawn.picture.size.width / drawn.width_em;
        let at = |x: f32, y: f32| drawn.picture.origin + point(em * x, em * y);
        Bounds::from_corners(
            at(sign.left_em, sign.top_em),
            at(sign.right_em, sign.bottom_em),
        )
    }

    /// What the chosen row says.
    fn chosen(&mut self) -> Option<String> {
        self.note.read_with(self.cx, |note, cx| {
            let row = chosen_row(note)?.range.clone();
            let snapshot = note.buffer().read(cx).snapshot(cx);
            let text = snapshot.text_for_range(row).collect::<String>();
            Some(text.trim_matches(['\n', '$']).to_string())
        })
    }

    fn is_asking(&mut self) -> bool {
        let asked = self.asked();
        self.cx.read(|cx| asked.read(cx).question.is_some())
    }

    fn asked(&mut self) -> Entity<NoteAsked> {
        self.cx.read(|cx| {
            let addon = self.note.read(cx).addon::<AskedAddon>();
            addon.expect("the note is read").note.clone()
        })
    }

    /// The sign that was asked and what was answered.
    fn answer(&mut self) -> Option<(String, String)> {
        let asked = self.asked();
        self.cx
            .read(|cx| match &asked.read(cx).question.as_ref()?.stage {
                Stage::Answered(Answer { tex, words, .. }) => Some((tex.clone(), words.clone())),
                _ => None,
            })
    }

    fn is_shown(&mut self, what: &'static str) -> bool {
        self.cx.debug_bounds(what).is_some()
    }

    fn formula(&mut self) -> Bounds<Pixels> {
        let note = self.note.clone();
        self.cx
            .update(|_, cx| formulas_on_page(&note, cx).remove(0).picture)
    }

    fn text(&mut self) -> String {
        self.note.read_with(self.cx, |note, cx| note.text(cx))
    }

    async fn file(&self) -> String {
        let path = Path::new(path!("/notes/Swing.md"));
        self.fs.load(path).await.expect("the note")
    }

    fn scrolled(&mut self) -> f64 {
        self.note
            .update(self.cx, |note, cx| note.scroll_position(cx).y)
    }

    /// Where a piece of the text stands on the page.
    fn words(&mut self, words: &str) -> Bounds<Pixels> {
        let at = self.text().find(words).expect("in the note");
        let note = self.note.clone();
        self.cx.update(|_, cx| {
            let snapshot = note.read(cx).buffer().read(cx).snapshot(cx);
            let at = snapshot.anchor_before(multi_buffer::MultiBufferOffset(at));
            let thing = markdown_live_preview::thing_containing(&note, at..at, cx);
            let thing = thing.expect("something on the page");
            markdown_live_preview::bounds_of(&note, &thing, cx).expect("in sight")
        })
    }

    fn is_read(&mut self) -> bool {
        self.note.read_with(self.cx, |note, _| {
            markdown_live_preview::reading::is_reading(note)
        })
    }

    /// The note in the column that has the keys.
    fn focused_note(&mut self) -> Entity<Editor> {
        self.cx.update(|window, cx| {
            let root = window.root::<MultiWorkspace>().flatten().expect("a window");
            let workspace = root.read(cx).workspace().clone();
            let item = workspace.read(cx).active_item(cx).expect("a note");
            item.downcast::<Editor>().expect("an editor")
        })
    }

    fn has_keys(&mut self) -> bool {
        let note = self.note.clone();
        self.cx
            .update(|window, cx| note.focus_handle(cx).is_focused(window))
    }
}

fn answered(sign: &str, words: &str) -> Option<(String, String)> {
    Some((sign.into(), words.into()))
}

#[gpui::test]
async fn a_sign_is_typed_or_tabbed_to_and_answered(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let formula = desk.formula();
    desk.point_at(formula.center());
    desk.keys("?");
    assert!(desk.is_shown("asked-question"));
    assert_eq!(desk.answer(), None);
    // The first sign of the line is offered, and Tab goes on.
    desk.keys("enter");
    assert_eq!(desk.answer(), answered("J", "is the inertia of the gate"));
    assert!(desk.is_shown("asked-answer") && desk.is_shown("asked-from"));
    desk.keys("tab tab enter");
    assert_eq!(desk.answer(), answered("c", "is the drag of the hinge"));
    // Typing asks anew.
    desk.write("P");
    assert_eq!(desk.answer(), None);
    desk.keys("enter");
    assert_eq!(desk.answer(), answered("P", "push of the hand"));
    desk.keys("shift-tab enter");
    assert_eq!(desk.answer(), None, "nothing says what the rate is");
    assert!(desk.is_shown("asked-silent"));
    desk.keys("enter");
    desk.write("Q");
    desk.keys("backspace");
    desk.write("b");
    desk.keys("enter");
    assert_eq!(desk.answer(), answered("b", "arm of the push"));
    assert_eq!(desk.text(), NOTE);
    desk.keys("escape");
    assert!(!desk.is_shown("asked-question") && desk.has_keys());
    assert_eq!(desk.text(), NOTE);
}

#[gpui::test]
async fn a_click_on_a_sign_asks_and_one_beside_does_not(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let formula = desk.formula();
    desk.click_sign(point(formula.left() + px(4.), formula.center().y));
    assert_eq!(desk.answer(), answered("J", "is the inertia of the gate"));
    desk.click(point(formula.left() - px(60.), formula.center().y));
    assert!(!desk.is_shown("asked-question"));
    // The row is still the chosen one.
    desk.click(point(formula.right() - px(4.), formula.center().y));
    assert_eq!(desk.answer(), answered("b", "arm of the push"));
    desk.keys("escape");
    assert!(desk.has_keys());
}

#[gpui::test]
async fn a_drag_asks_nothing_and_closes_nothing(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let formula = desk.formula();
    let sign = point(formula.left() + px(4.), formula.center().y);
    desk.click(sign);
    desk.drag(sign);
    assert!(!desk.is_shown("asked-question"), "a drag asks nothing");
    desk.click_sign(sign);
    assert_eq!(desk.answer(), answered("J", "is the inertia of the gate"));
    desk.drag(point(formula.left() - px(60.), formula.center().y));
    assert!(desk.is_shown("asked-question"), "nor closes from beside");
    let answer = desk.cx.debug_bounds("asked").expect("the answer").center();
    desk.drag(answer);
    assert!(desk.is_shown("asked-question"), "nor from on it");
}

/// A small letter is hard to hit, so a click a little off asks about it too, but not between two
/// signs, on a sign that nothing is asked about, or in the empty space beside the row.
#[gpui::test]
async fn a_click_a_little_off_takes_the_nearest_sign(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let formula = desk.formula();
    let [inertia, drag, equals, arm] = ["J", "c ", "=", "b"].map(|sign| desk.sign(sign));
    // The first click only chooses the row, which stays chosen then.
    desk.click(formula.center());
    for (at, answer) in [
        (
            point(drag.left() - px(4.), drag.center().y),
            answered("c", "is the drag of the hinge"),
        ),
        (
            point(inertia.left() - px(5.), inertia.center().y),
            answered("J", "is the inertia of the gate"),
        ),
        (
            point(arm.center().x, arm.top() - px(4.)),
            answered("b", "arm of the push"),
        ),
        (
            point(arm.right() + px(5.), arm.center().y),
            answered("b", "arm of the push"),
        ),
    ] {
        desk.click(at);
        assert_eq!(desk.answer(), answer, "{at:?}");
        desk.keys("escape");
        assert!(!desk.is_shown("asked-question"));
    }
    for at in [
        point(inertia.left() - px(9.), inertia.center().y),
        point(arm.right() + px(9.), arm.center().y),
        equals.center(),
        // Here the dot of the rate is about as near.
        point(drag.center().x, drag.top() - px(5.)),
    ] {
        desk.click(at);
        assert!(!desk.is_shown("asked-question"), "{at:?}");
        assert!(desk.chosen().is_some(), "{at:?}");
    }
}

/// A bracket is as near to a letter as a click that is a little off.
#[gpui::test]
async fn a_click_on_a_bracket_does_not_take_the_letter_beside_it(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &NOTE.replace("= P b", "= (P) b")).await;
    let bracket = desk.sign(")").center();
    desk.click_sign(bracket);
    assert!(!desk.is_shown("asked-question") && desk.chosen().is_some());
    let push = desk.sign("P").center();
    desk.click(push);
    assert_eq!(desk.answer(), answered("P", "push of the hand"));
}

#[gpui::test]
async fn an_answer_is_kept_and_taken_back_byte_for_byte(cx: &mut TestAppContext) {
    let note = NOTE.replace('\n', "\r\n");
    let mut desk = Desk::open(cx, &note).await;
    let formula = desk.formula();
    desk.point_at(formula.center());
    desk.keys("? enter enter");
    assert!(!desk.is_shown("asked-question") && desk.has_keys());
    assert!(desk.is_shown("asked-kept"));
    let one = note.replace("hinge:", "hinge:[^sz-ask-1]");
    let (one, blanks) = one.split_at(one.trim_end().len());
    let one = format!("{one}\r\n\r\n[^sz-ask-1]: $J$ is the inertia of the gate{blanks}");
    assert_eq!(desk.file().await, one);

    // A second one on the same line.
    desk.keys("?");
    desk.write("b");
    desk.keys("enter enter");
    let two = one.replace("hinge:[^sz-ask-1]", "hinge:[^sz-ask-1][^sz-ask-2]");
    let two = two.trim_end().to_string() + "\r\n\r\n[^sz-ask-2]: $b$ arm of the push" + blanks;
    assert_eq!(desk.file().await, two);
    let asked = desk.asked();
    assert_eq!(asked.read_with(desk.cx, |asked, _| asked.kept.len()), 2);

    desk.keys(if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    });
    assert_eq!(desk.file().await, one);
    desk.cx.dispatch_action(editor::actions::Redo);
    desk.draw();
    assert_eq!(desk.file().await, two);
    for _ in 0..3 {
        desk.cx.dispatch_action(Undo);
        desk.draw();
    }
    assert_eq!(desk.file().await, note);
    assert!(!desk.is_shown("asked-kept"));
}

#[gpui::test]
async fn a_note_that_changed_or_cannot_be_written_is_left_alone(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let formula = desk.formula();
    desk.point_at(formula.center());
    desk.keys("? enter");
    let path = Path::new(path!("/notes/Swing.md"));

    // Somebody else wrote it, and the editor has not heard of it yet.
    desk.fs.pause_events();
    let other = NOTE.replace("Balance", "Weigh");
    desk.fs.insert_file(path, other.clone().into_bytes()).await;
    desk.keys("enter");
    assert!(desk.is_shown("asked-notice"));
    assert_eq!(
        (desk.text(), desk.file().await),
        (NOTE.into(), other.clone())
    );
    // Now it has.
    desk.fs.unpause_events_and_flush();
    desk.draw();
    desk.keys("enter");
    assert!(desk.is_shown("asked-notice"));
    assert_eq!(
        (desk.text(), desk.file().await),
        (other.clone(), other.clone())
    );

    desk.keys("escape");
    desk.keys("? enter");
    assert!(desk.is_shown("asked-answer"));
    let buffer = desk.note.read_with(desk.cx, |note, cx| {
        note.buffer().read(cx).as_singleton().expect("one file")
    });
    buffer.update(desk.cx, |buffer, cx| {
        buffer.set_capability(Capability::ReadOnly, cx)
    });
    desk.keys("enter");
    assert!(desk.is_shown("asked-notice"));
    assert_eq!((desk.text(), desk.file().await), (other.clone(), other));
}

#[gpui::test]
async fn space_shows_the_place_and_escape_goes_back_one_by_one(cx: &mut TestAppContext) {
    let far = "Turn it a little more.\n\n".repeat(60);
    let note = NOTE.replace("## Step 1", &format!("{far}## Step 1"));
    let mut desk = Desk::open(cx, &note).await;
    desk.keys("end");
    desk.wait(Duration::from_secs(1));
    let start = desk.scrolled();
    assert!(start > 5.);
    let formula = desk.formula();
    desk.point_at(formula.center());
    desk.keys("? enter");
    assert!(desk.is_shown("asked-from") && !desk.is_shown("asked-place"));

    // A tap is not enough.
    desk.space(true);
    desk.space(false);
    desk.wait(HOLD * 2);
    assert_eq!(desk.scrolled(), start);

    desk.space(true);
    desk.wait(HOLD);
    assert!(desk.scrolled() < 5. && desk.is_shown("asked-place"));
    desk.space(false);
    assert_eq!(desk.scrolled(), start);

    // Enter stays there, and Escape comes back, first to the answer.
    desk.space(true);
    desk.wait(HOLD);
    desk.keys("enter");
    desk.space(false);
    assert!(desk.scrolled() < 5.);
    desk.keys("escape");
    assert_eq!(desk.scrolled(), start);
    assert!(desk.is_shown("asked-answer"));
    desk.keys("escape");
    assert!(!desk.is_shown("asked-question") && desk.has_keys());
    let asked = desk.asked();
    assert!(asked.read_with(desk.cx, |asked, _| asked.painted.is_empty()));
    assert_eq!((desk.text(), desk.scrolled()), (note, start));
}

#[gpui::test]
async fn in_a_narrow_window_the_question_stands_at_the_foot(cx: &mut TestAppContext) {
    // The window may become narrow only when the question is open.
    for width in [640., 1440.] {
        for ends_with in ["escape", "click", "palette"] {
            let mut cx = cx.new_app();
            let mut desk = Desk::open(&mut cx, NOTE).await;
            desk.cx.simulate_resize(size(px(width), px(420.)));
            desk.draw();
            let before = desk.scrolled();
            let formula = desk.formula();
            desk.point_at(formula.center());
            if ends_with == "palette" {
                // One that is typed is put aside, and not closed.
                desk.keys("?");
                desk.write("Q");
            } else {
                desk.keys("? enter");
            }
            desk.cx.simulate_resize(size(px(640.), px(420.)));
            desk.draw();
            let foot = desk.cx.debug_bounds("asked").expect("the question");
            assert!(foot.bottom() >= px(415.), "{foot:?}");
            let formula = desk.formula();
            assert!(formula.bottom() <= foot.top(), "{width}: {formula:?}");
            let made_room = desk.scrolled();
            assert!(made_room > before);
            let stays = match ends_with {
                "escape" => {
                    desk.keys("escape");
                    before
                }
                "click" => {
                    desk.click(point(px(300.), px(90.)));
                    made_room
                }
                _ => {
                    desk.cx
                        .dispatch_action(zed_actions::command_palette::Toggle);
                    desk.draw();
                    made_room
                }
            };
            desk.wait(Duration::from_secs(1));
            assert!(!desk.is_asking());
            // What is closed or put aside has no more say in where the page is.
            for height in [420., 305., 420.] {
                desk.cx.simulate_resize(size(px(640.), px(height)));
                desk.draw();
                assert_eq!(desk.scrolled(), stays, "{width}, {ends_with}, {height}");
            }
        }
    }
}

#[gpui::test]
async fn who_scrolls_away_from_the_place_that_says_it_stays_there(cx: &mut TestAppContext) {
    let far = "Turn it a little more.\n\n".repeat(60);
    let note = NOTE.replace("## Step 1", &format!("{far}## Step 1"));
    // The width when it is asked, and when the reader comes back.
    for (width, later) in [(640., 640.), (1440., 1440.), (640., 1440.), (1440., 640.)] {
        for back_with in ["space", "escape"] {
            let mut cx = cx.new_app();
            let mut desk = Desk::open(&mut cx, &note).await;
            desk.cx.simulate_resize(size(px(width), px(540.)));
            desk.draw();
            desk.keys("end");
            desk.wait(Duration::from_secs(1));
            let formula = desk.formula();
            desk.point_at(formula.center());
            desk.keys("? enter");
            desk.space(true);
            desk.wait(HOLD);
            assert!(desk.is_shown("asked-place"));
            if back_with == "escape" {
                desk.keys("enter");
                desk.space(false);
            }
            let position = point(px(width * 0.4), px(180.));
            desk.point_at(position);
            desk.cx.simulate_event(gpui::ScrollEvent {
                position,
                delta: gpui::ScrollDelta::Lines(point(0., -9.)),
                ..Default::default()
            });
            desk.draw();
            desk.wait(Duration::from_secs(1));
            let went_to = desk.scrolled();
            assert!(went_to > 5.);
            desk.cx.simulate_resize(size(px(later), px(540.)));
            desk.draw();
            desk.draw();
            assert_eq!(desk.scrolled(), went_to, "{width} to {later}, {back_with}");
            if back_with == "escape" {
                desk.keys("escape");
            } else {
                desk.space(false);
            }
            assert_eq!(
                desk.scrolled(),
                went_to,
                "{width} to {later}, {back_with}, back"
            );
            desk.keys("escape");
            assert_eq!(
                desk.scrolled(),
                went_to,
                "{width} to {later}, {back_with}, closed"
            );
        }
    }
}

/// Keeps an answer beside its line and opens a question. Then `keep_from_view` covers a part of
/// the note, and neither may be seen or asked for.
async fn nothing_is_said_of_what_is_kept(
    cx: &mut TestAppContext,
    keep_from_view: impl FnOnce(&mut Desk),
) {
    // The step is part of the answer to the question, which an exam keeps from view.
    let note = NOTE
        .replace("## Question", "## Question 1\n\nState how it moves.")
        .replace("## Step 1", "### Step 1: Moments");
    let mut desk = Desk::open(cx, &note).await;
    let formula = desk.formula();
    desk.point_at(formula.center());
    desk.keys("? enter enter");
    assert!(desk.is_shown("asked-kept"), "the answer is kept");
    desk.keys("? enter");
    assert!(desk.is_shown("asked-answer"));

    keep_from_view(&mut desk);
    desk.draw();
    desk.draw();
    let note = desk.note.clone();
    assert!(
        note.read_with(
            desk.cx,
            |note, _| markdown_live_preview::is_partly_off_page(note)
        ),
        "a part is kept"
    );
    assert!(!desk.is_shown("asked-question"), "the open one closes");
    assert!(!desk.is_shown("asked-kept"), "the kept ones go");
    desk.keys("?");
    assert!(!desk.is_shown("asked-question"), "nothing is asked");
    let asked = desk.asked();
    let is_asking = |desk: &mut Desk| {
        let asked = asked.clone();
        desk.cx.read(|cx| asked.read(cx).question.is_some())
    };
    assert!(!is_asking(&mut desk));
    let drawn = desk
        .cx
        .update(|_, cx| formulas_on_page(&note, cx).first().map(|it| it.picture));
    if let Some(picture) = drawn {
        desk.click_sign(point(picture.left() + px(4.), picture.center().y));
        assert!(!is_asking(&mut desk), "nor by a click");
    }
}

#[gpui::test]
async fn nothing_is_asked_during_an_exam(cx: &mut TestAppContext) {
    nothing_is_said_of_what_is_kept(cx, |desk| {
        desk.cx.dispatch_action(suzuri_clock::AnExam);
        desk.draw();
        desk.keys("enter");
        desk.draw();
    })
    .await;
}

#[gpui::test]
async fn nothing_is_asked_while_covers_lie(cx: &mut TestAppContext) {
    nothing_is_said_of_what_is_kept(cx, |desk| {
        desk.cx.dispatch_action(suzuri_paper::CoverThisStep);
        desk.draw();
    })
    .await;
}

const STEPS: &str = indoc! {r"
    # Pipes

    **Step 1.** Both pipes count:

    $$
    q = a + b
    $$

    **Step 2.** Put in what each of the two is:

    $$
    q = a + b = 1000 k + 2000 k + 3000 k + 4000 k = r + 5000 s + 6000 s + 7000 s + 8000 s
    $$

    That is enough for the garden.
"};

/// Set like a page of a book, such a formula has two rows on the page and is one of the note.
#[gpui::test]
async fn a_sign_in_the_second_row_of_a_cut_formula_is_asked(cx: &mut TestAppContext) {
    let names = r#"{ "study": 1, "list": ["r  what leaks", "k  the first pipe"] }"#;
    let mut desk = Desk::open_with(cx, STEPS, names).await;
    let note = desk.note.clone();
    let drawn = desk
        .cx
        .update(|_, cx| formulas_on_page(&note, cx).remove(1));
    assert!(drawn.source.contains(r"\\"), "{}", drawn.source);
    let em = drawn.picture.size.width / drawn.width_em;
    let picture = drawn.picture;
    let below = picture.bottom() - em * 0.6;
    // It begins with the sign of the relation, and "r" follows on that.
    let mut found = Vec::new();
    for step in 0..12 {
        desk.click_sign(point(picture.left() + em * 0.3 * step as f32, below));
        found.extend(desk.answer());
        desk.keys("escape");
        desk.keys("escape");
    }
    found.dedup();
    assert_eq!(found.first(), answered("r", "what leaks").as_ref());
    // And one in the first row is still the one of that row.
    let mut found = Vec::new();
    for step in 0..12 {
        let x = picture.left() + em * (4. + 0.3 * step as f32);
        desk.click_sign(point(x, picture.top() + em * 0.5));
        found.extend(desk.answer());
        desk.keys("escape");
        desk.keys("escape");
    }
    assert!(found.contains(&answered("k", "the first pipe").expect("an answer")));
}

const DERIVATION: &str = indoc! {r"
    # Plates

    $$
    \begin{aligned}
    u + a &= b \\
    u &= b - a \\
    u c &= (b - a) c
    \end{aligned}
    $$

    Take $a$ across. Then multiply by $c$.
"};

const ROWS: &str = r#"{"study": 1, "list": ["u  height of the plate", "a  its lift"], "rows": [
    {"row": "\\begin{aligned} @1{u} + @2{a} &= @3{b}"},
    {"row": "@1{u} &= @3{b} - @2{a}", "why": "Take $a$ across.", "under": 2},
    {"row": "@1{u} @4{c} &= (@3{b} - @2{a}) @4{c} \\end{aligned}", "why": "Then multiply by $c$.", "under": 3}
]}"#;

/// The look lies over the formula, and a click there is one of the look's.
#[gpui::test]
async fn a_click_with_a_look_open_is_the_looks(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(cx, DERIVATION, ROWS).await;
    let formula = desk.formula();
    // The first letter of the first of its three rows.
    let sign = point(
        formula.left() + px(4.),
        formula.top() + formula.size.height / 6.,
    );
    desk.click_sign(sign);
    let asked = desk.asked();
    let is_asking = |desk: &mut Desk| {
        let asked = asked.clone();
        desk.cx.read(|cx| asked.read(cx).question.is_some())
    };
    assert!(is_asking(&mut desk), "without a look the click asks");
    desk.keys("escape");

    desk.point_at(sign + point(px(9.), px(0.)));
    desk.point_at(sign);
    desk.space(true);
    desk.wait(Duration::from_secs(3));
    desk.keys("enter");
    desk.space(false);
    let note = desk.note.clone();
    let has_look = |desk: &mut Desk| {
        note.read_with(desk.cx, |note, _| {
            markdown_live_preview::has_page_layer(note, markdown_live_preview::LayerOwner::Study)
        })
    };
    assert!(has_look(&mut desk), "the look is kept open");
    desk.click(sign);
    assert!(!is_asking(&mut desk), "only the look answers");
}

/// A result that is carried to a line is no look: a sign beside it still answers.
#[gpui::test]
async fn a_click_asks_while_a_result_is_carried(cx: &mut TestAppContext) {
    let filler = |what: &str| {
        (0..30)
            .map(|line| format!("More about the {what}, line {line}.\n\n"))
            .collect::<String>()
    };
    let note = format!(
        "# Plates\n\n## 1. Arm\n\n$$M = b P \\tag{{1}}$$\n\n{}## 2. Push\n\n{}We use (1) here.\n\n{}",
        filler("arm"),
        filler("push").replace("line 8.\n\n", "line 8.\n\n$$\nb + P\n$$\n\n"),
        filler("end"),
    );
    let study = json!({"study": 1, "list": ["b  arm of the push", "P  push of the hand"], "uses": [
        {"from": r"M = b P \tag{1}", "at": [{"at": "We use (1)", "by": "(1)"}]}
    ]})
    .to_string();
    let mut desk = Desk::open_with(cx, &note, &study).await;
    desk.cx.simulate_resize(size(px(1300.), px(700.)));
    desk.draw();
    let note = desk.note.clone();
    let is_carried = |desk: &mut Desk| {
        note.read_with(desk.cx, |note, _| {
            markdown_live_preview::has_page_layer(note, markdown_live_preview::LayerOwner::Study)
        })
    };
    // On until the second part has begun, with its formula on the page.
    let picture = 'found: {
        for _ in 0..40 {
            desk.space(true);
            desk.space(false);
            desk.wait(Duration::from_secs(2));
            let drawn = desk.cx.update(|_, cx| {
                formulas_on_page(&desk.note, cx)
                    .first()
                    .map(|it| it.picture)
            });
            if let Some(picture) = drawn
                && picture.top() > px(0.)
                && picture.bottom() < px(650.)
                && is_carried(&mut desk)
            {
                break 'found picture;
            }
        }
        panic!("no result was carried to a page with a formula");
    };
    // The line comes up beside what waits there.
    let note = desk.note.clone();
    let carried = |desk: &mut Desk| {
        desk.cx.read(|cx| {
            let owner = markdown_live_preview::LayerOwner::Study;
            let drawn = markdown_live_preview::drawn_beside(note.read(cx), owner, cx);
            drawn.first().copied()
        })
    };
    let card = carried(&mut desk).expect("a card");
    assert!(
        card.top() < picture.bottom() && picture.top() < card.bottom(),
        "{card:?} beside {picture:?}"
    );

    desk.click_sign(point(picture.left() + px(4.), picture.center().y));
    let asked = desk.asked();
    assert!(
        desk.cx.read(|cx| asked.read(cx).question.is_some()),
        "the sign is asked"
    );
    desk.wait(Duration::from_secs(1));
    let card = carried(&mut desk).expect("the card stays");
    for part in ["asked-question", "asked-answer"] {
        let bounds = desk.cx.debug_bounds(part).expect(part);
        assert!(!bounds.intersects(&card), "{part} {bounds:?} on {card:?}");
    }
}

/// What has one thing for a line, and says that a click is on it when told so.
#[derive(Default)]
struct Beside {
    line: std::ops::Range<usize>,
    is_on_it: std::cell::Cell<bool>,
    gone_to: std::cell::Cell<usize>,
}

struct BesideLine(std::rc::Rc<Beside>);

impl suzuri_study::Elsewhere for BesideLine {
    fn revision(&self, _: &gpui::App) -> usize {
        0
    }

    fn line_near(&self, _: Pixels, _: Pixels, _: &gpui::App) -> Option<std::ops::Range<usize>> {
        Some(self.0.line.clone())
    }

    fn prepare(&self, _: Option<usize>, _: &mut gpui::Window, _: &mut gpui::App) {}

    fn hold(&self, _: usize, _: &mut gpui::App) -> usize {
        1
    }

    fn show(&self, _: Option<usize>, _: &mut gpui::App) -> Duration {
        Duration::ZERO
    }

    fn drop_all(&self, _: &mut gpui::App) {}

    fn scroll(&self, _: f32, _: &mut gpui::App) {}

    fn bounds(&self, _: &gpui::App) -> Option<Bounds<Pixels>> {
        Some(Bounds::new(
            point(px(300.), px(100.)),
            size(px(400.), px(30.)),
        ))
    }

    fn draw(
        &self,
        _: &editor::TextOverlayContext,
        _: &mut gpui::Window,
        _: &mut gpui::App,
    ) -> Option<gpui::AnyElement> {
        Some(gpui::IntoElement::into_any_element(gpui::div()))
    }

    fn is_at(&self, _: Point<Pixels>) -> bool {
        self.0.is_on_it.get()
    }

    fn go(&self, _: &mut gpui::Window, _: &mut gpui::App) -> Option<std::ops::Range<usize>> {
        self.0.gone_to.set(self.0.gone_to.get() + 1);
        None
    }
}

/// Only a click on the thing beside a line is its own. A sign elsewhere still answers.
#[gpui::test]
async fn a_click_beside_what_is_from_elsewhere_still_asks(cx: &mut TestAppContext) {
    // The row that is chosen below, as the key means that one.
    let start = NOTE.find(r"J \ddot").expect("the formula");
    let beside = std::rc::Rc::new(Beside {
        line: start..start + 3,
        ..Beside::default()
    });
    cx.update(|cx| {
        let beside = beside.clone();
        suzuri_study::look_elsewhere(cx, move |_, _| {
            Some(std::rc::Rc::new(BesideLine(beside.clone())))
        });
    });
    // Without names, so that the key means what is from elsewhere at once.
    let mut desk = Desk::open_with(cx, NOTE, r#"{"study": 1}"#).await;
    let formula = desk.formula();
    let sign = point(formula.left() + px(4.), formula.center().y);
    let asked = desk.asked();
    let is_asking = |desk: &mut Desk| {
        let asked = asked.clone();
        desk.cx.read(|cx| asked.read(cx).question.is_some())
    };

    // So that the next click on it would ask.
    desk.click(sign);
    assert!(desk.chosen().is_some() && !is_asking(&mut desk));
    desk.space(true);
    desk.wait(Duration::from_secs(1));
    beside.is_on_it.set(true);
    desk.click(sign);
    assert_eq!(beside.gone_to.get(), 1, "the thing is gone to");
    assert!(!is_asking(&mut desk), "and nothing is asked");
    desk.space(false);
    desk.wait(Duration::from_secs(1));

    desk.space(true);
    desk.wait(Duration::from_secs(1));
    beside.is_on_it.set(false);
    desk.click(sign);
    assert!(is_asking(&mut desk), "a sign elsewhere is asked");
    assert_eq!(beside.gone_to.get(), 1);
}

/// Whatever takes the keys from an answer, the page has them afterwards: Space turns it.
#[gpui::test]
async fn the_note_has_its_keys_after_the_command_palette(cx: &mut TestAppContext) {
    let long = format!("{NOTE}{}", "\nAnother paragraph.\n".repeat(80));
    let mut desk = Desk::open(cx, &long).await;
    let answer = |desk: &mut Desk| {
        let formula = desk.formula();
        desk.point_at(formula.center());
        desk.keys("?");
        desk.keys("enter");
        assert!(desk.answer().is_some());
    };
    let turns = |desk: &mut Desk| {
        let before = desk.scrolled();
        desk.space(true);
        desk.space(false);
        desk.wait(Duration::from_secs(1));
        assert!(desk.scrolled() > before, "Space turns the page");
    };
    let to_start = if cfg!(target_os = "macos") {
        "cmd-up"
    } else {
        "ctrl-home"
    };
    let palette = |desk: &mut Desk, typed: &str| {
        desk.cx
            .dispatch_action(zed_actions::command_palette::Toggle);
        desk.draw();
        assert!(!desk.has_keys());
        if typed.is_empty() {
            desk.keys("escape");
        } else {
            desk.write(typed);
            desk.keys("enter");
        }
        desk.draw();
    };

    // Opened and closed again.
    answer(&mut desk);
    palette(&mut desk, "");
    desk.keys("escape");
    assert!(desk.has_keys());
    turns(&mut desk);

    // What is chosen there is done.
    desk.keys(to_start);
    answer(&mut desk);
    let covered = |desk: &mut Desk| {
        let note = desk.note.clone();
        desk.cx
            .update(|_, cx| note.update(cx, |note, cx| covered_from(note, cx)))
    };
    assert_eq!(covered(&mut desk), None);
    palette(&mut desk, "toggle sheet");
    assert!(covered(&mut desk).is_some());
    assert!(desk.has_keys());
    desk.keys("escape");

    // Another window and back.
    desk.keys(to_start);
    answer(&mut desk);
    desk.cx.deactivate_window();
    desk.draw();
    desk.cx.update(|window, _| window.activate_window());
    desk.draw();
    desk.keys("escape");
    assert!(desk.has_keys());
    turns(&mut desk);
}

#[gpui::test]
async fn the_first_click_chooses_and_the_next_one_asks(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let formula = desk.formula();
    let sign = point(formula.left() + px(4.), formula.center().y);
    desk.click(sign);
    assert!(!desk.is_asking());
    let row = desk.chosen();
    assert_eq!(
        row.as_deref(),
        Some(r"J \ddot{\theta} + c \dot{\theta} = P b")
    );
    desk.click(sign);
    assert_eq!(desk.answer(), answered("J", "is the inertia of the gate"));

    // Another sign of the same row needs no more than one click.
    desk.click(point(formula.right() - px(4.), formula.center().y));
    assert_eq!(desk.answer(), answered("b", "arm of the push"));
    desk.keys("escape");
    assert!(!desk.is_asking());
    assert_eq!(desk.chosen(), row);
    desk.keys("escape");
    assert_eq!(desk.chosen(), None);

    // The second click of a double click is one too.
    for click_count in [1, 2] {
        assert!(!desk.is_asking());
        desk.cx.simulate_event(MouseDownEvent {
            position: sign,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count,
            first_mouse: false,
        });
        desk.cx.simulate_event(MouseUpEvent {
            position: sign,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count,
        });
        desk.draw();
    }
    assert_eq!(desk.answer(), answered("J", "is the inertia of the gate"));

    // A row in the words of the note is chosen in the same way.
    desk.keys("escape escape");
    let below = point(formula.left(), formula.bottom() + px(40.));
    let words = (0..20).find_map(|line| {
        desk.click(below + point(px(0.), px(4. * line as f32)));
        desk.chosen().filter(|row| row.contains("stay"))
    });
    assert!(words.is_some() && !desk.is_asking());
    desk.keys("? enter");
    assert_eq!(desk.answer(), answered("b", "arm of the push"));
}

const LEVERS: &str = indoc! {r"
    # Levers

    $$
    \begin{aligned}
    x + a &= b \\
    y &= b - a \\
    z &= c
    \end{aligned}
    $$

    The numbers of the day:

    $$
    1 + 2 = 3
    $$

    That is all.
"};

const LEVER_NAMES: &str = r#"{ "study": 1, "list": [
    "x  way of the first lever", "y  way of the second lever", "z  way of the third lever"
] }"#;

/// The middle of a row of the levers.
fn lever(desk: &mut Desk, index: usize) -> Point<Pixels> {
    let formula = desk.formula();
    let height = formula.size.height * ((index as f32 + 0.5) / 3.);
    point(formula.center().x, formula.top() + height)
}

#[gpui::test]
async fn a_question_is_about_the_chosen_row(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(cx, LEVERS, LEVER_NAMES).await;
    let [second, third] = [1, 2].map(|index| lever(&mut desk, index));
    desk.click(second);
    desk.point_at(third);
    desk.keys("? enter");
    assert_eq!(desk.answer(), answered("y", "way of the second lever"));
    desk.keys("escape escape");
    assert_eq!(desk.chosen(), None);

    // Without a choice it is the row that is pointed at, and the question chooses that.
    let third = third + point(px(5.), px(0.));
    desk.point_at(third);
    desk.keys("? enter");
    assert_eq!(desk.answer(), answered("z", "way of the third lever"));
    assert!(desk.chosen().is_some_and(|row| row.starts_with("z &= c")));
    // And without that the one that was asked last.
    desk.keys("escape escape");
    assert_eq!(desk.chosen(), None);
    desk.keys("? enter");
    assert_eq!(desk.answer(), answered("z", "way of the third lever"));
}

#[gpui::test]
async fn a_row_without_signs_can_be_asked_about(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(cx, LEVERS, LEVER_NAMES).await;
    let note = desk.note.clone();
    let numbers = desk
        .cx
        .update(|_, cx| formulas_on_page(&note, cx).remove(1).picture);
    desk.click(numbers.center());
    assert_eq!(desk.chosen().as_deref(), Some("1 + 2 = 3"));
    desk.keys("?");
    desk.keys("tab enter");
    assert!(desk.is_shown("asked-question"));
    assert_eq!(desk.answer(), None, "no sign of another row is offered");
    desk.write("y");
    desk.keys("enter");
    assert_eq!(desk.answer(), answered("y", "way of the second lever"));
    // What is kept goes to the words before, and never into the formula.
    desk.keys("enter");
    let kept = LEVERS.replace("of the day:", "of the day:[^sz-ask-1]");
    assert_eq!(
        desk.text(),
        format!(
            "{}\n\n[^sz-ask-1]: $y$ way of the second lever\n",
            kept.trim_end()
        )
    );
}

#[gpui::test]
async fn the_row_stays_while_a_question_is_open(cx: &mut TestAppContext) {
    let far = "Turn it a little more.\n\n".repeat(60);
    let note = LEVERS.replace("That is all.", &format!("{far}Here $y$ is far away."));
    let names = r#"{ "study": 1, "list": ["x  far away"] }"#;
    let mut desk = Desk::open_with(cx, &note, names).await;
    let second = lever(&mut desk, 1);
    desk.click(second);
    let row = desk.chosen();
    assert!(row.is_some());
    desk.keys("?");
    // The arrow gives the page its keys back, and is no step to another row.
    desk.keys("down");
    assert_eq!((desk.chosen(), desk.is_asking()), (row.clone(), false));
    desk.keys("?");

    // Not even a look at the place that says it takes it away.
    desk.write("x");
    desk.keys("enter");
    assert!(desk.answer().is_some());
    let start = desk.scrolled();
    desk.space(true);
    desk.wait(HOLD);
    assert!(desk.scrolled() > start + 20., "the page is at the place");
    desk.space(false);
    assert_eq!((desk.scrolled(), desk.chosen()), (start, row.clone()));

    desk.keys("escape");
    assert!(!desk.is_asking());
    assert_eq!(desk.chosen(), row);
    desk.keys("escape");
    assert_eq!(desk.chosen(), None);
}

const BEAM: &str = indoc! {r"
    # Beam

    The load bends it:

    $$
    \frac{d^2 M}{dx^2} = - q
    $$

    That is all.
"};

/// Where a formula is clicked for a sign, from its left and top in shares of its size.
fn in_formula(formula: Bounds<Pixels>, across: f32, down: f32) -> Point<Pixels> {
    formula.origin + point(formula.size.width * across, formula.size.height * down)
}

#[gpui::test]
async fn a_second_click_takes_the_whole_derivative(cx: &mut TestAppContext) {
    let names = r#"{ "study": 1, "list": ["M  bending moment"] }"#;
    let mut desk = Desk::open_with(cx, BEAM, names).await;
    let formula = desk.formula();
    let asked_tex = |desk: &mut Desk| {
        let asked = desk.asked();
        desk.cx.read(|cx| {
            let sign = asked.read(cx).question.as_ref()?.asked.as_ref()?;
            Some(sign.tex.clone())
        })
    };
    // The last letter over the line.
    let letter = (0..30)
        .map(|step| in_formula(formula, 0.02 * step as f32, 0.25))
        .find(|at| {
            desk.click_sign(*at);
            let is_letter = asked_tex(&mut desk).as_deref() == Some("M");
            desk.keys("escape escape");
            is_letter
        })
        .expect("the letter is there");
    desk.click_sign(letter);
    assert_eq!(desk.answer(), answered("M", "bending moment"));
    desk.click(letter);
    let whole = Some(r"\frac{d^2 M}{dx^2}".to_string());
    assert_eq!(asked_tex(&mut desk), whole);
    assert!(desk.is_shown("asked-general") && desk.is_shown("asked-from"));
    assert!(!desk.is_shown("asked-silent"));
    desk.click(letter);
    assert_eq!(asked_tex(&mut desk).as_deref(), Some("M"));
    // Enter has nothing of the note to keep.
    desk.click(letter);
    desk.keys("enter");
    assert_eq!(desk.text(), BEAM);

    desk.keys("escape");
    desk.keys("? enter");
    assert_eq!(asked_tex(&mut desk).as_deref(), Some("M"));
    desk.keys("tab enter");
    assert_eq!(asked_tex(&mut desk), whole);
    desk.keys("tab enter");
    assert_eq!(asked_tex(&mut desk).as_deref(), Some("x"));
}

#[gpui::test]
async fn the_whole_derivative_is_lit_with_its_letters(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, BEAM).await;
    desk.keys("? tab");
    let asked = desk.asked();
    let note = desk.note.clone();
    let (whole, letter) = desk.cx.read(|cx| {
        let asked = asked.read(cx);
        let drawn = formulas_on_page(&note, cx).remove(0);
        let snapshot = note.read(cx).buffer().read(cx).snapshot(cx);
        let place = place_of_cut(&drawn, &snapshot);
        let cut = asked.cuts[&place].clone().expect("it can be cut");
        let question = asked.question.as_ref().expect("a question");
        let meant = question.lit.clone().expect("the whole is lit");
        assert_eq!(meant.key, r"\frac{d^2M}{dx^2}");
        let whole = cut.lit_pieces(|sign| meant.is(sign));
        (whole, cut.lit_pieces(|sign| sign.key == "M"))
    });
    // d, 2, M, the line, d, x and 2, and then "= - q".
    assert_eq!(
        whole.iter().filter(|is_lit| **is_lit).count(),
        7,
        "{whole:?}"
    );
    assert_eq!(
        whole.iter().filter(|is_lit| !**is_lit).count(),
        3,
        "{whole:?}"
    );
    assert_eq!(letter.iter().filter(|is_lit| **is_lit).count(), 1);
}

#[gpui::test]
async fn undo_in_a_question_leaves_the_previous_answer_in_the_note(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let formula = desk.formula();
    desk.point_at(formula.center());
    desk.keys("? enter enter");
    let kept = desk.file().await;
    assert!(kept.contains("[^sz-ask-1]"));

    let (undo, redo) = if cfg!(target_os = "macos") {
        ("cmd-z", "cmd-shift-z")
    } else {
        ("ctrl-z", "ctrl-shift-z")
    };
    desk.keys("?");
    let asked = desk.asked();
    let typed = |desk: &Desk| {
        asked.read_with(desk.cx, |asked, _| {
            asked.question.as_ref().expect("still open").typed.clone()
        })
    };
    desk.write("n");
    assert!(desk.is_shown("asked-question"));
    desk.keys(undo);
    assert_eq!(desk.file().await, kept);
    assert_eq!(typed(&desk), "");
    desk.keys(undo);
    desk.keys(redo);
    assert_eq!(typed(&desk), "n");
    desk.keys("space backspace");
    desk.keys(undo);
    assert_eq!(typed(&desk), "n ");
    desk.write("x");
    desk.keys(redo);
    assert_eq!(typed(&desk), "n x");
    assert_eq!(desk.text(), kept);
    desk.keys("escape");
    desk.keys(undo);
    assert_eq!(desk.file().await, NOTE);
    desk.keys("?");
    desk.keys(redo);
    assert_eq!(desk.file().await, NOTE);
    desk.keys("escape");
    desk.keys(redo);
    assert_eq!(desk.file().await, kept);
}

#[gpui::test]
async fn a_question_does_not_quote_what_the_sheet_covers(cx: &mut TestAppContext) {
    let note = indoc! {r"
        # Pebble

        What does $J$ mean here?

        $$
        J = m r^2
        $$

        The answer is below.

        Here $J$ is the inertia of the silver wheel.
    "};
    let mut desk = Desk::open_with(cx, note, "{}").await;
    let agent = agent::StandIn::new(&mut desk);
    let formula = desk.formula();
    desk.click(formula.center());
    desk.keys("f7");
    let editor = desk.note.clone();
    let covered = editor.update(desk.cx, |editor, cx| covered_from(editor, cx));
    assert!(covered.is_some_and(|from| from.row <= 10));
    desk.keys("? enter");
    assert_eq!(desk.stage(), Some(Stage::UnderSheet));
    desk.wait(Duration::from_secs(2));
    assert_eq!(agent.count(), 0);
    desk.keys("escape f7");
    desk.click(formula.center());
    desk.keys("? enter");
    assert_eq!(
        desk.answer(),
        answered("J", "is the inertia of the silver wheel")
    );
    desk.keys("f7");
    assert_eq!(desk.stage(), None);
    desk.keys("? enter");
    assert_eq!(desk.stage(), Some(Stage::UnderSheet));
    desk.keys("f7");
    assert_eq!(desk.stage(), Some(Stage::Asking));
    desk.keys("enter");
    assert_eq!(
        desk.answer(),
        answered("J", "is the inertia of the silver wheel")
    );
    assert_eq!(agent.count(), 0);
}

/// It was read already, and its row is still there. That it is written at the end of the note, like
/// every footnote, is nothing the sheet hides.
#[gpui::test]
async fn a_kept_answer_stays_beside_its_row_when_the_sheet_is_laid(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let formula = desk.formula();
    desk.click(formula.center());
    desk.keys("? enter enter");
    let asked = desk.asked();
    let kept = |desk: &Desk| asked.read_with(desk.cx, |asked, _| asked.kept.len());
    assert_eq!(kept(&desk), 1);
    desk.click(formula.center());
    desk.keys("f7");
    let editor = desk.note.clone();
    let covered = |desk: &mut Desk| {
        editor
            .update(desk.cx, |editor, cx| covered_from(editor, cx))
            .is_some()
    };
    assert!(covered(&mut desk));
    assert_eq!(kept(&desk), 1);
    assert!(desk.is_shown("asked-kept"));
    desk.keys("f7");
    assert!(!covered(&mut desk));
    assert_eq!(kept(&desk), 1);

    // One that belongs to a covered row does wait under the sheet.
    let heading = desk.words("Question");
    desk.click(heading.center());
    desk.keys("f7");
    assert!(covered(&mut desk));
    assert_eq!(kept(&desk), 0);
    desk.keys("f7");
    assert_eq!(kept(&desk), 1);
}

/// Only what is being typed would be lost.
#[gpui::test]
async fn an_answer_that_is_read_holds_no_key_back(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let formula = desk.formula();
    let read = if cfg!(target_os = "macos") {
        "cmd-e"
    } else {
        "ctrl-e"
    };
    let note = desk.note.clone();
    let is_reading = |desk: &Desk| {
        note.read_with(desk.cx, |note, _| {
            markdown_live_preview::reading::is_reading(note)
        })
    };
    for keys in ["?", "? enter", "? J enter"] {
        desk.click(formula.center());
        desk.keys(keys);
        assert!(desk.is_asking() && is_reading(&desk), "{keys}");
        desk.keys(read);
        assert!(!is_reading(&desk), "{keys}");
        desk.keys(read);
        assert!(is_reading(&desk), "{keys}");
    }
    desk.click(formula.center());
    desk.keys("? J");
    desk.keys(read);
    assert!(desk.is_asking() && is_reading(&desk));
}

/// The same note beside itself: what was kept in one column is taken back there and brought again,
/// right after a question was closed, whatever was typed in that.
#[gpui::test]
async fn undo_of_the_page_works_after_a_question_in_both_columns(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let (undo, redo) = if cfg!(target_os = "macos") {
        ("cmd-z", "cmd-shift-z")
    } else {
        ("ctrl-z", "ctrl-shift-z")
    };
    let left = desk.note.clone();
    let left_pane = desk.cx.update(|window, cx| window.focused(cx));
    desk.cx.dispatch_action(workspace::SplitRight::default());
    desk.wait(Duration::from_secs(1));
    let right = desk.focused_note();
    assert_ne!(left, right);
    desk.note = right.clone();
    if !desk.is_read() {
        desk.cx.dispatch_action(ToggleReadingMode);
        desk.draw();
    }
    for note in [&right, &left] {
        desk.note = note.clone();
        if *note == left {
            let left_pane = left_pane.clone().expect("the first column has the keys");
            desk.cx.update(|window, cx| window.focus(&left_pane, cx));
            desk.draw();
        }
        assert!(desk.is_read() && desk.has_keys());
        let formula = desk.formula();
        desk.point_at(formula.center());
        desk.keys("? enter enter");
        let kept = desk.file().await;
        assert!(kept.contains("[^sz-ask-1]"));
        for close in ["escape", "enter escape"] {
            desk.keys("?");
            desk.write("Pb");
            desk.keys(undo);
            desk.keys(close);
            assert!(!desk.is_asking() && desk.has_keys());
            assert_eq!(desk.file().await, kept);
            desk.keys(undo);
            assert_eq!(desk.file().await, NOTE, "{close}");
            desk.keys("?");
            desk.write("b");
            desk.keys(close);
            desk.keys(redo);
            assert_eq!(desk.file().await, kept, "{close}");
        }
        desk.keys(undo);
        assert_eq!(desk.file().await, NOTE);
    }
}

#[gpui::test]
async fn the_side_arrows_turn_between_signs(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let formula = desk.formula();
    desk.point_at(formula.center());
    desk.keys("? right right enter");
    assert_eq!(desk.answer(), answered("c", "is the drag of the hinge"));
    desk.keys("left shift-tab enter");
    assert_eq!(desk.answer(), answered("J", "is the inertia of the gate"));
    desk.keys("escape");
    assert!(desk.has_keys());
}

/// Two springs one after the other, in one exercise and then in another.
const SPRINGS: &str = indoc! {r"
    # Springs

    ## Exercise 1

    Find $s_2$ from the two rows with $c = 1/\sqrt{3}$, where $k$ is the stiffness of the spring.

    $$
    k \begin{bmatrix} 1 & -c \\ -c & 3 \end{bmatrix} \begin{Bmatrix} s_1 \\ s_2 \end{Bmatrix} = \begin{Bmatrix} F \\ 0 \end{Bmatrix}
    $$

    Divide by $k$:

    $$
    s_1 = \frac Fk + c\,s_2
    $$

    Since $c^2 = 1/3$ and $\frac{k}{k} = 1$:

    $$
    s_2 = \frac{cF}{k}
    $$

    > [!note] In words
    > The share $k/2$ goes to one side.

    ## Exercise 2

    Here $k$ is the wave number.

    $$
    s_1 = \frac{F}{k}
    $$
"};

/// What is lit: how many signs of each formula on a line of its own, and the formulas in the text,
/// with whether all of it is.
fn lit_on_page(desk: &mut Desk) -> (Vec<usize>, Vec<(String, bool)>) {
    desk.draw();
    let asked = desk.asked();
    let note = desk.note.clone();
    desk.cx.read(|cx| {
        let asked = asked.read(cx);
        let question = asked.question.as_ref().expect("a question");
        let meant = question.lit.as_ref().expect("a sign is lit");
        let snapshot = note.read(cx).buffer().read(cx).snapshot(cx);
        let rows = formulas_on_page(&note, cx)
            .into_iter()
            .map(|drawn| {
                let cut = asked.cuts[&place_of_cut(&drawn, &snapshot)].as_ref();
                let is_lit = cut
                    .expect("it can be cut")
                    .lit_pieces(|sign| meant.is(sign));
                is_lit.into_iter().filter(|is_lit| *is_lit).count()
            })
            .collect();
        let text = snapshot.text();
        let in_text = asked
            .lit_in_text(&note, cx)
            .into_iter()
            .map(|lit| {
                let from = &text[lit.start.to_offset(&snapshot).0 + 1..];
                let formula = from.split('$').next().expect("a formula");
                (formula.to_string(), lit.part.is_none())
            })
            .collect();
        (rows, in_text)
    })
}

#[gpui::test]
async fn a_sign_is_lit_wherever_it_means_the_same(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(cx, SPRINGS, "{}").await;
    desk.cx.simulate_resize(size(px(1252.), px(1600.)));
    let formula = desk.formula();
    desk.point_at(formula.center());
    desk.keys("? k enter");
    let (rows, in_text) = lit_on_page(&mut desk);
    assert_eq!(rows, [1, 1, 1, 0]);
    let in_text = in_text
        .iter()
        .map(|(formula, is_whole)| (formula.as_str(), *is_whole))
        .collect::<Vec<_>>();
    assert_eq!(
        in_text,
        [
            ("k", true),
            ("k", true),
            (r"\frac{k}{k} = 1", false),
            ("k/2", false)
        ]
    );
    // What the note says nothing of is lit in its own exercise.
    desk.keys("escape ? c enter");
    let (rows, in_text) = lit_on_page(&mut desk);
    assert_eq!(rows, [2, 1, 1, 0]);
    let in_text = in_text.iter().map(|(formula, _)| formula.as_str());
    let in_text = in_text.collect::<Vec<_>>();
    assert_eq!(in_text, [r"c = 1/\sqrt{3}", "c^2 = 1/3"]);
}

#[gpui::test]
async fn a_formula_that_comes_into_sight_is_lit_too(cx: &mut TestAppContext) {
    let far = SPRINGS.replace(
        "Divide by",
        &format!("{}Divide by", "Words.\n\n".repeat(40)),
    );
    let mut desk = Desk::open_with(cx, &far, "{}").await;
    let formula = desk.formula();
    desk.point_at(formula.center());
    desk.keys("? k enter");
    let (rows, _) = lit_on_page(&mut desk);
    assert_eq!(rows, [1]);
    let comes_at = (1..12).map(|step| 8. * step as f64).find(|y| {
        desk.note.update_in(desk.cx, |note, window, cx| {
            note.set_scroll_position(point(0., *y), window, cx);
        });
        let (rows, _) = lit_on_page(&mut desk);
        !rows.is_empty() && desk.scrolled() > 40.
    });
    assert!(comes_at.is_some());
    let (rows, _) = lit_on_page(&mut desk);
    assert_eq!(rows[0], 1);
}

#[gpui::test]
async fn a_value_beside_the_row_is_an_answer(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(cx, SPRINGS, "{}").await;
    let formula = desk.formula();
    desk.point_at(formula.center());
    desk.keys("? c enter");
    assert_eq!(desk.answer(), answered("c", r"is $1/\sqrt{3}$"));
    assert!(desk.is_shown("asked-from"));
}

#[gpui::test]
async fn staying_at_a_sign_brings_its_answer(cx: &mut TestAppContext) {
    let names = r#"{ "study": 1, "list": ["M  bending moment"] }"#;
    let mut desk = Desk::open_with(cx, BEAM, names).await;
    desk.keys("? tab");
    assert!(!desk.is_shown("asked-general"), "one may go on");
    desk.wait(BEFORE_YES);
    assert!(desk.is_shown("asked-general") && desk.is_shown("asked-from"));
    let before = desk.text();
    // An Enter that was on its way asks and keeps nothing.
    desk.keys("shift-tab");
    desk.wait(BEFORE_YES);
    assert_eq!(desk.answer(), answered("M", "bending moment"));
    desk.keys("enter");
    assert_eq!(desk.text(), before);
    desk.wait(BEFORE_YES);
    desk.keys("enter");
    assert_ne!(desk.text(), before);
}

#[gpui::test]
async fn the_answer_lets_the_next_click_choose_another_row(cx: &mut TestAppContext) {
    let source = "$$x = y$$\n\nTake another step with $x$.\n\n$$z = x$$\n";
    let mut desk = Desk::open_with(cx, source, LEVER_NAMES).await;
    let note = desk.note.clone();
    let places = desk.cx.update(|_, cx| formulas_on_page(&note, cx));
    let first = places[0].picture;
    let second = places[1].picture;
    let x = point(first.left() + px(4.), first.center().y);
    let z = point(second.left() + px(4.), second.center().y);
    desk.click_sign(x);
    assert_eq!(desk.answer(), answered("x", "way of the first lever"));
    desk.click(z);
    assert_eq!(desk.answer(), answered("z", "way of the third lever"));
    assert_eq!(desk.chosen().as_deref(), Some("z = x"));
    desk.click(z);
    assert!(!desk.is_asking() && desk.has_keys());
    desk.click(z);
    assert!(desk.is_asking());
    let words = desk.words("Take another step with $x$.");
    desk.click(words.center());
    assert!(!desk.is_asking() && desk.has_keys());
    assert_eq!(
        desk.chosen().as_deref(),
        Some("Take another step with $x$.")
    );
    assert_eq!(desk.text(), source);
}

#[gpui::test]
async fn the_answer_does_not_need_a_change_of_focus_to_close(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    desk.cx.deactivate_window();
    desk.draw();
    let formula = desk.formula();
    let sign = point(formula.left() + px(4.), formula.center().y);
    desk.click_sign(sign);
    assert!(desk.is_asking());
    desk.click(point(formula.right() - px(4.), formula.center().y));
    assert_eq!(desk.answer(), answered("b", "arm of the push"));
    let answer = desk.cx.debug_bounds("asked-answer").expect("an answer");
    desk.click(answer.center());
    assert!(!desk.is_asking());
    assert_eq!(desk.text(), NOTE);
}

#[gpui::test]
async fn a_short_list_below_the_formula_answers_a_click(cx: &mut TestAppContext) {
    let source = r"$$\rho h = q$$

$\rho$ density, $h$ depth, $q$ mass per unit area (kg/m²), $v(r,t)$ angular velocity.
";
    let mut desk = Desk::open_with(cx, source, "{}").await;
    let claude = agent::StandIn::new(&mut desk);
    let formula = desk.formula();
    desk.click_sign(point(formula.left() + px(4.), formula.center().y));
    assert_eq!(desk.answer(), answered(r"\rho", "density"));
    desk.click(point(formula.right() - px(4.), formula.center().y));
    assert_eq!(desk.answer(), answered("q", "mass per unit area (kg/m²)"));
    assert_eq!(claude.count(), 0);
    assert_eq!(desk.text(), source);
}

#[gpui::test]
async fn each_picture_in_a_sentence_answers_for_its_own_sign(cx: &mut TestAppContext) {
    let source =
        "Read $x = 21$ on the first scale and $y = 34$ on the other. Compare with $z = 55$.\n";
    let mut desk = Desk::open_with(cx, source, LEVER_NAMES).await;
    for (formula, sign, name) in [
        ("mdlp-formula-x = 21", "x", "way of the first lever"),
        ("mdlp-formula-y = 34", "y", "way of the second lever"),
        ("mdlp-formula-z = 55", "z", "way of the third lever"),
    ] {
        let picture = desk.cx.debug_bounds(formula).expect("drawn");
        let at = point(picture.left() + px(5.), picture.center().y);
        if desk.chosen().is_none() {
            desk.click(at);
        }
        desk.click(at);
        assert_eq!(desk.answer(), answered(sign, name), "{formula}");
    }
}

#[gpui::test]
async fn the_top_of_a_fraction_in_a_list_is_not_its_denominator(cx: &mut TestAppContext) {
    let source = "- Compare the ratios  \n  $x = \\frac{y}{z}$  \n  $z = \\frac{x}{y}$\n";
    let mut desk = Desk::open_with(cx, source, LEVER_NAMES).await;
    let picture = desk
        .cx
        .debug_bounds(r"mdlp-formula-x = \frac{y}{z}")
        .expect("the first fraction");
    let at = |x, y| in_formula(picture, x, y);
    desk.click_sign(at(0.1, 0.5));
    assert_eq!(desk.answer(), answered("x", "way of the first lever"));
    desk.click(at(0.8, 0.23));
    assert_eq!(desk.answer(), answered("{y}", "way of the second lever"));
    desk.click(at(0.8, 0.77));
    assert_eq!(desk.answer(), answered("{z}", "way of the third lever"));
}

#[gpui::test]
async fn signs_in_a_box_answer_in_the_sentence_and_on_their_own_row(cx: &mut TestAppContext) {
    let source = "> [!note] Balance\n> 1. Take $x$ and $y$ together.  \n>    $y = 3x$\n>\n> $$z = x + y$$\n\nAfter the box.\n";
    let mut desk = Desk::open_with(cx, source, LEVER_NAMES).await;
    for (selector, sign, name) in [
        ("mdlp-formula-x", "x", "way of the first lever"),
        ("mdlp-formula-y", "y", "way of the second lever"),
        ("mdlp-formula-y = 3x", "y", "way of the second lever"),
        ("mdlp-formula-z = x + y", "z", "way of the third lever"),
    ] {
        let picture = desk
            .cx
            .debug_bounds(selector)
            .expect("a picture in the box");
        let at = point(picture.left() + px(4.), picture.center().y);
        if desk.chosen().is_none() {
            desk.click(at);
        }
        desk.click(at);
        assert_eq!(desk.answer(), answered(sign, name), "{selector}");
    }
}

#[gpui::test]
async fn opening_the_exam_closes_the_question_at_the_foot(cx: &mut TestAppContext) {
    let note = NOTE
        .replace("## Question", "## Question 1\n\nState how it moves.")
        .replace("## Step 1", "### Step 1: Moments");
    let mut desk = Desk::open(cx, &note).await;
    desk.cx.simulate_resize(size(px(700.), px(900.)));
    desk.draw();
    let sign = desk.sign("J");
    desk.click_sign(sign.center());
    assert!(desk.is_shown("asked-question"));
    desk.cx.deactivate_window();
    desk.cx.dispatch_action(suzuri_clock::AnExam);
    desk.draw();
    assert!(desk.is_shown("exam-begin"));
    desk.cx.update(|window, _| window.activate_window());
    desk.draw();
    assert!(desk.stage().is_none());
    assert!(!desk.is_shown("asked-question"));
}

#[gpui::test]
async fn opening_the_sheet_closes_the_question_at_the_foot(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let sign = desk.sign("J");
    desk.click_sign(sign.center());
    assert!(desk.is_shown("asked-question"));
    desk.keys("f7");
    assert!(desk.is_shown("sheet-lift"));
    assert!(desk.stage().is_none());
    assert!(!desk.is_shown("asked-question"));
}

#[gpui::test]
async fn the_answer_leaves_with_its_line(cx: &mut TestAppContext) {
    for width in [1280., 700.] {
        let before = "Turn the handle.\n\n".repeat(50);
        let source = format!("{before}$$x = y$$\n\nNow read $z$.\n");
        let mut desk = Desk::open_with(cx, &source, LEVER_NAMES).await;
        desk.cx.simulate_resize(size(px(width), px(600.)));
        desk.cx.update(|_, cx| cx.set_reduce_motion(false));
        for picture in ["mdlp-formula-x = y", "mdlp-formula-z"] {
            desk.keys("end");
            desk.wait(Duration::from_secs(1));
            let bounds = desk.cx.debug_bounds(picture).expect("at the end");
            desk.click_sign(point(bounds.left() + px(4.), bounds.center().y));
            desk.wait(Duration::from_secs(1));
            assert!(desk.is_shown("asked-answer"));
            assert!(desk.scrolled() > 25.);
            desk.note.update_in(desk.cx, |note, window, cx| {
                note.set_scroll_position(point(0., 0.), window, cx);
            });
            desk.draw();
            assert!(!desk.is_shown(picture));
            assert!(!desk.is_shown("asked-answer"), "{picture}, {width}");
            assert!(!desk.is_shown("asked-line"));
            assert!(desk.has_keys());
            assert!(desk.chosen().is_none());
            assert_eq!(desk.scrolled(), 0.);
        }
    }
}

#[gpui::test]
async fn one_letter_on_a_page_of_three_thousand_lines(cx: &mut TestAppContext) {
    let source = super::meaning_review::long_note();
    let mut desk = Desk::open_with(
        cx,
        &source,
        r#"{"study":1,"list":["m  mass of the shell"]}"#,
    )
    .await;
    assert_eq!(desk.text(), source);
    desk.cx.dispatch_action(ToggleReadingMode);
    desk.draw();
    desk.keys("ctrl-home");
    let start = std::time::Instant::now();
    desk.cx.simulate_input("x");
    let typed = start.elapsed();
    desk.draw();
    let drawn = start.elapsed();
    assert_eq!(desk.text(), format!("x{source}"));
    eprintln!("3000 lines, one letter {typed:?}, including settling and three redraws {drawn:?}");
    desk.cx.dispatch_action(Undo);
    desk.draw();
    assert_eq!(desk.text().as_bytes(), source.as_bytes());
}

const BELT: &str = indoc! {r"
    # Sand on a belt

    Here $\dot n_a$ is the count of grains in a second. $U$ is the speed of the belt.

    $$
    S_x = \dot n_a\,U - \dot n_a\,W
    $$
"};

const BELT_LIST: &str = r#"{"study": 1, "list": ["@off  what leaves", "@on  what comes"],
    "rows": [{"row": "S_x = @off{\\dot n_a\\,U} @on{- \\dot n_a\\,W}"}]}"#;

fn asked_tex(desk: &mut Desk) -> Option<String> {
    let asked = desk.asked();
    desk.cx.read(|cx| {
        let sign = asked.read(cx).question.as_ref()?.asked.as_ref()?;
        Some(sign.tex.clone())
    })
}

/// The same as with the letter of a derivative.
#[gpui::test]
async fn a_click_in_a_named_piece_takes_the_sign_and_then_the_piece(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(cx, BELT, BELT_LIST).await;
    let speed = desk.sign("U").center();
    desk.click_sign(speed);
    assert_eq!(desk.answer(), answered("U", "is the speed of the belt"));
    desk.click(speed);
    assert_eq!(asked_tex(&mut desk).as_deref(), Some(r"\dot n_a\,U"));
    assert_eq!(desk.answer(), answered(r"\dot n_a\,U", "what leaves"));
    desk.click(speed);
    assert_eq!(asked_tex(&mut desk).as_deref(), Some("U"));
}

#[gpui::test]
async fn a_question_in_own_words_stands_as_it_was_typed(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let formula = desk.formula();
    desk.point_at(formula.center());
    for (typed, has_words) in [("why is it half", false), ("P", true), ("whirl", true)] {
        desk.keys("?");
        for (index, word) in typed.split(' ').enumerate() {
            if index > 0 {
                desk.keys("space");
            }
            desk.write(word);
        }
        assert!(desk.is_shown("asked-question"));
        assert_eq!(desk.is_shown("asked-what-is"), has_words, "{typed}");
        desk.keys("enter");
        assert_eq!(desk.is_shown("asked-what-is"), has_words, "{typed}");
        desk.keys("escape escape");
    }
}

#[gpui::test]
async fn the_voice_yields_the_foot_back_to_a_draft_but_not_to_an_answer(cx: &mut TestAppContext) {
    use gpui::{App, IntoElement as _, Styled as _, Window, div};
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
                foot: Some(div().w_full().h(px(60.)).into_any_element()),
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

    let mut desk = Desk::open(cx, NOTE).await;
    let offer = |desk: &mut Desk| {
        let offer = std::rc::Rc::new(Offer(desk.note.downgrade()));
        desk.note.update(desk.cx, |editor, cx| {
            set_page_layer(editor, LayerOwner::Voice, Some(offer), cx)
        });
        desk.draw();
    };
    let top = |desk: &mut Desk| {
        desk.note.read_with(desk.cx, |note, _| {
            markdown_live_preview::layer_at_foot(note)
        })
    };
    offer(&mut desk);
    let formula = desk.formula();
    desk.point_at(formula.center());
    desk.keys("?");
    assert!(desk.is_shown("asked"));
    assert_eq!(top(&mut desk), Some(LayerOwner::Voice));
    desk.cx.simulate_resize(size(px(640.), px(480.)));
    desk.draw();
    assert_eq!(top(&mut desk), Some(LayerOwner::Asked));
    desk.keys("escape");
    assert_eq!(top(&mut desk), Some(LayerOwner::Voice));
    desk.keys("escape");
    for draft in [false, true] {
        let formula = desk.formula();
        desk.point_at(formula.center());
        desk.keys("?");
        if draft {
            desk.write("h");
            assert!(desk.is_shown("asked-question"));
        } else {
            desk.keys("enter");
            assert!(desk.is_shown("asked-answer"));
        }
        assert!(desk.is_shown("asked"));
        offer(&mut desk);
        assert!(!desk.is_shown("asked"));
        desk.keys("escape");
        assert_eq!(desk.is_shown("asked"), draft);
        if draft {
            desk.write("i");
            let asked = desk.asked();
            assert_eq!(
                asked.read_with(desk.cx, |asked, _| asked
                    .question
                    .as_ref()
                    .unwrap()
                    .typed
                    .clone()),
                "hi"
            );
        }
    }
}
