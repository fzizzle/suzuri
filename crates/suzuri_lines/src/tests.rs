use std::{path::Path, sync::Arc, time::Duration};

use editor::Editor;
use fs::FakeFs;
use gpui::{
    ClipboardItem, Entity, EntityInputHandler as _, Focusable as _, Modifiers, Pixels,
    TestAppContext, UpdateGlobal as _, VisualTestContext, point, px, size,
};
use language::{Language, LanguageConfig};
use markdown_live_preview::{
    Thing, ThingKind, bounds_of, covered_from, reading::ToggleReadingMode,
};
use project::Project;
use serde_json::json;
use settings::SettingsStore;
use util::path;
use workspace::{Item as _, MultiWorkspace};

use crate::{Lines, Paper, lines_of, typeset::Relation};

const NOTE: &str = r"# Pendulum

A bob hangs on a light rod.

$$
w = \sqrt{\frac{g}{L}}
$$

So the period follows.

$$
\begin{aligned}
T &= \frac{2 \pi}{w} \\
  &= 2 \pi \sqrt{\frac{L}{g}}
\end{aligned}
$$

It does not depend on the mass.
";

struct Desk<'a> {
    editor: Entity<Editor>,
    lines: Entity<Lines>,
    cx: &'a mut VisualTestContext,
}

impl<'a> Desk<'a> {
    /// A note in the writing view, with the cursor on its first paragraph.
    async fn open(cx: &'a mut TestAppContext, note: &str) -> Self {
        cx.update(|cx| {
            zlog::init_test();
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
            markdown_live_preview::init(cx);
            command_palette_hooks::init(cx);
            suzuri_asked::init(cx);
            crate::init(cx);
            SettingsStore::update_global(cx, |store, cx| {
                store.update_user_settings(cx, |settings| {
                    settings.workspace.autosave = Some(settings::AutosaveSetting::Off);
                });
            });
        });
        let file_system = FakeFs::new(cx.executor());
        file_system
            .insert_tree(path!("/notes"), json!({ "bob.md": note }))
            .await;
        let project = Project::test(file_system, [path!("/notes").as_ref()], cx).await;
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
        cx.update(|_, cx| {
            let bindings = settings::KeymapFile::load_asset_allow_partial_failure(
                settings::DEFAULT_KEYMAP_PATH,
                cx,
            )
            .expect("the default keymap");
            cx.bind_keys(bindings);
        });
        cx.simulate_resize(size(px(1100.), px(700.)));
        let workspace = root.read_with(cx, |root, _| root.workspace().clone());
        let item = workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.open_abs_path(
                    Path::new(path!("/notes/bob.md")).to_path_buf(),
                    workspace::OpenOptions::default(),
                    window,
                    cx,
                )
            })
            .await
            .expect("the note opens");
        let editor = item.downcast::<Editor>().expect("in an editor");
        let lines = editor
            .read_with(cx, |editor, _| lines_of(editor))
            .expect("a note has lines");
        let mut desk = Self { editor, lines, cx };
        desk.rest();
        desk.press("down down");
        desk
    }

    fn draw(&mut self) {
        self.cx.run_until_parked();
        self.cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            window.simulate_next_frame(cx);
        });
        self.cx.run_until_parked();
    }

    /// Until everything that moves has arrived.
    fn rest(&mut self) {
        for _ in 0..12 {
            self.draw();
            self.cx.executor().advance_clock(Duration::from_millis(50));
        }
        self.draw();
    }

    fn press(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.rest();
    }

    /// Letter by letter, as from a keyboard.
    fn type_line(&mut self, line: &str) {
        for sign in line.chars() {
            match sign {
                ' ' => self.cx.simulate_keystrokes("space"),
                sign => self.cx.simulate_input(&sign.to_string()),
            }
        }
        self.rest();
    }

    fn scroll_to(&mut self, row: f64) {
        self.editor.update_in(self.cx, |editor, window, cx| {
            editor.set_scroll_position(point(0., row), window, cx);
        });
        self.rest();
    }

    fn note(&mut self) -> String {
        self.editor.read_with(self.cx, |editor, cx| editor.text(cx))
    }

    fn typed(&mut self) -> Option<String> {
        self.lines
            .read_with(self.cx, |lines, _| lines.typed().map(str::to_string))
    }

    fn covered_row(&mut self) -> Option<u32> {
        self.editor
            .update(self.cx, |editor, cx| covered_from(editor, cx))
            .map(|covered| covered.row)
    }

    fn paper<R>(&mut self, read: impl FnOnce(&Paper) -> R) -> R {
        self.lines.read_with(self.cx, |lines, _| {
            read(lines.paper.as_ref().expect("a paper"))
        })
    }

    /// The middle of the sign the typed line is lined up by, and that of the worked one.
    fn relations(&mut self) -> (Pixels, Pixels) {
        let (drawn, formula) = self.paper(|paper| {
            let drawn = paper.drawn.clone().expect("a line is drawn");
            (drawn, paper.formula.clone())
        });
        let typed = drawn.relation.expect("the line has one");
        let relation = Relation::of(&formula.source, formula.row).expect("so has the formula");
        let formula = Thing {
            range: formula.range,
            kind: ThingKind::Formula,
        };
        let editor = self.editor.clone();
        let worked = self
            .cx
            .update(|_, cx| bounds_of(&editor, &formula, cx))
            .expect("the formula is out");
        (
            drawn.left + typed,
            worked.left() + worked.size.width * (relation.at_em / relation.width_em),
        )
    }
}

