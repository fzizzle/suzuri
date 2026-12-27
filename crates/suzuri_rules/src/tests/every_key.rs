//! Every key in a note, with all that the app lays over one. A listener that takes a key and does
//! nothing with it keeps it from what lies under it, and nobody sees why.

use std::{
    cell::RefCell, collections::BTreeSet, ops::Range, path::PathBuf, rc::Rc, time::Duration,
};

use editor::{Editor, MultiBufferOffset, SelectionEffects, scroll::Autoscroll};
use gpui::{
    Action, AppContext as _, ClipboardItem, Entity, Focusable as _, Global, Keystroke,
    TestAppContext, UpdateGlobal as _, VisualTestContext, WeakEntity, px,
};
use markdown_live_preview::{covered_from, reading::ToggleReadingMode};
use multi_buffer::ToOffset as _;
use project::{FakeFs, RealFs};
use serde_json::json;
use settings::SettingsStore;
use suzuri_disk_changes::watch_notes;
use util::{path, test::TempTree};
use workspace::CloseIntent;

use super::desk::{Desk, SETTLED, file, page, prepare_to_close, wait, write};

pub(super) const KEYS: &[&str] = &[
    "tab",
    "shift-tab",
    "enter",
    "space",
    "escape",
    "backspace",
    "delete",
    "left",
    "right",
    "up",
    "down",
    "home",
    "end",
    "pageup",
    "pagedown",
    "ctrl-home",
    "ctrl-end",
    "ctrl-z",
    "ctrl-y",
    "ctrl-a",
    "ctrl-c",
    "ctrl-x",
    "ctrl-v",
    "ctrl-f",
];

/// These change the line of the cursor.
pub(super) const LINE_KEYS: &[&str] =
    &["alt-up", "alt-down", "ctrl-[", "ctrl-]", "alt-b", "ctrl-i"];

/// All editors, also those of a cell or of a field.
#[derive(Clone, Default)]
struct Editors(Rc<RefCell<Vec<WeakEntity<Editor>>>>);

impl Global for Editors {}

/// In the order of the app, or only what a note is without us.
pub(super) fn init(is_plain: bool, cx: &mut TestAppContext) {
    cx.update(|cx| {
        let settings = SettingsStore::test(cx);
        cx.set_global(settings);
        cx.set_global(db::AppDatabase::test_new());
        theme_settings::init(theme::LoadThemes::JustBase, cx);
        let editors = Editors::default();
        cx.set_global(editors.clone());
        cx.observe_new(move |_: &mut Editor, _, cx| {
            editors.0.borrow_mut().push(cx.weak_entity());
        })
        .detach();
        command_palette_hooks::init(cx);
        editor::init(cx);
        search::init(cx);
        if !is_plain {
            markdown_live_preview::init(cx);
            markdown_export::init(cx);
            markdown_writing::init(cx);
            watch_notes(cx);
            suzuri_line::init(cx);
            suzuri_lines::init(cx);
            suzuri_recent_files::init(cx);
            suzuri_voice_ui::init(cx);
            suzuri_stand::init(cx);
            suzuri_clock::init(cx);
            suzuri_study::init(cx);
            suzuri_evening::init(cx);
            suzuri_paper::init(cx);
            suzuri_lamp::init(cx);
            suzuri_asked::init(cx);
        }
        assets::Assets.load_test_fonts(cx);
        let keymap = settings::DEFAULT_KEYMAP_PATH;
        let keys = settings::KeymapFile::load_asset_allow_partial_failure(keymap, cx);
        cx.bind_keys(keys.unwrap());
        SettingsStore::update_global(cx, |store, cx| {
            let settings = r#"{
                "git": { "git_gutter": "hide" },
                "gutter": { "line_numbers": false, "folds": false, "runnables": false },
                "autosave": "off",
                "tab_size": 2
            }"#;
            store.set_user_settings(settings, cx).result().unwrap();
        });
    });
}

