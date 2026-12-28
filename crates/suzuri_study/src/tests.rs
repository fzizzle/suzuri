mod carried;
mod colours;
mod elsewhere;
mod held;
mod leans;
mod names;
mod reason;
mod row;
mod struck;
mod unknown;
mod ways;

use std::{path::Path, sync::Arc, time::Duration};

use editor::Editor;
use fs::{FakeFs, Fs as _};
use gpui::{
    Bounds, Entity, Hsla, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton, Pixels,
    Point, TestAppContext, UpdateGlobal as _, VisualTestContext, point, px, size,
};
use language::{Language, LanguageConfig};
use markdown_live_preview::{
    figures_on_page, formulas_on_page, hide_on_page, lay_sheet, lift_sheet, page_in_sight,
    reading::ToggleReadingMode, text_on_page, tinted_boxes,
};
use multi_buffer::MultiBufferOffset;
use project::Project;
use serde_json::json;
use settings::SettingsStore;
use theme::ActiveTheme as _;
use util::path;
use workspace::MultiWorkspace;

use crate::{
    look::{self, NoteStudy, StudyAddon},
    moves::{Colors, Mark, Plan, Side, Stroke, Tie},
    names::Words,
};

const NOTE: &str = r"# Plates

The first line.

$$
\begin{aligned}
u + a &= b \\
u &= b - a \\
u c &= (b - a) c
\end{aligned}
$$

Take $a$ across. Then multiply by $c$.
";

const STUDY: &str = r#"{"study": 1, "rows": [
    {"row": "\\begin{aligned} @1{u} + @2{a} &= @3{b}"},
    {"row": "@1{u} &= @3{b} - @2{a}", "why": "Take $a$ across.", "under": 2},
    {"row": "@1{u} @4{c} &= (@3{b} - @2{a}) @4{c} \\end{aligned}", "why": "Then multiply by $c$.", "under": 3}
]}"#;

/// Enough more of the note that there is a page to turn to.
fn long(note: &str) -> String {
    let mut note = note.to_string();
    for line in 0..60 {
        note.push_str(&format!("\nLine {line} of what follows.\n"));
    }
    note
}

#[derive(Clone, Copy)]
enum Keeping {
    Exam,
    Covers,
}

/// What live preview is told of covers that lie on a note.
struct CoversLaid;

impl markdown_live_preview::PageLayer for CoversLaid {
    fn draw(
        &self,
        _: &editor::TextOverlayContext,
        _: &Entity<Editor>,
        _: &mut gpui::Window,
        _: &mut gpui::App,
    ) -> markdown_live_preview::LayerElements {
        Default::default()
    }

    fn keeps_from_view(&self, _: &Editor) -> bool {
        true
    }

    fn dismiss(&self, _: &mut gpui::Window, _: &mut gpui::App) -> bool {
        false
    }
}

struct Desk<'a> {
    editor: Entity<Editor>,
    pointings: u32,
    file_system: Arc<FakeFs>,
    cx: &'a mut VisualTestContext,
}

impl<'a> Desk<'a> {
    /// A note that is being read, with its second file if there is one.
    async fn open(cx: &'a mut TestAppContext, note: &str, study: Option<&str>) -> Self {
        cx.update(|cx| {
            zlog::init_test();
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            command_palette_hooks::init(cx);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
            markdown_live_preview::init(cx);
            crate::init(cx);
            SettingsStore::update_global(cx, |store, cx| {
                store.update_user_settings(cx, |settings| {
                    settings.workspace.autosave = Some(settings::AutosaveSetting::Off);
                });
            });
        });
        let file_system = FakeFs::new(cx.executor());
        let mut files = json!({ "rod.md": note });
        if let Some(study) = study {
            files["rod.study"] = json!(study);
        }
        file_system.insert_tree(path!("/notes"), files).await;
        let project = Project::test(file_system.clone(), [path!("/notes").as_ref()], cx).await;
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
                    Path::new(path!("/notes/rod.md")).to_path_buf(),
                    workspace::OpenOptions::default(),
                    window,
                    cx,
                )
            })
            .await
            .expect("the note opens");
        let editor = item.downcast::<Editor>().expect("in an editor");
        let mut desk = Self {
            editor,
            pointings: 0,
            file_system,
            cx,
        };
        desk.draw();
        desk.cx.dispatch_action(ToggleReadingMode);
        desk.draw();
        desk.draw();
        desk
    }

    /// Keeps a part of the note from the reader, out of sight at its end, as an exam does it, or
    /// as the covers of a sheet do.
    fn keep_from_view(&mut self, by: Keeping) {
        let editor = self.editor.clone();
        self.cx.update(|window, cx| {
            editor.update(cx, |editor, cx| match by {
                Keeping::Exam => {
                    let snapshot = editor.buffer().read(cx).snapshot(cx);
                    let text = snapshot.text();
                    let last = text.trim_end().rfind('\n').expect("more than a line") + 1;
                    let last = snapshot.anchor_before(MultiBufferOffset(last))
                        ..snapshot.anchor_after(MultiBufferOffset(text.len()));
                    hide_on_page(editor, vec![last], window, cx);
                }
                Keeping::Covers => {
                    let owner = markdown_live_preview::LayerOwner::Paper;
                    let layer = std::rc::Rc::new(CoversLaid);
                    markdown_live_preview::set_page_layer(editor, owner, Some(layer), cx);
                }
            })
        });
        self.draw();
        self.draw();
    }

    /// Whether derivations are set like a page of a book.
    fn set_like_a_book(&mut self, is_book: bool) {
        self.cx.update(|_, cx| {
            SettingsStore::update_global(cx, |store, cx| {
                store.update_user_settings(cx, |settings| {
                    let page = settings.markdown_live_preview.get_or_insert_default();
                    page.reading.get_or_insert_default().set_like_a_book = Some(is_book);
                });
            });
        });
        self.draw();
        self.draw();
    }

    fn draw(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
                window.simulate_next_frame(cx);
            });
        }
        self.cx.run_until_parked();
    }

    fn wait(&mut self, milliseconds: u64) {
        self.cx
            .executor()
            .advance_clock(Duration::from_millis(milliseconds));
        self.draw();
    }

    fn down(&mut self, key: &'static str, is_held: bool) {
        self.cx.simulate_event(KeyDownEvent {
            keystroke: Keystroke::parse(key).expect("a key"),
            is_held,
            prefer_character_input: false,
        });
        self.draw();
    }

    fn up(&mut self, key: &'static str) {
        self.cx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse(key).expect("a key"),
        });
        self.draw();
    }

    fn press(&mut self, key: &'static str) {
        self.down(key, false);
        self.up(key);
    }

    /// Space down for long enough, and the move done.
    fn look(&mut self) {
        self.down("space", false);
        self.wait(200);
        self.wait(3000);
    }

    fn note(&mut self) -> Entity<NoteStudy> {
        self.cx.read(|cx| {
            let addon = self.editor.read(cx).addon::<StudyAddon>();
            addon.expect("the note is studied").note.clone()
        })
    }

    fn step(&mut self) -> Option<usize> {
        let note = self.note();
        self.cx.read(|cx| note.read(cx).open_step())
    }

    fn drawn(&mut self) -> Vec<Stroke> {
        let note = self.note();
        self.cx.read(|cx| note.read(cx).drawn.clone())
    }

    fn scrolled(&mut self) -> f64 {
        let editor = self.editor.clone();
        self.cx.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.snapshot(window, cx).scroll_position().y
            })
        })
    }

    /// The boxes of the rows of the first formula, as they are on the page.
    fn rows(&mut self) -> Vec<Bounds<Pixels>> {
        let editor = self.editor.clone();
        self.cx.update(|_, cx| {
            let formula = formulas_on_page(&editor, cx).remove(0);
            let em = formula.picture.size.width / formula.width_em;
            formula
                .rows
                .iter()
                .map(|row| {
                    let picture = formula.picture;
                    Bounds::from_corners(
                        point(picture.left(), picture.top() + em * row.top_em),
                        point(picture.right(), picture.top() + em * row.bottom_em),
                    )
                })
                .collect()
        })
    }

    fn point_at(&mut self, row: usize) {
        // Never twice in the same spot, which would not count as having moved.
        self.pointings += 1;
        let at = self.rows()[row].center() + point(px((self.pointings % 7) as f32), px(0.));
        self.cx.simulate_mouse_move(at, None, Modifiers::none());
        self.draw();
    }

    fn click(&mut self, x: Pixels, y: Pixels) {
        let at = point(x, y);
        self.cx
            .simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        self.cx
            .simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        self.draw();
    }

    /// Moves 3 by 3 pixels with the button down, which is not a click.
    fn drag(&mut self, x: Pixels, y: Pixels) {
        let (at, none) = (point(x, y), Modifiers::none());
        self.cx.simulate_mouse_down(at, MouseButton::Left, none);
        let to = at + point(px(3.), px(3.));
        self.cx.simulate_mouse_up(to, MouseButton::Left, none);
        self.draw();
    }

    /// How far from its own place each picture is drawn, and in what colour.
    fn signs(&mut self) -> Vec<(Point<f32>, Hsla)> {
        self.drawn()
            .into_iter()
            .filter_map(|stroke| match stroke {
                Stroke::Sign { offset, color, .. } => Some((offset, color)),
                _ => None,
            })
            .collect()
    }

    fn lit_color(&mut self) -> Hsla {
        self.cx.read(|cx| cx.theme().colors().text_accent)
    }

    /// Whether anything is painted over this box.
    fn is_painted_over(&mut self, row: Bounds<Pixels>) -> bool {
        let scale = self.cx.update(|window, _| window.scale_factor());
        let inside = row.map(|value| value.as_f32() * scale).dilate(-2.);
        self.drawn().iter().any(|stroke| match stroke {
            Stroke::Fill { bounds, color, .. } => color.a > 0. && bounds.intersects(&inside),
            Stroke::Sign { sprite, offset, .. } => {
                Bounds::new(sprite.place.origin + *offset, sprite.place.size).intersects(&inside)
            }
            Stroke::Line { .. } => false,
        })
    }
}