#[gpui::test]
async fn test_without_a_line_all_is_as_before(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    desk.press("f7");
    assert_eq!(desk.typed(), None);
    assert!(desk.cx.debug_bounds("suzuri-lines-paper").is_none());
    // A key that is no letter does in the note what it always did.
    desk.press("backspace");
    assert_ne!(desk.note(), NOTE);
    assert_eq!(desk.covered_row(), None);
    desk.press("ctrl-z");
    assert_eq!(desk.note(), NOTE);

    // Nor is a letter one of a line while text comes next.
    desk.press("f7 down");
    assert_eq!(desk.covered_row(), Some(8));
    desk.type_line("a");
    assert_eq!(desk.typed(), None);
    assert_ne!(desk.note(), NOTE);
}

#[gpui::test]
async fn test_no_key_reaches_the_note(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    for is_read in [false, true] {
        if is_read {
            desk.cx.dispatch_action(ToggleReadingMode);
            desk.rest();
        }
        desk.press("f7");
        assert!(desk.covered_row().is_some());
        desk.type_line("w = g");
        assert_eq!(desk.typed().as_deref(), Some("w = g"));
        for keys in [
            "backspace",
            "backspace backspace backspace backspace backspace backspace backspace",
            "a",
            "delete",
            "space",
            "shift-space",
            "tab",
            "shift-tab",
            "ctrl-a",
            "ctrl-x",
            "ctrl-v",
            "ctrl-z",
            "ctrl-z",
            "ctrl-z",
            "ctrl-shift-z",
            "ctrl-shift-k",
            "ctrl-backspace",
            "ctrl-delete",
            "ctrl-/",
            "ctrl-]",
            "ctrl-[",
            "alt-up",
            "alt-down",
            "ctrl-shift-d",
            "ctrl-enter",
            "ctrl-shift-enter",
            "shift-enter",
            "ctrl-b",
            "ctrl-i",
            "home",
            "end",
            "enter",
            "up",
            "down",
        ] {
            desk.cx
                .write_to_clipboard(ClipboardItem::new_string("a\nb".into()));
            desk.press(keys);
            assert_eq!(desk.note(), NOTE, "after {keys}, read: {is_read}");
        }
        assert!(desk.typed().is_some());

        // The keys go on to the line after a click on the page.
        let editor = desk.editor.clone();
        let bounds = desk
            .editor
            .read_with(desk.cx, |editor, _| editor.last_bounds().copied())
            .expect("the note is drawn");
        desk.cx
            .simulate_click(bounds.origin + point(px(200.), px(40.)), Modifiers::none());
        desk.rest();
        desk.cx.update(|window, cx| {
            assert!(editor.focus_handle(cx).is_focused(window));
        });
        let before = desk.typed();
        desk.press("backspace");
        desk.type_line("q");
        assert_eq!(desk.note(), NOTE);
        assert_ne!(desk.typed(), before);

        desk.press("escape");
        assert_eq!((desk.typed(), desk.covered_row()), (None, None));
        assert_eq!(desk.note(), NOTE);
        assert!(
            !desk
                .editor
                .read_with(desk.cx, |editor, cx| editor.is_dirty(cx))
        );
        desk.lines.update(desk.cx, |lines, _| lines.kept.clear());
        desk.press("ctrl-home down down");
    }
}