/// A note alone in a window, with something in the clipboard and a search bar to be opened.
async fn open(note: &str, cx: &mut TestAppContext) -> Desk {
    open_note(note, cx, Desk::pause).await
}

async fn open_note(note: &str, cx: &mut TestAppContext, pause: fn(&mut Desk, u64)) -> Desk {
    let fs = FakeFs::new(cx.executor());
    let files = json!({ "note.md": note, "note.study": r#"{"study": 1}"# });
    fs.insert_tree(path!("/notes"), files).await;
    let mut desk = Desk::undrawn(fs, path!("/notes"), "note.md", cx).await;
    pause(&mut desk, 100);
    desk.workspace
        .update_in(&mut desk.cx, |workspace, window, cx| {
            let search_bar = cx.new(|cx| search::BufferSearchBar::new(None, window, cx));
            let toolbar = workspace.active_pane().read(cx).toolbar().clone();
            toolbar.update(cx, |toolbar, cx| toolbar.add_item(search_bar, window, cx));
        });
    desk.cx.update(|window, cx| {
        window.activate_window();
        cx.write_to_clipboard(ClipboardItem::new_string("pasted".into()));
    });
    pause(&mut desk, 300);
    desk
}

/// What a key can change.
#[derive(Clone, Debug, PartialEq)]
struct Seen {
    text: String,
    selections: Vec<Range<usize>>,
    /// In rows, to a tenth.
    scroll: i64,
    clipboard: Option<String>,
    /// The text and the cursor of a field that has the keys.
    field: Option<(String, Vec<Range<usize>>)>,
    in_sight: bool,
    covered: Option<u32>,
    /// What has the keys, and in which ways it is used.
    contexts: BTreeSet<String>,
}

fn text_and_selections(
    editor: &Entity<Editor>,
    cx: &mut VisualTestContext,
) -> (String, Vec<Range<usize>>) {
    editor.update(cx, |editor, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let selections = editor.selections.disjoint_anchors_arc();
        let offsets = selections.iter().map(|selection| {
            selection.start.to_offset(&snapshot).0..selection.end.to_offset(&snapshot).0
        });
        (snapshot.text(), offsets.collect())
    })
}

impl<F: project::Fs + 'static> Desk<F> {
    fn look(&mut self) -> Seen {
        self.pause(150);
        self.seen()
    }

    fn focused_input(&mut self) -> Option<Entity<Editor>> {
        let note = self.editor.clone();
        let editors = self.cx.update(|_, cx| cx.global::<Editors>().clone());
        let editors = editors
            .0
            .borrow()
            .iter()
            .filter_map(WeakEntity::upgrade)
            .collect::<Vec<_>>();
        editors.into_iter().find(|editor| {
            *editor != note
                && self
                    .cx
                    .update(|window, cx| editor.focus_handle(cx).is_focused(window))
        })
    }

    fn seen(&mut self) -> Seen {
        let (text, selections) = text_and_selections(&self.editor.clone(), &mut self.cx);
        let scroll = self
            .editor
            .update(&mut self.cx, |editor, cx| editor.scroll_position(cx).y);
        let scroll = (scroll * 10.).round() as i64;
        let covered = self
            .editor
            .update(&mut self.cx, |editor, cx| covered_from(editor, cx))
            .map(|covered| covered.row);
        let note = self.editor.clone();
        let field = self.focused_input();
        let in_sight = field.as_ref().is_some_and(|field| {
            self.cx.update(|_, cx| {
                let Some(outer) = note.read(cx).last_bounds() else {
                    return false;
                };
                field.read(cx).last_bounds().is_some_and(|bounds| {
                    bounds.left() >= outer.left()
                        && bounds.right() <= outer.right()
                        && bounds.top() >= outer.top()
                        && bounds.bottom() <= outer.bottom()
                })
            })
        });
        let field = field.map(|field| text_and_selections(&field, &mut self.cx));
        let (contexts, clipboard) = self.cx.update(|window, cx| {
            let contexts = window.context_stack();
            let contexts = contexts.iter().map(|context| format!("{context:?}"));
            let words = contexts
                .flat_map(|context| context.split(' ').map(str::to_string).collect::<Vec<_>>());
            let clipboard = cx.read_from_clipboard().and_then(|item| item.text());
            (words.collect(), clipboard)
        });
        Seen {
            text,
            selections,
            scroll,
            clipboard,
            field,
            in_sight,
            contexts,
            covered,
        }
    }

    /// By its name on Linux and Windows. A Mac gets the key that does the same there.
    pub(super) fn one_key(&mut self, key: &'static str) {
        let is_mac = cfg!(target_os = "macos");
        let mut keystroke = Keystroke::parse(match key {
            "ctrl-y" if is_mac => "cmd-shift-z",
            "alt-b" if is_mac => "cmd-ctrl-b",
            _ => key,
        })
        .unwrap();
        if is_mac && keystroke.modifiers.control {
            keystroke.modifiers.control = key == "alt-b";
            keystroke.modifiers.platform = true;
        }
        self.cx
            .update(|window, cx| window.dispatch_keystroke(keystroke, cx));
    }

    fn select(&mut self, ranges: &[Range<usize>]) {
        self.editor.update_in(&mut self.cx, |editor, window, cx| {
            window.focus(&editor.focus_handle(cx), cx);
            let ranges = ranges
                .iter()
                .map(|range| MultiBufferOffset(range.start)..MultiBufferOffset(range.end));
            let effects = SelectionEffects::scroll(Autoscroll::center());
            editor.change_selections(effects, window, cx, |selections| {
                selections.select_ranges(ranges)
            });
        });
        self.pause(100);
    }

    /// The note as it was, for the next key.
    fn start_again(&mut self, note: &str, ranges: &[Range<usize>]) {
        self.editor.update_in(&mut self.cx, |editor, window, cx| {
            if editor.text(cx) != note {
                editor.set_text(note, window, cx);
            }
            editor.finalize_last_transaction(cx);
            cx.write_to_clipboard(ClipboardItem::new_string("pasted".into()));
        });
        self.select(ranges);
    }

    /// Fewer frames than a screen has, since there are many keys.
    pub(super) fn pause(&mut self, milliseconds: u64) {
        for _ in 0..milliseconds / 50 {
            self.frame();
            self.cx.executor().advance_clock(Duration::from_millis(50));
        }
        self.frame();
    }

    fn does(&mut self, action: impl Action) {
        self.cx.dispatch_action(action);
        self.pause(600);
    }

    fn click(&mut self, selector: &'static str) {
        self.frame();
        let at = self.cx.debug_bounds(selector).unwrap().center();
        self.cx.simulate_click(at, Default::default());
        self.pause(300);
    }
}