#[gpui::test]
async fn a_tap_turns_the_page_and_a_held_key_opens_the_look(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &long(NOTE), Some(STUDY)).await;
    desk.down("space", false);
    desk.wait(150);
    assert_eq!((desk.scrolled(), desk.step()), (0., None));
    desk.up("space");
    // The page comes to rest.
    desk.wait(1000);
    let turned = desk.scrolled();
    assert!(turned > 0., "a tap turns the page");
    assert_eq!(desk.step(), None);

    desk.press("shift-space");
    desk.wait(1000);
    assert_eq!(desk.scrolled(), 0.);
    desk.down("space", false);
    desk.wait(200);
    assert!(desk.step().is_some(), "held long enough");
    for _ in 0..3 {
        desk.down("space", true);
        desk.wait(30);
    }
    desk.wait(600);
    assert!(
        desk.drawn()
            .iter()
            .any(|s| matches!(s, Stroke::Sign { .. }))
    );
    desk.up("space");
    desk.wait(200);
    assert_eq!((desk.scrolled(), desk.step()), (0., None));
}

#[gpui::test]
async fn a_note_without_a_second_file_turns_at_once(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &long(NOTE), None).await;
    desk.down("space", false);
    assert!(desk.scrolled() > 0.);
    let note = desk.note();
    assert!(desk.cx.read(|cx| note.read(cx).study.is_none()));
}

#[gpui::test]
async fn a_row_that_was_changed_stays_quiet(cx: &mut TestAppContext) {
    let note = NOTE.replace("u &= b - a", "u &= b - 2a");
    let mut desk = Desk::open(cx, &long(&note), Some(STUDY)).await;
    desk.down("space", false);
    assert!(desk.scrolled() > 0.);
}

#[gpui::test]
async fn the_last_picture_of_a_move_is_the_row_and_nothing_is_left_behind(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE, Some(STUDY)).await;
    desk.point_at(1);
    let target = desk.rows()[1];
    desk.down("space", false);
    desk.wait(200);
    desk.wait(1000);
    assert_eq!(desk.step(), Some(0));
    assert!(desk.signs().iter().any(|sign| sign.0 != point(0., 0.)));
    desk.wait(2000);
    // The shapes stand where the page draws them, and what moved stays lit.
    let landed = desk.signs();
    assert!(landed.iter().all(|sign| sign.0 == point(0., 0.)));
    let lit = desk.lit_color();
    assert!(landed.iter().any(|sign| sign.1 == lit));
    assert!(landed.iter().any(|sign| sign.1 != lit));
    assert!(desk.is_painted_over(target));

    desk.up("space");
    desk.wait(200);
    assert!(desk.drawn().is_empty());
    let note = desk.note();
    desk.cx.read(|cx| {
        let note = note.read(cx);
        assert!(!note.dropped.is_empty(), "the pictures are thrown away");
        assert!(note.holds_nothing());
    });
}

#[gpui::test]
async fn the_look_is_of_the_row_at_the_pointer_or_in_the_middle(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE, Some(STUDY)).await;
    // Nothing is known of the first row, and the key does not go on to the next one.
    for (row, step) in [(2, Some(1)), (1, Some(0)), (0, None)] {
        desk.point_at(row);
        desk.look();
        assert_eq!(desk.step(), step, "the pointer is on row {row}");
        desk.up("space");
        desk.wait(200);
    }
    assert_eq!(desk.unknown_held(), 1);
    // The pointer has not moved since, so the middle of the page counts. Both rows are above it.
    desk.look();
    assert_eq!(desk.step(), Some(1));
}

#[gpui::test]
async fn enter_keeps_the_look_until_space_escape_or_a_click(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &long(NOTE), Some(STUDY)).await;
    desk.point_at(1);
    let row = desk.rows()[1].center();
    for send_away in ["space", "escape", "click"] {
        desk.look();
        desk.press("enter");
        desk.up("space");
        desk.wait(1000);
        assert_eq!(desk.step(), Some(0), "it stays");
        desk.click(row.x, row.y);
        desk.wait(200);
        assert_eq!(desk.step(), Some(0), "a click on the row is not outside");
        match send_away {
            "click" => desk.click(px(20.), px(600.)),
            key => desk.press(key),
        }
        desk.wait(200);
        assert_eq!((desk.step(), desk.scrolled()), (None, 0.), "{send_away}");
        desk.point_at(1);
    }
}

#[gpui::test]
async fn after_escape_the_key_that_is_down_does_nothing_more(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &long(NOTE), Some(STUDY)).await;
    // Also before the look has opened.
    for waited in [50, 400] {
        desk.down("space", false);
        desk.wait(waited);
        desk.press("escape");
        desk.wait(300);
        desk.down("space", true);
        desk.wait(300);
        assert_eq!((desk.step(), desk.scrolled()), (None, 0.));
        desk.up("space");
        assert_eq!(desk.scrolled(), 0.);
    }
}

#[gpui::test]
async fn tab_goes_to_the_next_row_and_the_page_stays(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &long(NOTE), Some(STUDY)).await;
    desk.point_at(1);
    desk.look();
    assert_eq!(desk.step(), Some(0));
    desk.press("tab");
    desk.wait(1000);
    assert_eq!((desk.step(), desk.scrolled()), (Some(1), 0.));
    let note = desk.note();
    assert!(desk.cx.read(|cx| !note.read(cx).dropped.is_empty()));
    // There is none after the last.
    desk.press("tab");
    desk.wait(1000);
    assert_eq!(desk.step(), Some(1));
}

#[gpui::test]
async fn space_again_while_the_look_fades_goes_on_from_there(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &long(NOTE), Some(STUDY)).await;
    desk.point_at(1);
    desk.look();
    desk.up("space");
    desk.wait(75);
    let note = desk.note();
    let presence = |desk: &mut Desk| {
        desk.cx
            .read(|cx| note.read(cx).presence(cx.background_executor().now()))
    };
    let left = presence(&mut desk).expect("it is fading");
    assert!(left > 0.2 && left < 0.8, "{left}");
    desk.down("space", false);
    assert_eq!(presence(&mut desk), Some(left), "no jump");
    desk.wait(400);
    assert_eq!(presence(&mut desk), Some(1.));
    // The move is not played again.
    let landed = desk.signs();
    assert!(landed.iter().all(|sign| sign.0 == point(0., 0.)));
}

#[gpui::test]
async fn the_look_ends_with_the_window_an_edit_and_reading(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &long(NOTE), Some(STUDY)).await;
    desk.point_at(1);

    desk.look();
    desk.cx.deactivate_window();
    desk.wait(200);
    assert_eq!(desk.step(), None, "the window lost the keys");
    desk.cx.update(|window, _| window.activate_window());
    desk.draw();

    desk.point_at(1);
    desk.look();
    assert_eq!(desk.step(), Some(0), "and nothing hangs");
    let editor = desk.editor.clone();
    desk.cx.update(|_, cx| {
        editor.update(cx, |editor, cx| {
            editor.buffer().update(cx, |buffer, cx| {
                buffer.edit(
                    [(MultiBufferOffset(0)..MultiBufferOffset(0), "> ")],
                    None,
                    cx,
                )
            })
        })
    });
    desk.draw();
    assert_eq!(desk.step(), None, "the note was edited");
    desk.up("space");
    desk.wait(600);

    desk.point_at(1);
    desk.look();
    assert_eq!(desk.step(), Some(0), "the second file was read again");
    desk.cx.dispatch_action(ToggleReadingMode);
    desk.draw();
    assert_eq!(desk.step(), None, "the note is written again");
    assert_eq!(desk.scrolled(), 0.);
}