/// The letters come in the same frame as the first one, and from an input method.
#[gpui::test]
async fn test_quick_letters_and_composed_ones(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    desk.press("f7");
    desk.cx.simulate_input("w = sqrt(g/L)");
    assert_eq!(desk.typed().as_deref(), Some("w = sqrt(g/L)"));
    desk.press("escape");
    desk.lines.update(desk.cx, |lines, _| lines.kept.clear());

    desk.press("ctrl-home down down f7");
    let editor = desk.editor.clone();
    let lines = desk.lines.clone();
    let compose = |desk: &mut Desk, text: &str| {
        desk.cx.update(|window, cx| {
            let line = lines
                .update(cx, |lines, cx| lines.line_to_type_in(window, cx))
                .expect("a line begins");
            line.update(cx, |line, cx| {
                line.replace_and_mark_text_in_range(None, text, None, window, cx);
            });
        });
        desk.rest();
    };
    compose(&mut desk, "o");
    compose(&mut desk, "ω");
    assert_eq!(desk.typed().as_deref(), Some("ω"));
    // Space belongs to the input method now.
    desk.cx.simulate_keystrokes("space");
    assert_eq!(
        editor.read_with(desk.cx, |editor, cx| editor.text(cx)),
        NOTE
    );
}

#[gpui::test]
async fn test_equals_over_equals_and_a_page_at_rest(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    desk.cx.dispatch_action(ToggleReadingMode);
    desk.rest();
    desk.press("f7");
    let scroll = |desk: &mut Desk| {
        desk.editor
            .update(desk.cx, |editor, cx| editor.scroll_position(cx))
    };
    desk.type_line("w");
    let resting = scroll(&mut desk);
    desk.type_line(" = sqrt(g / L)");
    assert_eq!(scroll(&mut desk), resting);

    // Where the sign stands does not change when the worked line comes out.
    let before = desk.paper(|paper| {
        let drawn = paper.drawn.as_ref().expect("a line is drawn");
        drawn.left + drawn.relation.expect("it has an equals sign")
    });
    desk.press("enter");
    let (typed, worked) = desk.relations();
    assert!(
        (typed - worked).abs() < px(0.6),
        "{typed:?} over {worked:?}"
    );
    assert!(
        (typed - before).abs() < px(0.6),
        "{typed:?} after {before:?}"
    );

    // On through the text between to the first row of the derivation, and then to the second.
    desk.press("enter");
    assert_eq!(desk.typed().as_deref(), Some(""));
    desk.type_line("T = 2 pi / w");
    desk.press("enter");
    let (typed, worked) = desk.relations();
    assert!(
        (typed - worked).abs() < px(0.6),
        "{typed:?} over {worked:?}"
    );
    desk.press("enter");
    desk.type_line("T = 1");
    desk.press("enter");
    let (typed, worked) = desk.relations();
    assert!(
        (typed - worked).abs() < px(0.6),
        "{typed:?} over {worked:?}"
    );
    assert!(desk.covered_row().is_some(), "there is text after it");

    // Nothing is left to write a line for.
    desk.press("enter");
    assert_eq!((desk.typed(), desk.covered_row()), (None, None));
    assert_eq!(desk.note(), NOTE);
}

#[gpui::test]
async fn test_the_lines_stay_with_their_formulas(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    desk.cx.dispatch_action(ToggleReadingMode);
    desk.rest();
    desk.press("f7");
    let laid = desk.covered_row();
    desk.type_line("w = g");
    desk.press("escape");
    assert_eq!((desk.typed(), desk.covered_row()), (None, None));
    desk.press("tab");
    assert_eq!(desk.typed().as_deref(), Some("w = g"));
    assert_eq!(desk.covered_row(), laid);

    desk.press("down");
    assert!(desk.paper(|paper| paper.is_out));
    desk.press("down");
    assert_eq!(desk.typed().as_deref(), Some(""));
    desk.type_line("T");
    desk.press("up");
    assert_eq!(desk.typed().as_deref(), Some("T"), "only text was covered");
    desk.press("up");
    assert_eq!(desk.typed().as_deref(), Some("w = g"));
    assert_eq!(desk.covered_row(), laid);

    // Also after the last formula, where all of the note is out.
    desk.press("enter enter enter escape");
    let typed = desk.typed();
    desk.press("tab");
    assert_eq!(typed, None);
    assert!(desk.paper(|paper| paper.is_out));
    assert_eq!(desk.typed().as_deref(), Some("T"));
}