const PROSE: &str =
    "First line of words here.\nSecond line.\n\n- item one\n- item two\n- \n\nBefore the end.\n";

/// The same place in a note without all this, and in one of the app.
struct Pair {
    plain: TestAppContext,
    ours: TestAppContext,
    note: String,
    is_drawn: bool,
    is_waiting: bool,
}

impl Pair {
    fn new(
        plain: &TestAppContext,
        ours: &TestAppContext,
        is_drawn: bool,
        is_waiting: bool,
    ) -> Self {
        let mut pair = Self {
            plain: plain.clone(),
            ours: ours.clone(),
            note: format!("{PROSE}{}", many_lines()),
            is_drawn,
            is_waiting,
        };
        init(true, &mut pair.plain);
        init(false, &mut pair.ours);
        pair
    }

    async fn open(&mut self) -> [Desk; 2] {
        let mut plain = open(&self.note, &mut self.plain).await;
        let mut ours = open(&self.note, &mut self.ours).await;
        if self.is_waiting {
            write(&plain.editor, "word", "ward", &mut plain.cx);
            write(&ours.editor, "word", "ward", &mut ours.cx);
            ours.comes_in(&self.note.replace("word", "wort")).await;
            wait(SETTLED, &ours.cx);
            ours.frame();
            assert!(ours.cx.debug_bounds("suzuri-double-stroke").is_some());
        }
        if !self.is_drawn {
            ours.does(markdown_live_preview::ToggleLivePreview);
        }
        [plain, ours]
    }