#[gpui::test]
async fn a_change_of_the_second_file_is_read(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &long(NOTE), Some("{}")).await;
    desk.file_system
        .atomic_write(path!("/notes/rod.study").into(), STUDY.to_string())
        .await
        .expect("written");
    desk.wait(300);
    desk.point_at(1);
    desk.look();
    assert_eq!(desk.step(), Some(0));
}

#[gpui::test]
async fn with_less_motion_nothing_travels(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE, Some(STUDY)).await;
    desk.cx.update(|_, cx| cx.set_reduce_motion(true));
    desk.point_at(1);
    desk.down("space", false);
    desk.wait(200);
    let mut places = Vec::new();
    for _ in 0..24 {
        desk.wait(50);
        for stroke in desk.drawn() {
            if let Stroke::Sign { offset, scale, .. } = stroke {
                assert_eq!(scale, 1.);
                if !places.contains(&offset) {
                    places.push(offset);
                }
            }
        }
    }
    // Where the row above stands, and where this row stands: nothing in between.
    assert_eq!(places.len(), 2, "{places:?}");
}

/// Rows that stand close, with a tall piece that has to get past a small one.
#[test]
fn a_piece_that_crosses_over_goes_through_nothing_that_stands() {
    let source = r"\begin{aligned} u + \frac{v}{2} &= w \\ u &= w - \frac{v}{2} \end{aligned}";
    let marks = ["u", "w", r"\frac{v}{2}"]
        .iter()
        .flat_map(|piece| {
            source.match_indices(piece).map(|(start, _)| Mark {
                tie: Tie::Name((*piece).into()),
                range: start..start + piece.len(),
                entry: None,
            })
        })
        .collect();
    let cut = Arc::new(look::cut(source, false, marks).expect("the formula is cut"));
    let em = px(20.);
    let picture = Bounds::new(
        point(px(0.), px(0.)),
        size(
            em * cut.pieces.width_em,
            em * (cut.pieces.height_em + cut.pieces.depth_em),
        ),
    );
    let side = |row: usize| {
        let place = cut.pieces.rows[row];
        let bounds = Bounds::from_corners(
            point(picture.left(), em * place.top_em),
            point(picture.right(), em * place.bottom_em),
        );
        Side::new(cut.clone(), picture, bounds, row, 2.)
    };
    let plan = Plan::new(
        &side(0),
        &side(1),
        false,
        false,
        false,
        2.,
        f32::MIN..f32::MAX,
    );
    let color = gpui::black();
    let colors = Colors {
        ink: color,
        lit: color,
        above_paper: color,
        target_paper: color,
    };
    // Where each picture is, inside the margin it has around its signs.
    let boxes = |t: f32| {
        plan.strokes(t, false, colors)
            .into_iter()
            .filter_map(|stroke| match stroke {
                Stroke::Sign { sprite, offset, .. } => Some((
                    sprite.name.clone(),
                    offset,
                    Bounds::new(sprite.place.origin + offset, sprite.place.size).dilate(-1.5),
                )),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    // While the pieces travel, from the equals sign gone to before the rest comes.
    let (first, last) = (boxes(890.), boxes(1200.));
    let standing = first
        .iter()
        .filter(|(name, offset, _)| {
            last.iter()
                .any(|(other, there, _)| other == name && there == offset)
        })
        .collect::<Vec<_>>();
    let mut travelled = 0;
    for step in 0..56 {
        for (name, offset, moving) in boxes(880. + step as f32 * 10.) {
            if standing
                .iter()
                .any(|(other, there, _)| *other == name && *there == offset)
            {
                continue;
            }
            travelled += 1;
            for (other, _, still) in &standing {
                assert!(
                    !moving.intersects(still),
                    "at {step}: {name} at {moving:?} goes through {other} at {still:?}"
                );
            }
        }
    }
    assert!(!standing.is_empty() && travelled > 0);
}

#[gpui::test]
async fn multiplying_through_lights_only_the_factor(cx: &mut TestAppContext) {
    let note = r"$$
\begin{aligned}
\frac{1}{k} T &= \frac{F}{A} \\
T &= \frac{F}{A} k
\end{aligned}
$$

Multiply by the stiffness.
";
    // The quotient also has a name for the following step.
    let study = r#"{"study":1,"rows":[
        {"row":"\\begin{aligned} @k{\\frac{1}{k}} @t{T} &= @stress{\\frac{F}{A}}"},
        {"row":"@t{T} &= @load{@stress{\\frac{F}{A}}} @k{@factor{k}} \\end{aligned}", "why":"Multiply by the stiffness.", "under":2}
    ]}"#;
    let mut desk = Desk::open(cx, note, Some(study)).await;
    desk.point_at(1);
    desk.look();
    assert_eq!(desk.step(), Some(0));
    let lit = desk.lit_color();
    let places = desk
        .drawn()
        .into_iter()
        .filter_map(|stroke| match stroke {
            Stroke::Sign { sprite, color, .. } if color == lit => Some(sprite.place),
            _ => None,
        })
        .collect::<Vec<_>>();
    let em = desk.cx.update(|window, cx| {
        let formula = formulas_on_page(&desk.editor, cx).remove(0);
        (formula.picture.size.width / formula.width_em).as_f32() * window.scale_factor()
    });
    assert_eq!(places.len(), 2, "{places:?}");
    assert!(
        places
            .iter()
            .all(|place| place.size.width < em * 1.1 && place.size.height < em * 1.25),
        "{places:?} at {em}"
    );
}

#[test]
fn only_what_moved_or_came_new_stays_lit() {
    let source = r"\begin{aligned} a + b &= c \\ a &= c - b + d \end{aligned}";
    // The sign `piece` where it stands in `words`.
    let mark = |tie: Tie, words: &str, piece: &str| {
        let start = source.find(words).zip(words.find(piece));
        let start = start
            .map(|(at, within)| at + within)
            .expect("in the formula");
        Mark {
            tie,
            range: start..start + piece.len(),
            entry: None,
        }
    };
    let name = |name: &str| Tie::Name(name.into());
    // `a` is carried along, `b` crosses over, `d` is new, and `+` says nothing.
    let marks = vec![
        mark(name("a"), "a + b", "a"),
        mark(name("b"), "+ b &", "b"),
        mark(Tie::Equals, "&= c \\", "="),
        mark(name("c"), "= c \\", "c"),
        mark(name("a"), "a &= c -", "a"),
        mark(Tie::Equals, "&= c -", "="),
        mark(name("c"), "= c -", "c"),
        mark(name("b"), "- b +", "b"),
        mark(name("new"), "+ d", "d"),
    ];
    let cut = Arc::new(look::cut(source, false, marks).expect("the formula is cut"));
    let em = px(20.);
    let picture = Bounds::new(
        point(px(0.), px(0.)),
        size(
            em * cut.pieces.width_em,
            em * (cut.pieces.height_em + cut.pieces.depth_em),
        ),
    );
    let side = |row: usize| {
        let place = cut.pieces.rows[row];
        let bounds = Bounds::from_corners(
            point(picture.left(), em * place.top_em),
            point(picture.right(), em * place.bottom_em),
        );
        Side::new(cut.clone(), picture, bounds, row, 2.)
    };
    let colors = Colors {
        ink: gpui::black(),
        lit: gpui::red(),
        above_paper: gpui::white(),
        target_paper: gpui::white(),
    };
    // How wide the lit pictures of the landed row and of the row above are.
    let lit = |fades: bool| {
        let plan = Plan::new(
            &side(0),
            &side(1),
            false,
            fades,
            false,
            2.,
            f32::MIN..f32::MAX,
        );
        plan.strokes(5000., false, colors)
            .into_iter()
            .filter_map(|stroke| match stroke {
                Stroke::Sign { sprite, color, .. } if color == gpui::red() => Some(sprite.place),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let moved = lit(false);
    assert_eq!(
        moved.len(),
        2,
        "one in the row above, one in the row: {moved:?}"
    );
    // In the row, from `b` to `d`, not from `a`.
    let row = moved[1];
    assert!(row.left() > moved[0].left(), "{moved:?}");
    assert_eq!(
        lit(true),
        Vec::new(),
        "a row that gives way has nothing lit"
    );
}

/// Eight names, a term that holds four of them, and a second formula in a box.
const FALLING: &str = r"# Falling

$$
m a = m g - \tfrac{1}{2} \rho C A v^2
$$

The air pushes back.

> [!note] In a box
> $$
> E = \tfrac{1}{2} m v^2
> $$
";

const FALLING_NAMES: &str = r#"{"study": 1,
    "list": [
        "m  mass of the ball  value: $2$ kg",
        "a  how fast its speed changes",
        "g  pull of the earth",
        "\\rho  how heavy the air is  sub: for each cubic metre",
        "C  how blunt the shape is",
        "A  area that meets the air",
        "v  speed of the ball",
        "E  energy of its motion",
        "@drag  push of the air"
    ],
    "rows": [{"row": "m a = m g - @drag{\\tfrac{1}{2} \\rho C A v^2}"}]
}"#;

impl Desk<'_> {
    fn names(&mut self) -> Option<(usize, Option<usize>, usize)> {
        let note = self.note();
        self.cx.read(|cx| {
            let (at, lit, things) = note.read(cx).open_names()?;
            Some((at.formula, lit, things))
        })
    }

    fn named_at(&mut self) -> Vec<Bounds<Pixels>> {
        let note = self.note();
        self.cx.read(|cx| note.read(cx).named_at.clone())
    }

    /// The place of a formula of the note on the page.
    fn formula(&mut self, formula: usize) -> Bounds<Pixels> {
        let editor = self.editor.clone();
        self.cx
            .update(|_, cx| formulas_on_page(&editor, cx)[formula].picture)
    }

    fn point_at_formula(&mut self, formula: usize) {
        self.pointings += 1;
        let at = self.formula(formula).center() + point(px((self.pointings % 7) as f32), px(0.));
        self.cx.simulate_mouse_move(at, None, Modifiers::none());
        self.draw();
    }

    /// The signs of the thing that is meant, in pixels of the screen: all others are drawn more
    /// quietly.
    fn meant(&mut self) -> Vec<Bounds<f32>> {
        let drawn = self.drawn().into_iter();
        let signs = drawn.filter_map(|stroke| match stroke {
            Stroke::Sign { sprite, color, .. } if !sprite.name.starts_with("study-figure:") => {
                Some((sprite.place, color.a > 0.999))
            }
            _ => None,
        });
        let (meant, others): (Vec<_>, Vec<_>) = signs.partition(|(_, is_whole)| *is_whole);
        if others.is_empty() {
            return Vec::new();
        }
        meant.into_iter().map(|(place, _)| place).collect()
    }

    /// How wide the thing that is meant is, from its first sign to its last.
    fn meant_width(&mut self) -> Option<f32> {
        let around = self.meant().into_iter().reduce(|a, b| a.union(&b))?;
        Some(around.size.width)
    }
}

/// The names stand under their formula, none over another, and on each line from left to right.
fn assert_in_order(names: &[Bounds<Pixels>], under: Pixels) {
    for (index, name) in names.iter().enumerate() {
        assert!(name.top() > under, "{name:?} is not under the formula");
        for later in &names[index + 1..] {
            assert!(!name.intersects(later), "{name:?} and {later:?}");
            if name.top() == later.top() {
                assert!(name.right() <= later.left(), "{name:?} and {later:?}");
            }
        }
    }
}

#[gpui::test]
async fn names_stand_side_by_side_also_in_a_narrow_window(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, FALLING, Some(FALLING_NAMES)).await;
    for width in [1100., 560.] {
        desk.cx.simulate_resize(size(px(width), px(700.)));
        desk.draw();
        // The term has no name of its own under the first formula. The second is in a box.
        for (formula, count) in [(0, 7), (1, 3)] {
            desk.point_at_formula(formula);
            desk.look();
            let names = desk.named_at();
            assert_eq!(names.len(), count, "{width}");
            assert_in_order(&names, desk.formula(formula).bottom());
            let inside = |name: &Bounds<Pixels>| name.left() >= px(0.) && name.right() <= px(width);
            assert!(names.iter().all(inside), "{width}: {names:?}");
            assert_eq!(desk.grounds().len(), formula, "only the one in a box");
            if formula == 1 {
                let tinted = desk.boxes()[0];
                let within = |name: &Bounds<Pixels>| {
                    name.left() >= tinted.left() && name.right() <= tinted.right()
                };
                assert!(names.iter().all(within), "{width}: {names:?} {tinted:?}");
            }
            desk.up("space");
            desk.wait(200);
        }
    }
}

#[gpui::test]
async fn tab_goes_through_the_names_and_on_to_the_next_formula(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, FALLING, Some(FALLING_NAMES)).await;
    desk.point_at_formula(0);
    desk.look();
    // `m`, `a`, `g` and the term; what the term holds is meant with it.
    assert_eq!(desk.names(), Some((0, None, 4)));
    assert_eq!(desk.meant_width(), None);
    let mut lit = Vec::new();
    for thing in 0..4 {
        desk.press("tab");
        desk.wait(600);
        assert_eq!(desk.names(), Some((0, Some(thing), 4)));
        lit.push(desk.meant_width().expect("one thing is meant"));
    }
    // The picture of `m` reaches to where it stands again, and the term is a fraction and more.
    assert!(
        lit[0] > 2. * lit[1] && lit[3] > 4. * lit[2],
        "from `m` to the term: {lit:?}"
    );

    desk.press("tab");
    desk.wait(1500);
    assert_eq!(desk.names(), Some((1, None, 3)), "the formula in the box");
    for _ in 0..4 {
        desk.press("tab");
        desk.wait(600);
    }
    assert_eq!(
        desk.names(),
        Some((1, Some(2), 3)),
        "there is none after it"
    );

    desk.up("space");
    desk.wait(200);
    assert!(desk.drawn().is_empty());
    let note = desk.note();
    desk.cx.read(|cx| {
        let note = note.read(cx);
        assert!(!note.dropped.is_empty(), "the pictures are thrown away");
        assert!(note.holds_nothing());
    });
}