#[gpui::test]
async fn test_tab_is_the_editors_while_writing(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, "- Outer\n\nAfter it.\n").await;
    desk.press("ctrl-home end enter tab S u b");
    assert_eq!(desk.note(), "- Outer\n    - Sub\n\nAfter it.\n");
    desk.press("shift-tab");
    assert_eq!(desk.note(), "- Outer\n- Sub\n\nAfter it.\n");

    desk.press("ctrl-end up end tab x");
    assert_eq!(desk.note(), "- Outer\n- Sub\n\nAfter it.   x\n");
}

#[gpui::test]
async fn test_tab_does_not_lay_a_lifted_sheet_out_of_sight(cx: &mut TestAppContext) {
    let long = format!("{NOTE}{}", "\nAnd more is said after it.\n".repeat(60));
    let mut desk = Desk::open(cx, &long).await;
    desk.cx.dispatch_action(ToggleReadingMode);
    desk.rest();
    desk.press("f7");
    let laid = desk.covered_row();
    desk.type_line("w = g");
    desk.press("escape");

    // Read on, far from where the sheet was.
    desk.scroll_to(80.);
    desk.press("tab");
    assert_eq!((desk.typed(), desk.covered_row()), (None, None));

    // Back where it was, it comes again with its line.
    desk.scroll_to(0.);
    desk.press("tab");
    assert_eq!(desk.typed().as_deref(), Some("w = g"));
    assert_eq!(desk.covered_row(), laid);
}

#[gpui::test]
async fn test_a_long_line_stays_on_the_paper(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    desk.cx.simulate_resize(size(px(420.), px(500.)));
    desk.rest();
    desk.press("f7");
    for line in [
        "w = 1/2 rho v^2 + 1/2 rho v^2 + 1/2 rho v^2 + 1/2 rho v^2 + m g h",
        " and that is all there is to say about this pendulum",
    ] {
        desk.type_line(line);
        let paper = desk
            .cx
            .debug_bounds("suzuri-lines-paper")
            .expect("the paper is drawn");
        let (left, right) = desk.paper(|paper| {
            let drawn = paper.drawn.as_ref().expect("a line is drawn");
            (drawn.left, drawn.left + drawn.width)
        });
        assert!(paper.left() <= left && right <= paper.right(), "{line}");
    }
    assert!(desk.paper(|paper| paper.typeset.is_none()));

    let paper = desk
        .cx
        .debug_bounds("suzuri-lines-paper")
        .expect("the paper is drawn");
    desk.cx
        .simulate_click(paper.origin + point(px(2.), px(40.)), Modifiers::none());
    desk.type_line("q");
    assert!(desk.typed().is_some_and(|typed| typed.starts_with("qw")));
}

/// The page goes up with the paper, and comes back when it was turned away from the line.
#[gpui::test]
async fn test_there_is_room_for_the_line(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    desk.cx.dispatch_action(ToggleReadingMode);
    desk.cx.simulate_resize(size(px(420.), px(300.)));
    desk.rest();
    desk.press("f7");
    let has_room =
        |desk: &mut Desk| desk.paper(|paper| paper.edge.is_some_and(|edge| edge.has_room));
    for keys in ["w", "enter", "enter", "T", "enter", "enter", "T", "enter"] {
        desk.press(keys);
        assert!(has_room(&mut desk), "after {keys}");
    }
    let scrolled = desk
        .editor
        .clone()
        .update_in(desk.cx, |editor, window, cx| {
            let scrolled = editor.scroll_position(cx);
            editor.set_scroll_position(point(0., 0.), window, cx);
            scrolled
        });
    assert!(scrolled.y > 0.);
    desk.rest();
    assert!(!has_room(&mut desk));
    desk.press("a");
    assert!(has_room(&mut desk));
}