    async fn compare(&mut self, places: &[Vec<Range<usize>>]) {
        let mut desks = self.open().await;
        let mut said = Vec::new();
        for place in places {
            for key in KEYS {
                let [plain, ours] = [0, 1].map(|index| {
                    let desk = &mut desks[index];
                    if self.is_waiting {
                        desk.select(place);
                    } else {
                        desk.start_again(&self.note, place);
                    }
                    if matches!(*key, "ctrl-z" | "ctrl-y") {
                        desk.one_key("a");
                    }
                    if *key == "ctrl-y" {
                        desk.one_key("ctrl-z");
                    }
                    let before = desk.look();
                    desk.one_key(key);
                    (before, desk.look())
                });
                // Our pages are turned by what shows of them, and the question takes a row. So the
                // cursor comes to another place.
                let is_same = if key.starts_with("page") && (self.is_drawn || self.is_waiting) {
                    let moves = |(before, after): &(Seen, Seen)| before != after;
                    !moves(&plain) || moves(&ours)
                } else {
                    let seen = |seen: &Seen| {
                        let Seen {
                            text,
                            selections,
                            clipboard,
                            field,
                            ..
                        } = seen.clone();
                        (text, selections, clipboard, field)
                    };
                    seen(&plain.1) == seen(&ours.1)
                };
                if !is_same {
                    said.push(format!(
                        "{key} at {place:?}: {:?}, not {:?}",
                        ours.1.selections, plain.1.selections
                    ));
                }
                if self.is_waiting && plain.0.text != plain.1.text {
                    for desk in &mut desks {
                        desk.cx.update(|window, _| window.remove_window());
                    }
                    desks = self.open().await;
                }
            }
        }
        assert!(said.is_empty(), "{said:#?}");
    }
}

fn many_lines() -> String {
    (10..70)
        .map(|number| format!("Line {number} says something.\n"))
        .collect()
}

async fn each_key_does_what_it_does_without_us(
    is_drawn: bool,
    plain: &mut TestAppContext,
    ours: &mut TestAppContext,
) {
    let mut pair = Pair::new(plain, ours, is_drawn, false);
    let item = pair.note.find("item two").unwrap();
    let middle = pair.note.find("Line 40").unwrap() + 3;
    let end = pair.note.len();
    pair.compare(&[
        vec![0..0],
        vec![6..32],
        vec![item..item],
        vec![item + 11..item + 11],
        vec![8..8, middle..middle],
        vec![end..end],
    ])
    .await;
}

#[gpui::test]
async fn each_key_writes_in_the_drawn_note(plain: &mut TestAppContext, ours: &mut TestAppContext) {
    each_key_does_what_it_does_without_us(true, plain, ours).await;
}

#[gpui::test]
async fn each_key_writes_in_the_source(plain: &mut TestAppContext, ours: &mut TestAppContext) {
    each_key_does_what_it_does_without_us(false, plain, ours).await;
}

/// The question is above the lines that these keys are pressed in.
#[gpui::test]
async fn each_key_writes_while_two_versions_wait(
    plain: &mut TestAppContext,
    ours: &mut TestAppContext,
) {
    for is_drawn in [false, true] {
        let mut pair = Pair::new(plain, ours, is_drawn, true);
        let middle = pair.note.find("Line 40").unwrap() + 3;
        let below = middle + 60;
        pair.compare(&[vec![middle..middle, below..below]]).await;
    }
}