#[gpui::test]
async fn after_the_move_come_the_names_of_the_row(cx: &mut TestAppContext) {
    let study = STUDY.replace(
        r#""rows""#,
        r#""list": ["u  the unknown", "c  a factor"], "rows""#,
    );
    let mut desk = Desk::open(cx, NOTE, Some(&study)).await;
    desk.point_at(1);
    desk.look();
    assert_eq!((desk.step(), desk.names()), (Some(0), None));
    desk.press("tab");
    desk.wait(1000);
    assert_eq!(
        (desk.step(), desk.names()),
        (Some(0), Some((0, Some(0), 1)))
    );
    desk.press("tab");
    desk.wait(2000);
    assert_eq!((desk.step(), desk.names()), (Some(1), None), "the next row");
    for thing in 0..2 {
        desk.press("tab");
        desk.wait(1000);
        assert_eq!(desk.names(), Some((0, Some(thing), 2)));
    }
    desk.press("tab");
    desk.wait(1000);
    assert_eq!(desk.names(), Some((0, Some(1), 2)), "there is no more");
}

impl Desk<'_> {
    /// The grounds with round corners that a look lays, as places of the page.
    fn grounds(&mut self) -> Vec<Bounds<Pixels>> {
        let scale = self.cx.update(|window, _| window.scale_factor());
        self.drawn()
            .into_iter()
            .filter_map(|stroke| match stroke {
                Stroke::Fill {
                    bounds, corners, ..
                } if corners != Default::default() => Some(bounds.map(|value| px(value / scale))),
                _ => None,
            })
            .collect()
    }

    fn boxes(&mut self) -> Vec<Bounds<Pixels>> {
        let editor = self.editor.clone();
        self.cx.update(|_, cx| {
            tinted_boxes(&editor, cx)
                .iter()
                .map(|tinted| tinted.bounds)
                .collect()
        })
    }
}

#[gpui::test]
async fn a_box_reaches_on_under_the_names_in_it(cx: &mut TestAppContext) {
    let note = r"# Falling

> [!note] In a box
> > [!tip] And in that one
> > $$
> > E = \tfrac{1}{2} m v^2
> > $$
";
    let mut desk = Desk::open(cx, note, Some(FALLING_NAMES)).await;
    let boxes = desk.boxes();
    assert_eq!(boxes.len(), 2);
    let (outer, inner) = (boxes[0], boxes[1]);

    desk.point_at_formula(0);
    desk.down("space", false);
    desk.wait(200);
    desk.wait(80);
    let half_way = desk.grounds();
    desk.wait(3000);
    let foot = desk
        .named_at()
        .iter()
        .map(|name| name.bottom())
        .fold(px(0.), Pixels::max);
    let grounds = desk.grounds();
    assert_eq!(grounds.len(), 2, "one for each box: {grounds:?}");
    assert!(foot > inner.bottom(), "the names do not fit in the box");
    assert!(grounds[1].bottom() > foot, "{grounds:?} {foot}");
    assert!(grounds[0].bottom() > grounds[1].bottom(), "{grounds:?}");
    for (ground, tinted) in grounds.iter().zip([outer, inner]) {
        assert!((ground.left() - tinted.left()).abs() < px(1.), "{ground:?}");
        assert!(
            (ground.right() - tinted.right()).abs() < px(1.),
            "{ground:?}"
        );
    }
    assert_eq!(half_way.len(), 2);
    assert!(
        half_way[1].bottom() > inner.bottom() && half_way[1].bottom() < grounds[1].bottom(),
        "it grows with the cover: {half_way:?} {grounds:?}"
    );

    desk.up("space");
    desk.wait(200);
    assert!(desk.drawn().is_empty());
    assert_eq!(desk.boxes(), boxes, "nothing of the note has moved");
}