#[gpui::test]
async fn undo_on_the_next_formula_stays_with_that_formula(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    desk.press("f7");
    desk.type_line("w = g");
    assert_eq!(desk.typed().as_deref(), Some("w = g"));
    desk.press("enter");
    desk.press("enter");
    assert_eq!(desk.typed().as_deref(), Some(""));
    let (undo, redo) = if cfg!(target_os = "macos") {
        ("cmd-z", "cmd-shift-z")
    } else {
        ("ctrl-z", "ctrl-shift-z")
    };
    desk.press(undo);
    assert_eq!(desk.typed().as_deref(), Some(""));
    desk.type_line("T");
    desk.press("enter");
    desk.press("enter");
    desk.press(undo);
    assert_eq!(desk.typed().as_deref(), Some(""));
    desk.type_line("r");
    desk.press("up");
    assert_eq!(desk.typed().as_deref(), Some("T"));
    desk.press(undo);
    assert_eq!(desk.typed().as_deref(), Some(""));
    desk.press("enter");
    desk.press("enter");
    assert_eq!(desk.typed().as_deref(), Some("r"));
    desk.press("up");
    desk.press(redo);
    assert_eq!(desk.typed().as_deref(), Some("T"));
}

#[gpui::test]
async fn study_keys_type_on_the_paper_in_reading(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    desk.cx.dispatch_action(ToggleReadingMode);
    desk.rest();
    desk.press("f7");
    desk.press("x");
    assert_eq!(desk.typed().as_deref(), Some("x"));
    let mut expected = String::from("x");
    for path in [
        "keymaps/default-linux.json",
        "keymaps/default-windows.json",
        "keymaps/default-macos.json",
    ] {
        desk.cx.update(|_, cx| {
            let keys = settings::KeymapFile::load_asset_allow_partial_failure(path, cx)
                .expect("the shipped keymap");
            cx.clear_key_bindings();
            cx.bind_keys(keys);
        });
        desk.press("? a shift-a space b + = /");
        expected.push_str("?aA b+=/");
        assert_eq!(desk.typed(), Some(expected.clone()), "{path}");
        assert!(desk.cx.debug_bounds("asked-question").is_none());
    }
}

#[gpui::test]
async fn closing_the_note_keeps_the_attempt(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    desk.press("f7");
    desk.press("a b");
    for is_read in [false, true] {
        if is_read {
            desk.cx.dispatch_action(ToggleReadingMode);
            desk.rest();
        }
        for system in ["linux", "windows", "macos"] {
            desk.cx.update(|_, cx| {
                let path = format!("keymaps/default-{system}.json");
                let keys = settings::KeymapFile::load_asset_allow_partial_failure(&path, cx)
                    .expect("the shipped keys");
                cx.clear_key_bindings();
                cx.bind_keys(keys);
            });
            // Closing the note would throw the attempt away.
            let close = if system == "macos" { "cmd-w" } else { "ctrl-w" };
            let place = format!("{system}, read: {is_read}");
            desk.press(close);
            assert_eq!(desk.typed().as_deref(), Some("ab"), "{place}");
            desk.press("c");
            assert_eq!(desk.typed().as_deref(), Some("abc"), "{place}");
            desk.press("backspace");
        }
    }
}

/// What was typed on the paper is there again, so going somewhere else loses nothing.
#[gpui::test]
async fn a_worked_line_lets_the_page_be_written(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let read = if cfg!(target_os = "macos") {
        "cmd-e"
    } else {
        "ctrl-e"
    };
    desk.press("f7");
    desk.type_line("w = g");
    let editor = desk.editor.clone();
    let is_reading = |desk: &Desk| {
        editor.read_with(desk.cx, |editor, _| {
            markdown_live_preview::reading::is_reading(editor)
        })
    };
    for is_read in [true, false] {
        desk.press(read);
        assert_eq!(is_reading(&desk), is_read);
        assert_eq!(desk.typed().as_deref(), Some("w = g"));
    }
}

/// A long session goes past hundreds of rows. Only those where something was typed need a line.
#[gpui::test]
async fn a_row_without_an_attempt_keeps_no_line(cx: &mut TestAppContext) {
    let formulas = (0..40).map(|at| format!("$$\nx_{{{at}}} = {at}\n$$\n\nAnd on.\n\n"));
    let note = format!(
        "# Rows\n\nThe first line.\n\n{}",
        formulas.collect::<String>()
    );
    let mut desk = Desk::open(cx, &note).await;
    desk.press("f7");
    desk.type_line("a");
    for _ in 0..30 {
        desk.press("enter");
    }
    assert_eq!(desk.typed().as_deref(), Some(""));
    let kept = desk.lines.read_with(desk.cx, |lines, _| lines.kept.len());
    assert!(kept <= 2, "{kept} lines are kept");
    let far = desk.typed();
    for _ in 0..60 {
        desk.press("up");
    }
    assert_eq!(
        (far.as_deref(), desk.typed().as_deref()),
        (Some(""), Some("a"))
    );
}