const FIELDS: &str =
    "---\ntitle: Rods\n---\n\n- one\n  - two\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n\nAfter it.\n";

/// What a field in the note has no use for does not change the note behind it, where the cursor
/// is out of sight.
async fn keys_stay_in(enter: fn(&mut Desk), cx: &mut TestAppContext) {
    init(false, cx);
    let place = FIELDS.find("two").unwrap();
    let mut changed = Vec::new();
    for key in KEYS.iter().chain(LINE_KEYS) {
        let mut desk = open(FIELDS, cx).await;
        desk.select(&[place..place]);
        enter(&mut desk);
        let opened = desk.look().field.expect("open field").0;
        desk.one_key(key);
        let after = desk.look();
        // These keys edit the field itself. Only that part of the note may change.
        let expected = if matches!(*key, "backspace" | "ctrl-x" | "ctrl-v") {
            let field = after.field.expect("still editing").0;
            if opened == "1" {
                FIELDS.replace("| 1 |", &format!("| {} |", field.trim()))
            } else if field.trim().is_empty() {
                FIELDS.replace("title: Rods", "title:")
            } else {
                FIELDS.replace("Rods", field.trim())
            }
        } else {
            FIELDS.to_owned()
        };
        if after.text != expected {
            changed.push(*key);
        }
        desk.cx.update(|window, _| window.remove_window());
    }
    assert!(changed.is_empty(), "{changed:?}");
}

#[gpui::test]
async fn keys_stay_in_a_cell(cx: &mut TestAppContext) {
    keys_stay_in(|desk| desk.click("mdlp-cell-0-0"), cx).await;
}

fn property(desk: &mut Desk) {
    desk.click("mdlp-property-field-0");
}

/// Where `words` are, a little into them.
fn on_words(words: &str, desk: &mut Desk) -> gpui::Point<gpui::Pixels> {
    let top = desk.y_of(words);
    let left = desk.editor.read_with(&desk.cx, |editor, _| {
        editor.drawn_text().unwrap().text_left()
    });
    gpui::point(left + px(60.), top + px(8.))
}

/// The keys are pressed right after each way back to the text, before another frame is drawn.
#[gpui::test]
async fn the_note_has_its_keys_again(cx: &mut TestAppContext) {
    init(false, cx);
    let note = FIELDS.replace("  - two\n", "  - two\n  - three\n");
    let place = note.find("three").unwrap() + 3;
    let after_a_cell = |desk: &mut Desk| {
        let at = on_words("three", desk);
        desk.click("mdlp-cell-0-0");
        desk.cx.simulate_click(at, Default::default());
    };
    let after_the_line = |desk: &mut Desk| {
        desk.one_key("ctrl-p");
        assert!(desk.look().field.is_some());
        desk.one_key("escape");
    };
    let after_a_menu = |desk: &mut Desk| {
        let at = on_words("three", desk);
        let button = gpui::MouseButton::Right;
        desk.cx.simulate_mouse_down(at, button, Default::default());
        desk.cx.simulate_mouse_up(at, button, Default::default());
        desk.pause(300);
        let has_menu = |editor: &Editor, _: &gpui::App| editor.has_mouse_context_menu();
        assert!(desk.editor.read_with(&desk.cx, has_menu));
        desk.one_key("escape");
    };
    let in_a_second_pane = |desk: &mut Desk| {
        desk.does(workspace::SplitRight::default());
        let second = desk.workspace.read_with(&desk.cx, |workspace, cx| {
            workspace.active_item(cx)?.downcast::<Editor>()
        });
        let first = std::mem::replace(&mut desk.editor, second.unwrap());
        assert_ne!(first, desk.editor);
        desk.select(&[place..place]);
    };
    let ways: [&dyn Fn(&mut Desk); 4] = [
        &after_a_cell,
        &after_the_line,
        &after_a_menu,
        &in_a_second_pane,
    ];
    for (index, way) in ways.into_iter().enumerate() {
        for (key, item) in [
            ("alt-b", "\n  - **three**\n"),
            ("tab", "\n    - three\n"),
            ("shift-tab", "\n- three\n"),
            ("enter", ""),
        ] {
            let mut desk = open(&note, cx).await;
            desk.select(&[place..place]);
            way(&mut desk);
            desk.one_key(key);
            let text = desk.look().text;
            assert!(text.contains(item), "{index} {key} {text}");
            let lines = note.lines().count() + usize::from(key == "enter");
            assert_eq!(text.lines().count(), lines, "{index} {key} {text}");
            desk.cx.update(|window, _| window.remove_window());
        }
    }
}