/// The list speaks of signs wherever they stand; a term is only in the copy of its own row.
#[gpui::test]
async fn a_formula_that_was_changed_loses_its_term(cx: &mut TestAppContext) {
    let note = FALLING.replace("m a = m g -", "m a = m g +");
    let mut desk = Desk::open(cx, &note, Some(FALLING_NAMES)).await;
    desk.point_at_formula(0);
    desk.look();
    assert_eq!(desk.names(), Some((0, None, 7)));
}

#[test]
fn a_name_has_its_meaning_its_second_line_and_its_value() {
    let name = crate::Name {
        written: "v".into(),
        means: "speed".into(),
        sub: Some("local".into()),
        value: Some("$2$ m/s".into()),
        fig: None,
        is_agents: false,
    };
    let words = |name: &crate::Name| Words::new(name, |_| Vec::new()).texts().count();
    assert_eq!(words(&name), 3);
    let bare = crate::Name {
        means: String::new(),
        sub: None,
        value: None,
        ..name
    };
    assert_eq!(words(&bare), 0);
}

/// An arrow and a block, with a place where the figure says what the arrow is.
const FIGURE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 300 120" width="300" height="120">
  <g id="pull"><path d="M20 60H140" stroke="#888" stroke-width="3"/><path d="M140 52L160 60L140 68z" fill="#888"/></g>
  <rect id="block" x="180" y="40" width="60" height="40" fill="none" stroke="#888" stroke-width="2"/>
  <rect id="touch-pull" x="20" y="44" width="140" height="32" fill="none"/>
  <text id="said-pull" x="90" y="30" text-anchor="middle"/>
</svg>"##;

const FIGURE_NAMES: &str = r#"{"study": 1, "list": [
    "F  the force that pulls  fig: pull  value: $3$ N",
    "m  mass of the block  fig: block",
    "v  speed it has  fig: nowhere"
], "rows": []}"#;

impl Desk<'_> {
    /// The ids of the parts of a figure that are lit, and where each is drawn.
    fn lit_parts(&mut self) -> Vec<(String, Bounds<f32>)> {
        self.drawn()
            .into_iter()
            .filter_map(|stroke| match stroke {
                Stroke::Sign { sprite, .. } if sprite.name.starts_with("study-figure:") => {
                    let id = sprite.name.rsplit(':').next()?.to_string();
                    Some((id, sprite.place))
                }
                _ => None,
            })
            .collect()
    }
}

/// A formula under the figure it speaks of. The folder holds the figure while the desk is used.
async fn open_block(cx: &mut TestAppContext) -> (Desk<'_>, tempfile::TempDir, Bounds<Pixels>) {
    open_block_with(cx, FIGURE_NAMES).await
}

async fn open_block_with<'a>(
    cx: &'a mut TestAppContext,
    names: &str,
) -> (Desk<'a>, tempfile::TempDir, Bounds<Pixels>) {
    let folder = tempfile::tempdir().expect("a folder");
    let file = folder.path().join("block.svg");
    std::fs::write(&file, FIGURE).expect("the figure can be written");
    let note = format!(
        "# A block\n\n![block|300]({})\n\n$$\nF = m v\n$$\n\nIt is pulled.\n",
        file.display()
    );
    let mut desk = Desk::open(cx, &note, Some(names)).await;
    desk.file_system
        .insert_tree(folder.path(), json!({ "block.svg": FIGURE }))
        .await;
    desk.draw();
    let editor = desk.editor.clone();
    let figure = desk
        .cx
        .update(|_, cx| figures_on_page(&editor, cx)[0].picture);
    assert_eq!(figure.size, size(px(300.), px(120.)));
    (desk, folder, figure)
}

#[gpui::test]
async fn the_part_of_the_figure_that_a_sign_speaks_of_is_lit(cx: &mut TestAppContext) {
    let (mut desk, _folder, figure) = open_block(cx).await;
    desk.point_at_formula(0);
    desk.look();
    assert_eq!(desk.names(), Some((0, None, 3)));
    assert!(!desk.is_painted_over(figure), "the figure is not dimmed");
    assert_eq!(desk.lit_parts(), Vec::new());
    assert_in_order(&desk.named_at(), desk.formula(0).bottom());

    let scale = desk.cx.update(|window, _| window.scale_factor());
    let picture = figure.map(|value| value.as_f32() * scale);
    for (part, is_said) in [(Some("pull"), true), (Some("block"), false), (None, false)] {
        desk.press("tab");
        desk.wait(600);
        let lit = desk.lit_parts();
        assert_eq!(
            lit.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(),
            part.into_iter().collect::<Vec<_>>()
        );
        assert!(lit.iter().all(|(_, place)| *place == picture), "{lit:?}");
        let note = desk.note();
        let said = desk.cx.read(|cx| note.read(cx).said_at);
        assert_eq!(said.is_some(), is_said, "{said:?}");
        if let Some(said) = said {
            // In the middle over the place the figure marks.
            let at = figure.origin + point(px(90.), px(30.));
            assert!((said.center() - at).x.abs() < px(2.), "{said:?} at {at:?}");
            assert!((said.center() - at).y.abs() < px(2.), "{said:?} at {at:?}");
        }
    }

    desk.up("space");
    desk.wait(200);
    assert!(desk.drawn().is_empty());
    let note = desk.note();
    desk.cx.read(|cx| {
        let note = note.read(cx);
        assert!(note.holds_nothing());
        assert!(
            note.dropped
                .iter()
                .any(|name| name.starts_with("study-figure:"))
        );
    });
}

/// Only a figure that a name speaks of stays bright. Any other dims as the text does.
#[gpui::test]
async fn a_figure_that_no_name_speaks_of_is_dimmed(cx: &mut TestAppContext) {
    let bare = FIGURE_NAMES
        .replace("  fig: pull", "")
        .replace("  fig: block", "")
        .replace("  fig: nowhere", "");
    for (names, is_spoken_of) in [(bare.as_str(), false), (FIGURE_NAMES, true)] {
        let (mut desk, _folder, figure) = open_block_with(cx, names).await;
        desk.point_at_formula(0);
        desk.look();
        assert_eq!(desk.names(), Some((0, None, 3)));
        let text = desk.words("It is pulled.")[0];
        let (figure, text) = (desk.seen_of(figure), desk.seen_of(text));
        assert_eq!(figure.0, figure.1);
        if is_spoken_of {
            assert_eq!(figure.0, 1.);
        } else {
            assert!(0. < figure.0 && figure.0 < 0.6, "{figure:?}");
            // The names may stand where the text was.
            assert!(text.0 == 0. || text == figure, "{text:?} {figure:?}");
        }
        desk.up("space");
        desk.wait(1000);
    }
}

#[gpui::test]
async fn a_figure_that_was_saved_anew_is_read_again(cx: &mut TestAppContext) {
    let (mut desk, folder, figure) = open_block(cx).await;
    // The first name is picked, and then the look ends.
    let look = |desk: &mut Desk| {
        desk.point_at_formula(0);
        desk.look();
        desk.press("tab");
        desk.wait(600);
        let lit = desk.drawn().into_iter().find_map(|stroke| match stroke {
            Stroke::Sign { sprite, .. } if sprite.name.starts_with("study-figure:") => {
                Some(sprite.name)
            }
            _ => None,
        });
        let note = desk.note();
        let said = desk.cx.read(|cx| note.read(cx).said_at);
        desk.up("space");
        desk.wait(200);
        let said = said.expect("the figure says it").center() - figure.origin;
        (lit.expect("the part is lit"), said.x)
    };
    let first = look(&mut desk);
    assert!((first.1 - px(90.)).abs() < px(2.), "{first:?}");
    assert_eq!(look(&mut desk), first, "the file is as it was");

    let moved = FIGURE.replace(r#"x="90""#, r#"x="210""#);
    desk.file_system
        .insert_file(folder.path().join("block.svg"), moved.into_bytes())
        .await;
    let after = look(&mut desk);
    assert!((after.1 - px(210.)).abs() < px(2.), "{after:?}");
    assert_ne!(after.0, first.0);
}

#[test]
fn a_part_that_two_names_claim_is_quiet() {
    let name = |id: Option<&str>| crate::Name {
        written: "v".into(),
        means: "speed".into(),
        sub: None,
        value: None,
        fig: id.map(Into::into),
        is_agents: false,
    };
    let study = crate::Study {
        names: vec![
            name(Some("a")),
            name(Some("b")),
            name(Some("a")),
            name(None),
        ],
        ..Default::default()
    };
    let parts = look::part_ids(&study, &[0, 1, 2, 3]);
    assert_eq!(
        parts.into_iter().collect::<Vec<_>>(),
        [(1, "b".to_string())]
    );
}

#[gpui::test]
async fn the_mouse_means_what_it_rests_on_and_a_click_keeps_it(cx: &mut TestAppContext) {
    let (mut desk, _folder, figure) = open_block(cx).await;
    desk.point_at_formula(0);
    desk.look();
    let formula = desk.formula(0);
    let lit = |desk: &mut Desk| desk.names().expect("the names are open").1;
    let rest = |desk: &mut Desk, at: Point<Pixels>| {
        desk.cx.simulate_mouse_move(at, None, Modifiers::none());
        desk.draw();
        desk.wait(100);
    };
    let nowhere = point(px(20.), px(600.));

    // A sign, only when the pointer has rested on it.
    let first_sign = point(formula.left() + px(4.), formula.center().y);
    desk.cx
        .simulate_mouse_move(first_sign, None, Modifiers::none());
    desk.wait(50);
    assert_eq!(lit(&mut desk), None);
    desk.wait(50);
    assert_eq!(lit(&mut desk), Some(0));
    // Off all of them, it goes back after a moment.
    rest(&mut desk, nowhere);
    assert_eq!(lit(&mut desk), Some(0));
    desk.wait(200);
    assert_eq!(lit(&mut desk), None);

    // A name, a part of the figure, and the unpainted shape around a thin one.
    let name = desk.named_at()[1].center();
    rest(&mut desk, name);
    assert_eq!(lit(&mut desk), Some(1));
    rest(&mut desk, figure.origin + point(px(80.), px(48.)));
    assert_eq!(lit(&mut desk), Some(0));
    let block = figure.origin + point(px(210.), px(60.));
    rest(&mut desk, block);
    assert_eq!(lit(&mut desk), Some(1));

    desk.click(block.x, block.y);
    desk.up("space");
    desk.wait(400);
    rest(&mut desk, nowhere);
    desk.wait(400);
    assert_eq!(
        lit(&mut desk),
        Some(1),
        "it stays, and so does what was clicked"
    );
    desk.click(nowhere.x, nowhere.y);
    desk.wait(200);
    assert_eq!(desk.names(), None);
}

#[gpui::test]
async fn a_click_elsewhere_sends_a_held_look_away(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &long(FALLING), Some(FALLING_NAMES)).await;
    desk.point_at_formula(0);
    desk.look();
    assert!(desk.names().is_some());
    desk.drag(px(20.), px(600.));
    desk.wait(200);
    assert!(desk.names().is_some(), "a drag does not send it away");
    desk.click(px(20.), px(600.));
    desk.wait(200);
    assert_eq!(desk.names(), None);
    desk.up("space");
    assert_eq!(desk.scrolled(), 0., "and the key does nothing more");
}

#[gpui::test]
async fn with_less_motion_the_names_only_fade_in(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, FALLING, Some(FALLING_NAMES)).await;
    desk.cx.update(|_, cx| cx.set_reduce_motion(true));
    desk.point_at_formula(0);
    desk.down("space", false);
    desk.wait(200);
    // The hairlines and the names, half way in and at rest.
    let seen = |desk: &mut Desk| {
        let lines = desk
            .drawn()
            .into_iter()
            .filter_map(|stroke| match stroke {
                Stroke::Line { points, color } => Some((points, color.a)),
                _ => None,
            })
            .collect::<Vec<_>>();
        (lines, desk.named_at())
    };
    desk.wait(100);
    let (early, early_names) = seen(&mut desk);
    desk.wait(500);
    let (late, late_names) = seen(&mut desk);
    assert_eq!(early_names, late_names);
    assert_eq!(early.len(), late.len());
    for (early, late) in early.iter().zip(&late) {
        assert_eq!(early.0, late.0, "nothing grows");
        assert!(early.1 < late.1, "it fades in: {} {}", early.1, late.1);
    }
}

/// Whole screens cover the lines of the next one where the window has room for them.
#[gpui::test]
async fn the_look_opens_on_nothing_that_the_edge_covers(cx: &mut TestAppContext) {
    // Enough lines above that the formula goes to the second screen, and is still in the window.
    let before = "A line before it.\n\n".repeat(12);
    let note = long(&NOTE.replace("The first line.\n\n", &before));
    let mut desk = Desk::open(cx, &note, Some(STUDY)).await;
    let editor = desk.editor.clone();
    // Only a page that has been turned has covers.
    desk.press("pagedown");
    desk.wait(1000);
    desk.press("shift-space");
    desk.wait(2000);
    assert_eq!(desk.scrolled(), 0.);
    let formula = desk
        .cx
        .update(|_, cx| formulas_on_page(&editor, cx).remove(0));
    let window = desk.cx.update(|window, _| window.viewport_size());
    assert!(formula.picture.bottom() < window.height);

    desk.point_at(1);
    desk.down("space", false);
    desk.wait(400);
    assert_eq!(desk.step(), None);
    // It was not for want of a formula there: the edge covers it.
    assert!(formula.picture.top() > formula.seen.bottom());
}

#[gpui::test]
async fn the_look_opens_on_nothing_under_a_sheet_or_kept_off_the_page(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &long(NOTE), Some(STUDY)).await;
    let editor = desk.editor.clone();
    desk.point_at(1);
    let row = desk.rows()[1].center();
    let looks = |desk: &mut Desk| {
        desk.cx.simulate_mouse_move(row, None, Modifiers::none());
        desk.down("space", false);
        desk.wait(400);
        let step = desk.step();
        desk.up("space");
        desk.wait(1000);
        desk.press("shift-space");
        desk.wait(1000);
        step.is_some()
    };
    assert!(looks(&mut desk));

    desk.cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            let start = editor.buffer().read(cx).snapshot(cx);
            let below = start.anchor_before(MultiBufferOffset(0));
            lay_sheet(editor, below, window, cx);
        })
    });
    desk.draw();
    assert!(!looks(&mut desk), "under a sheet");

    desk.cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            lift_sheet(editor, window, cx);
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let text = snapshot.text();
            let from = text.find("$$").expect("a formula");
            let to = text.find("Take $a$").expect("the line after it");
            let formula = snapshot.anchor_before(MultiBufferOffset(from))
                ..snapshot.anchor_after(MultiBufferOffset(to));
            hide_on_page(editor, vec![formula], window, cx);
        })
    });
    desk.draw();
    assert!(!looks(&mut desk), "kept off the page");
}

/// Its second formula is too wide to stand beside its reason, and the last one is a result.
const TANK: &str = r"# A tank

**Step 1.** What comes in stays:

$$
q = a + b \tag{1}
$$

**Step 2.** Put in what each of the two is.

$$
q = a + b = 1000 k + 2000 k + 3000 k + 4000 k = r + 5000 s + 6000 s + 7000 s \tag{2}
$$

**Step 3.** Only this is left:

$$
\boxed{q = 9 t}
$$
";

const TANK_STUDY: &str = r#"{"study": 1,
    "list": [
        "q  what flows in",
        "k  the first pipe",
        "r  the leak",
        "s  the second pipe",
        "t  one hour"
    ],
    "rows": [
        {"row": "@1{q} = @2{a} + @3{b} \\tag{1}"},
        {"row": "@1{q} = @2{a} + @3{b} = 1000 k + 2000 k + 3000 k + 4000 k = @new{r} + 5000 s + 6000 s + 7000 s \\tag{2}", "why": "Put in what each of the two is."}
    ]
}"#;

#[gpui::test]
async fn names_are_those_of_the_note_where_the_page_cuts_a_row(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, TANK, Some(TANK_STUDY)).await;
    let mut told = Vec::new();
    for is_book in [false, true] {
        desk.set_like_a_book(is_book);
        let editor = desk.editor.clone();
        let formulas = desk.cx.update(|_, cx| formulas_on_page(&editor, cx));
        assert_eq!(formulas.len(), 3);
        assert_eq!(formulas[1].source.contains(r"\\"), is_book);
        assert_eq!(formulas[2].source.contains("boxed"), !is_book);
        let mut lit = Vec::new();
        for (formula, count) in [(1, 4), (2, 2)] {
            desk.point_at_formula(formula);
            desk.look();
            // After the move, if there is one.
            if desk.names().is_none() {
                desk.press("tab");
                desk.wait(1500);
            }
            assert_eq!(desk.named_at().len(), count, "{is_book} {formula}");
            let first = desk.names().and_then(|(_, first, _)| first);
            for thing in first.unwrap_or(0)..count {
                if first != Some(thing) {
                    desk.press("tab");
                    desk.wait(1000);
                }
                assert_eq!(desk.names(), Some((formula, Some(thing), count)));
                let scale = desk.cx.update(|window, _| window.scale_factor());
                let picture = formulas[formula].picture;
                let middles = desk.meant().into_iter().map(|place| {
                    let middle = px(place.center().y / scale);
                    (middle - picture.top()) / picture.size.height
                });
                lit.push(middles.collect::<Vec<f32>>());
            }
            desk.up("space");
            desk.wait(300);
        }
        told.push(lit);
    }
    let [uncut, cut] = told.as_slice() else {
        unreachable!()
    };
    assert_eq!(uncut.len(), 6);
    let all_lit = |lit: &[Vec<f32>]| lit.iter().all(|signs| !signs.is_empty());
    assert!(all_lit(uncut) && all_lit(cut), "{uncut:?} {cut:?}");
    // `q` is in the first line, and `s` below it, in the order in which the row is read.
    assert!(cut[0][0] < 0.5 && cut[3][0] > 0.5, "{cut:?}");
    assert!(cut[..4].is_sorted_by(|a, b| a[0] < b[0] + 0.2), "{cut:?}");
}