#[gpui::test]
async fn keys_stay_in_a_property(cx: &mut TestAppContext) {
    keys_stay_in(property, cx).await;
}

#[gpui::test]
async fn tab_after_the_last_cell_and_undo_return_to_the_table(cx: &mut TestAppContext) {
    init(false, cx);
    let note = "Force $F = 6$ here.\n\n| x | y |\n| --- | --- |\n| 7 | 8 |\n\nEnd\n";
    let mut desk = open(note, cx).await;
    let six = note.find('6').expect("value");
    desk.select(&[six..six]);
    desk.click("mdlp-cell-0-0");
    desk.one_key("tab");
    assert_eq!(desk.look().field.expect("second cell").0, "8");
    desk.one_key("a");
    desk.one_key("tab");
    assert_eq!(desk.look().field.expect("first new cell").0, "");
    desk.one_key("ctrl-z");
    let after = desk.look();
    assert_eq!(after.text, note.replace(" 8 |", " 8a |"));
    assert_eq!(after.field.expect("previous cell").0, "8a");

    desk.one_key("tab");
    desk.pause(150);
    desk.one_key("9");
    desk.one_key("tab");
    desk.pause(150);
    desk.one_key("1");
    desk.one_key("0");
    desk.one_key("enter");
    desk.pause(150);
    desk.one_key("z");
    assert_eq!(
        desk.look().text,
        note.replace(" 8 |\n\n", " 8a |\n| 9 | 10 |\n\nz\n\n")
    );
}

#[gpui::test]
async fn shift_tab_goes_back_through_a_table(cx: &mut TestAppContext) {
    init(false, cx);
    let mut desk = open(FIELDS, cx).await;
    desk.click("mdlp-cell-0-0");
    let text = |desk: &mut Desk| desk.look().field.map(|(text, _)| text);
    let mut seen = vec![text(&mut desk)];
    for key in ["tab", "shift-tab", "shift-tab", "shift-tab", "shift-tab"] {
        desk.one_key(key);
        seen.push(text(&mut desk));
    }
    let seen = seen.iter().map(Option::as_deref).collect::<Vec<_>>();
    let cells = [
        Some("1"),
        Some("2"),
        Some("1"),
        Some("b"),
        Some("a"),
        Some("a"),
    ];
    assert_eq!(seen, cells);
    assert_eq!(desk.look().text, FIELDS);
}

#[gpui::test]
async fn tab_goes_past_a_place_without_a_cell(cx: &mut TestAppContext) {
    init(false, cx);
    let note = "| a | b |\n| --- | --- |\n| 1 |\n| 2 | 3 |\n\nAfter it.\n";
    let mut desk = open(note, cx).await;
    desk.click("mdlp-cell-0-0");
    for (key, cell) in [("tab", "2"), ("shift-tab", "1")] {
        desk.one_key(key);
        assert_eq!(desk.look().field.unwrap().0, cell);
    }
}

#[gpui::test]
async fn undo_in_a_field_keeps_what_the_note_has(cx: &mut TestAppContext) {
    init(false, cx);
    for (enter, is) in [
        ((|desk| desk.click("mdlp-cell-0-0")) as fn(&mut Desk), "1"),
        (property, "Rods"),
    ] {
        let mut desk = open(FIELDS, cx).await;
        enter(&mut desk);
        desk.one_key("a");
        for _ in 0..3 {
            desk.one_key("ctrl-z");
        }
        assert_eq!(desk.look().field.unwrap().0, is);
        desk.one_key("enter");
        assert_eq!(desk.look().text, FIELDS);
    }
}