/// Goes from the first formula to the cut one, and ends as that is drawn.
/// The brackets of a number go further down than the signs of the row.
#[gpui::test]
async fn the_names_of_a_row_leave_its_number_whole(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, TANK, Some(TANK_STUDY)).await;
    for is_book in [false, true] {
        desk.set_like_a_book(is_book);
        desk.point_at_formula(1);
        desk.look();
        if desk.names().is_none() {
            desk.press("tab");
        }
        desk.wait(3000);
        assert!(desk.names().is_some(), "{is_book}");
        let scale = desk.cx.update(|window, _| window.scale_factor());
        let formula = desk.formula(1);
        let bottom = formula.bottom().as_f32() * scale;
        let middle = formula.center().y.as_f32() * scale;
        let covers = desk
            .drawn()
            .into_iter()
            .filter_map(|stroke| match stroke {
                Stroke::Fill { bounds, color, .. } if color.a == 1. => Some(bounds),
                _ => None,
            })
            .filter(|bounds| bounds.top() > middle)
            .collect::<Vec<_>>();
        // The labels can fit elsewhere without any cover below the
        // number. Check what is actually drawn, including the next step.
        let labels = desk.named_at();
        let next = desk.formula(2);
        assert!(!labels.is_empty(), "{is_book}");
        for label in labels {
            assert!(
                !label.intersects(&formula),
                "{is_book}: {label:?} on {formula:?}"
            );
            // The next step goes away where a name needs its place.
            assert!(
                !label.intersects(&next) || desk.seen_of(next).0 == 0.,
                "{is_book}: {label:?} on {next:?}"
            );
        }
        for bounds in covers {
            assert!(
                bounds.top() >= bottom - 0.5,
                "{is_book}: {bounds:?} {bottom}"
            );
        }
        desk.up("space");
        desk.wait(1000);
    }
}

#[gpui::test]
async fn a_move_to_a_row_that_the_page_has_cut_ends_on_its_lines(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, TANK, Some(TANK_STUDY)).await;
    desk.point_at_formula(1);
    desk.look();
    assert_eq!(desk.step(), Some(0));
    let target = desk.formula(1);
    let scale = desk.cx.update(|window, _| window.scale_factor());
    let target = target.map(|value| value.as_f32() * scale);
    // What was carried along looks as on the page, on both lines, and what came new is lit where
    // the page has it.
    let color = desk.lit_color();
    let lit = desk
        .drawn()
        .into_iter()
        .filter_map(|stroke| match stroke {
            Stroke::Sign {
                sprite, color: is, ..
            } if is == color => Some(sprite.place),
            _ => None,
        })
        .collect::<Vec<_>>();
    let [new] = lit.as_slice() else {
        panic!("only one thing is new: {lit:?}");
    };
    assert!(target.contains(&new.center()), "{new:?} {target:?}");
    assert!(new.center().y > target.center().y, "{new:?} {target:?}");
    assert!(
        new.size.width < target.size.width / 10.,
        "{new:?} {target:?}"
    );
    desk.press("tab");
    desk.wait(1000);
    assert!(
        desk.names().is_some(),
        "the lines are no steps of their own"
    );
}

/// `c` is only carried along to the second line, and `d` crosses over.
#[test]
fn what_the_page_carries_to_a_further_line_did_not_move() {
    let above = "x + d = a + b = c";
    let written = "x = a + b = c - d + e";
    let marks = |source: &str| {
        let letters = source.char_indices().filter_map(|(start, sign)| {
            let tie = match sign {
                '=' if source.find('=') == Some(start) => Tie::Equals,
                letter if letter.is_alphabetic() => Tie::Name(letter.to_string()),
                _ => return None,
            };
            Some(Mark {
                tie,
                range: start..start + 1,
                entry: None,
            })
        });
        letters.collect::<Vec<_>>()
    };
    let starts = written.match_indices('=').map(|(start, _)| start);
    let redrawn = math_render::cut_at_relations(written, &starts.collect::<Vec<_>>());
    let redrawn = redrawn.expect("it is cut");
    let side = |source: &str, is_one_row: bool, marks: Vec<Mark>, top: Pixels| {
        let cut = look::cut(source, is_one_row, marks).expect("the formula is cut");
        let em = px(20.);
        let picture = Bounds::new(
            point(px(0.), top),
            size(
                em * cut.pieces.width_em,
                em * (cut.pieces.height_em + cut.pieces.depth_em),
            ),
        );
        Side::new(Arc::new(cut), picture, picture, 0, 2.)
    };
    let in_drawn = marks(written)
        .into_iter()
        .flat_map(|mark| {
            let places = redrawn.places_of(&mark.range).into_iter();
            places.map(move |range| Mark {
                range,
                ..mark.clone()
            })
        })
        .collect();
    let in_lines = side(&redrawn.source, true, in_drawn, px(100.));
    assert_eq!(in_lines.cut.lines.len(), 2);
    let ends = [side(written, true, marks(written), px(100.)), in_lines];
    let colors = Colors {
        ink: gpui::black(),
        lit: gpui::red(),
        above_paper: gpui::white(),
        target_paper: gpui::white(),
    };
    let start = side(above, true, marks(above), px(0.));
    let lit = ends.map(|end| {
        let plan = Plan::new(&start, &end, false, false, true, 2., f32::MIN..f32::MAX);
        let lit = plan.strokes(5000., false, colors).into_iter();
        let lit = lit.filter_map(|stroke| match stroke {
            Stroke::Sign { sprite, color, .. } if color == gpui::red() => {
                Some(sprite.place.size.width)
            }
            _ => None,
        });
        lit.collect::<Vec<_>>()
    });
    // `d` in the row above, and `d + e` in the row.
    assert_eq!(lit[0].len(), 2, "{lit:?}");
    assert!(lit[0][0] < 40. && lit[0][1] < 140., "{lit:?}");
    assert_eq!(lit[0], lit[1], "the same signs in both");
}

#[gpui::test]
async fn a_look_paints_nothing_of_a_box_on_the_next_screen(cx: &mut TestAppContext) {
    let callout = format!(
        "> [!note] What comes after\n{}",
        "> A line of it.\n>\n".repeat(8)
    );
    let note = long(&format!(
        "{NOTE}\n{}{callout}",
        "A line before it.\n\n".repeat(5)
    ));
    let mut desk = Desk::open(cx, &note, Some(STUDY)).await;
    // Only a page that has been turned has covers.
    desk.press("pagedown");
    desk.wait(1000);
    desk.press("shift-space");
    desk.wait(2000);
    assert_eq!(desk.scrolled(), 0.);
    let editor = desk.editor.clone();
    let seen = desk
        .cx
        .update(|_, cx| page_in_sight(&editor, cx).expect("it is drawn"));
    let window = desk.cx.update(|window, _| window.viewport_size());
    assert!(seen.bottom() < window.height - px(60.), "{seen:?}");

    desk.point_at(1);
    desk.look();
    assert_eq!(desk.step(), Some(0));
    for tinted in desk.boxes() {
        assert!(
            tinted.bottom() <= seen.bottom() + px(0.5),
            "{tinted:?} {seen:?}"
        );
    }
    let paper = desk
        .cx
        .update(|_, cx| cx.theme().colors().editor_background);
    let scale = desk.cx.update(|window, _| window.scale_factor());
    for stroke in desk.drawn() {
        if let Stroke::Fill { bounds, color, .. } = stroke
            && color.a > 0.
            && bounds.bottom() > (seen.bottom().as_f32() * scale).round()
        {
            // The page dimmed with its own colour does not show.
            assert_eq!(
                (color.h, color.s, color.l),
                (paper.h, paper.s, paper.l),
                "{bounds:?}"
            );
        }
    }
}

/// What the page draws as a formula on lines of its own, the second file must find too, or its
/// names and rows are laid on another formula.
#[gpui::test]
async fn the_second_file_finds_the_formulas_of_the_page(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, "$$\na\n$$\n", None).await;
    let trimmed = |formula: &str| {
        formula
            .lines()
            .map(str::trim)
            .collect::<Vec<_>>()
            .join("\n")
    };
    let mut wrong = Vec::new();
    for note in [
        "$$\na\n+ b\n$$\nWords.\n$$\nc\n- d\n$$",
        "$$\n\nWords.\n\n$$\nx\n$$",
        "Words.\n$$\nMore words.\n$$\nx\n+ y\n$$\nWords.\n$$\nz\n$$",
        "$$\nx\n$$\n$$",
        "$$ a = b\n+ c$$\nWords.\n$$\nz\n$$",
        "```\n$$\n```\n$$\na\n$$",
        "<!-- $$ -->\n\n$$\na\n$$",
        "%% $$ %%\n\n$$\na\n$$",
        "I paid $5.\n\n$$\na\n$$",
        "> [!note] Sum\n> $$\n> a\n> - b\n> $$\n>\n> Words.\n>\n> $$\n> c\n> $$",
        "> [!note] Sum\n> $$\n>\n> Words.\n>\n> $$\n> c\n> $$",
        "$$\na\n---\nb\n$$",
        "$$\na\n$$\n| a | b |\n| - | - |\n| 1 | 2 |\n\n$$\nb\n$$",
        "Costs 5 $$ here.\n\n$$\nb\n$$",
        "- one\n- $$\n- two\n\n$$\nb\n$$",
        "$$a$$\n$$b$$\n$$\nc\n$$",
    ] {
        let editor = desk.editor.clone();
        desk.cx.update(|_, cx| {
            editor.update(cx, |editor, cx| {
                editor.buffer().update(cx, |buffer, cx| {
                    let end = buffer.len(cx);
                    buffer.edit([(MultiBufferOffset(0)..end, note)], None, cx);
                });
            });
        });
        desk.draw();
        desk.draw();
        let drawn = desk.cx.update(|_, cx| {
            formulas_on_page(&editor, cx)
                .iter()
                .map(|formula| trimmed(formula.written.trim()))
                .collect::<Vec<_>>()
        });
        let read = crate::read(note, r#"{"study": 1, "list": ["x: y"], "rows": []}"#)
            .formulas
            .iter()
            .filter(|formula| formula.display)
            .map(|formula| trimmed(formula.source.trim()))
            .collect::<Vec<_>>();
        if drawn != read {
            wrong.push(format!("{note:?}: page {drawn:?}, file {read:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[gpui::test]
async fn a_power_lights_the_base_and_exponent_in_both_directions(cx: &mut TestAppContext) {
    let source = r"$$
\begin{aligned}
A &= b t \\
A &= b t^{2} \\
A &= b t
\end{aligned}
$$";
    let study = json!({"study":1,"rows":[
        {"row": r"\begin{aligned} @area{A} &= @factor{b} @time{t}", "nth":[1,2]},
        {"row": r"@area{A} &= @factor{b} @time{t^{@new{2}}}", "why":""},
        {"row": r"@area{A} &= @factor{b} @time{t} \end{aligned}", "why":"", "nth":[2,2]}
    ]});
    let mut desk = Desk::open(cx, source, Some(&study.to_string())).await;
    for row in [1, 2] {
        desk.point_at(row);
        desk.look();
        assert_eq!(desk.step(), Some(row - 1));
        let ends: [&[usize]; 3] = [&[3], &[3, 4], &[3]];
        assert_lit_signs(&mut desk, row - 1, [ends[row - 1], ends[row]]);
        desk.up("space");
        desk.wait(300);
    }
}

#[gpui::test]
async fn a_factor_taken_out_lights_where_it_was(cx: &mut TestAppContext) {
    let source = r"$$
\begin{aligned}
B &= a c + b c \\
B &= c (a + b)
\end{aligned}
$$";
    let study = json!({"study":1,"rows":[
        {"row": r"\begin{aligned} @result{B} &= @one{a} @first{c} + @two{b} @last{c}"},
        {"row": r"@result{B} &= @new{c} (@one{a} + @two{b}) \end{aligned}", "why":""}
    ]});
    let mut desk = Desk::open(cx, source, Some(&study.to_string())).await;
    desk.point_at(1);
    desk.look();
    assert_eq!(desk.step(), Some(0));
    assert_lit_signs(&mut desk, 0, [&[3, 6], &[2]]);
}

/// Compare the actual ink of the lit sprites, so an unlit sign between two lit ones is noticed.
fn assert_lit_signs(desk: &mut Desk, first: usize, wanted: [&[usize]; 2]) {
    let (picture, scale) = desk.cx.update(|window, cx| {
        (
            formulas_on_page(&desk.editor, cx).remove(0),
            window.scale_factor(),
        )
    });
    let cut = Arc::new(look::cut(&picture.source, false, Vec::new()).expect("cut"));
    let rows = desk.rows();
    let expected = wanted
        .into_iter()
        .enumerate()
        .map(|(i, indices)| {
            let row = first + i;
            let side = Side::new(cut.clone(), picture.picture, rows[row], row, scale);
            let mut signs = side.signs.clone();
            signs.sort_by(|&a, &b| side.sign_box(a).left().total_cmp(&side.sign_box(b).left()));
            let signs = indices
                .iter()
                .map(|&index| signs[index])
                .collect::<Vec<_>>();
            crate::moves::Sprite::new(&side, &signs).expect("ink").name
        })
        .collect::<Vec<_>>();
    let lit = desk.lit_color();
    let shown = desk
        .drawn()
        .into_iter()
        .filter_map(|stroke| match stroke {
            Stroke::Sign { sprite, color, .. } if color == lit => Some(sprite.name),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(shown, expected);
}

#[gpui::test]
async fn changing_the_marks_alone_does_not_light_the_signs(cx: &mut TestAppContext) {
    let source = r"$$
\begin{aligned}
P &= F v \\
P &= F v + 0
\end{aligned}
$$";
    let study = json!({"study":1,"rows":[
        {"row": r"\begin{aligned} P &= @force{F} @speed{v}"},
        {"row": r"@power{P} &= F @velocity{v} + 0 \end{aligned}", "why":""}
    ]});
    let mut desk = Desk::open(cx, source, Some(&study.to_string())).await;
    desk.point_at(1);
    desk.look();
    assert_eq!(desk.step(), Some(0));
    let lit = desk.lit_color();
    assert!(!desk.signs().iter().any(|(_, colour)| *colour == lit));
}

async fn rename_rod(desk: &mut Desk<'_>) {
    let project = desk
        .editor
        .read_with(desk.cx, |editor, _| editor.project().unwrap().clone());
    project
        .update(desk.cx, |project, cx| {
            let tree = project.worktrees(cx).next().unwrap().read(cx);
            let id = tree
                .entry_for_path(util::rel_path::rel_path("rod.md"))
                .unwrap()
                .id;
            let to = (tree.id(), util::rel_path::rel_path("beam.md")).into();
            project.rename_entry(id, to, cx)
        })
        .await
        .unwrap();
}

#[gpui::test]
async fn study_move_follows_the_open_page(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &long(NOTE), Some(STUDY)).await;
    rename_rod(&mut desk).await;
    desk.draw();
    let note = desk.note();
    let list = Path::new(path!("/notes/beam.study"));
    assert_eq!(note.read_with(desk.cx, |note, _| note.path.clone()), list);
    desk.point_at(1);
    desk.look();
    assert_eq!(desk.step(), Some(0));
    desk.up("space");
    desk.file_system
        .atomic_write(list.into(), "{}".to_string())
        .await
        .unwrap();
    desk.wait(300);
    assert!(note.read_with(desk.cx, |note, _| note.study.is_none()));
    desk.file_system
        .atomic_write(list.into(), STUDY.to_string())
        .await
        .unwrap();
    desk.wait(300);
    desk.point_at(1);
    desk.look();
    assert_eq!(desk.step(), Some(0));
}

#[gpui::test]
async fn study_move_keeps_reading_the_original_list_after_a_collision(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &long(NOTE), Some(STUDY)).await;
    desk.file_system
        .atomic_write(path!("/notes/beam.study").into(), "{}".to_string())
        .await
        .unwrap();
    rename_rod(&mut desk).await;
    desk.wait(300);
    desk.point_at(1);
    desk.look();
    assert_eq!(desk.step(), Some(0));
}

#[gpui::test]
async fn test_quiet_letter_then_click_and_space_on_the_next_formula(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE, Some(STUDY)).await;
    desk.cx.dispatch_action(ToggleReadingMode);
    desk.draw();
    let at = MultiBufferOffset(NOTE.find("first").unwrap() + 2);
    desk.editor.update_in(desk.cx, |editor, window, cx| {
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([at..at])
        });
    });
    desk.cx.simulate_input("é中");
    desk.draw();
    desk.cx.dispatch_action(ToggleReadingMode);
    desk.draw();
    let center = desk.rows()[1].center();
    desk.click(center.x, center.y);
    desk.look();
    assert_eq!(desk.step(), Some(0));
    desk.up("space");
    assert_eq!(
        desk.editor.read_with(desk.cx, |editor, cx| editor.text(cx)),
        NOTE.replace("first", "fié中rst")
    );
}