#[gpui::test]
async fn undo_in_a_question_keeps_what_was_asked(cx: &mut TestAppContext) {
    init(false, cx);
    let mut desk = open(FIELDS, cx).await;
    let place = FIELDS.find("After").unwrap();
    desk.select(&[place..place]);
    desk.one_key("shift-f7");
    desk.pause(300);
    desk.cx.simulate_input("why");
    desk.one_key("enter");
    desk.pause(600);
    desk.one_key("shift-f7");
    desk.pause(600);
    assert_eq!(desk.look().field.unwrap().0, "why");
    desk.one_key("ctrl-z");
    assert_eq!(desk.look().field.unwrap().0, "why");
}

const NOTE: &str = r"---
title: Rods
---

# Rods

A rod is long.

$$
\begin{aligned}
q &= k T \\
  &= 4
\end{aligned}
$$

| a | b |
| --- | --- |
| 1 | 2 |

## Question 1

State the law.

### Answer

It is $q = k T$ of course.

### Step 1: The strain

Each part stretches alike:

$$
\varepsilon = \frac{u}{L}
$$

### Step 2: The force

The law gives it:

$$
N = E A \varepsilon
$$

";

/// Fails where other keys than those of `nothing` do nothing after `enter`.
async fn check(enter: fn(&mut Desk), nothing: &[&str], cx: &mut TestAppContext) {
    init(false, cx);
    let note = format!("{NOTE}{}", many_lines());
    let place = note.find("rod is").unwrap();
    let mut found = Vec::new();
    for key in KEYS {
        let mut desk = open(&note, cx).await;
        desk.select(&[place..place]);
        let before = desk.look();
        enter(&mut desk);
        let there = desk.look();
        assert_ne!(before, there);
        desk.one_key(key);
        if desk.look() == there {
            found.push(*key);
        }
        desk.cx.update(|window, _| window.remove_window());
    }
    assert_eq!(found, nothing);
}

/// Each way to be in a note, with the keys that have nothing to do there.
macro_rules! nothing_is_done_by {
    ($($(#[$why:meta])* $name:ident($enter:expr): [$($key:literal)*];)*) => {
        $($(#[$why])*
        #[gpui::test]
        async fn $name(cx: &mut TestAppContext) {
            check($enter, &[$($key),*], cx).await;
        })*
    };
}

fn covered(desk: &mut Desk) {
    desk.does(ToggleReadingMode);
    desk.one_key("f7");
    desk.pause(500);
}

nothing_is_done_by! {
    /// Nothing is written here, no row can be looked at, and the note is at its start.
    reading(|desk| desk.does(ToggleReadingMode)): [
        "tab" "shift-tab" "enter" "escape" "backspace" "delete" "left" "right" "up" "home"
        "pageup" "ctrl-home" "ctrl-z" "ctrl-y" "ctrl-c" "ctrl-x" "ctrl-v"
    ];
    covered_writing(|desk| desk.one_key("f7")): [];
    /// What shows of the note is less than a page. Down uncovers more, and Escape all.
    covered_reading(covered): [
        "tab" "shift-tab" "enter" "space" "backspace" "delete" "left" "right" "up" "home" "end"
        "pageup" "pagedown" "ctrl-home" "ctrl-end" "ctrl-z" "ctrl-y" "ctrl-c" "ctrl-x" "ctrl-v"
    ];
    /// Tab stays on the paper. The cursor is at the end of the line.
    a_worked_line(|desk| { covered(desk); desk.one_key("q"); }): [
        "tab" "shift-tab" "delete" "right" "end" "ctrl-y"
    ];
    a_worked_line_while_writing(|desk| {
        desk.one_key("f7");
        desk.pause(300);
        desk.one_key("q");
    }): ["tab" "shift-tab" "delete" "right" "end" "ctrl-y"];
    /// As in reading, but Tab lays the sheet again.
    a_lifted_sheet(|desk| {
        covered(desk);
        desk.one_key("q");
        desk.pause(300);
        desk.one_key("escape");
    }): [
        "shift-tab" "enter" "escape" "backspace" "delete" "left" "right" "up" "home" "pageup"
        "ctrl-home" "ctrl-z" "ctrl-y" "ctrl-c" "ctrl-x" "ctrl-v"
    ];
    /// Space, Backspace, Up and Tab are keys of the stand, which shows its steps by itself.
    the_stand(|desk| {
        desk.does(ToggleReadingMode);
        desk.one_key("f9");
        desk.pause(300);
    }): [
        "tab" "shift-tab" "enter" "space" "backspace" "delete" "left" "right" "up" "home"
        "pageup" "ctrl-home" "ctrl-z" "ctrl-y" "ctrl-c" "ctrl-x" "ctrl-v"
    ];
    /// Its one question fits the page. What Space and Tab do shows only over the note.
    an_exam(|desk| {
        desk.does(ToggleReadingMode);
        desk.does(suzuri_clock::AnExam);
        desk.one_key("enter");
        desk.pause(1000);
    }): [
        "tab" "shift-tab" "enter" "space" "escape" "backspace" "delete" "left" "right" "up"
        "down" "home" "end" "pageup" "pagedown" "ctrl-home" "ctrl-end" "ctrl-z" "ctrl-y"
        "ctrl-c" "ctrl-x" "ctrl-v"
    ];
    /// Tab and the arrows choose another sign, and there is one.
    a_question(|desk| {
        desk.does(ToggleReadingMode);
        desk.one_key("?");
        desk.pause(100);
        desk.one_key("b");
    }): ["tab" "shift-tab" "space" "left" "right" "ctrl-y" "ctrl-c"];
    /// One line of text, with the cursor at its end.
    a_question_for_later(|desk| {
        desk.one_key("shift-f7");
        desk.pause(300);
        desk.cx.simulate_input("why");
    }): [
        "delete" "right" "up" "down" "end" "pageup" "pagedown" "ctrl-home" "ctrl-end" "ctrl-y"
        "ctrl-f"
    ];
    /// Nothing is typed in it, and it has one row.
    the_line(|desk| {
        desk.one_key("ctrl-p");
        desk.pause(1000);
    }): [
        "tab" "shift-tab" "enter" "backspace" "delete" "left" "right" "up" "down" "home" "end"
        "pageup" "pagedown" "ctrl-home" "ctrl-end" "ctrl-z" "ctrl-y" "ctrl-a" "ctrl-f"
    ];
    /// The cursor is at the end of the only line, and nothing was typed yet.
    a_cell(|desk| desk.click("mdlp-cell-0-0")): [
        "delete" "end" "pagedown" "ctrl-end" "ctrl-z" "ctrl-y"
    ];
    a_property(property): ["delete" "right" "end" "ctrl-z" "ctrl-y"];
    /// Nothing was written yet.
    an_open_row(|desk| {
        let at = page(&desk.editor, &desk.cx).find("&= k").unwrap() + 4;
        desk.select(&[at..at]);
    }): ["ctrl-z" "ctrl-y"];
    /// As in reading, but Escape takes the paper away.
    a_step_under_paper(|desk| {
        desk.does(ToggleReadingMode);
        desk.does(suzuri_paper::CoverThisStep);
    }): [
        "tab" "shift-tab" "enter" "backspace" "delete" "left" "right" "up" "home" "pageup"
        "ctrl-home" "ctrl-z" "ctrl-y" "ctrl-c" "ctrl-x" "ctrl-v"
    ];
}

mod controls;
mod field_table;
mod fields;
mod taken_back;
