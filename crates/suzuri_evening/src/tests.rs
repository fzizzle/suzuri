use std::{path::PathBuf, sync::Arc};

use editor::{SelectionEffects, display_map::ToDisplayPoint as _};
use fs::{FakeFs, Fs as _};
use gpui::{
    Bounds, KeyUpEvent, Keystroke, Pixels, PlatformInput, TestAppContext, VisualTestContext, px,
    size,
};
use language::Point;
use markdown_live_preview::{
    ToggleLivePreview, ToggleSheet, formulas_on_page, reading::ToggleReadingMode, text_on_page,
};
use multi_buffer::MultiBufferOffset;
use project::Project;
use serde_json::json;
use settings::SettingsStore;
use util::path;
use workspace::MultiWorkspace;

use super::*;

mod words;

const NOTE: &str = "# Intervals\n\nMeasure the first interval.\n\nCompare the two readings.\n\nLeave the last one for later.\n";

struct Desk {
    fs: Arc<FakeFs>,
    workspace: Entity<Workspace>,
    note: Entity<Editor>,
    /// Whether words of the evening were drawn before the grammar was there.
    drew_unparsed: bool,
}

impl Desk {
    async fn new(cx: &mut TestAppContext) -> (Self, &mut VisualTestContext) {
        Self::with_note(NOTE, cx).await
    }

    async fn with_note<'a>(
        source: &str,
        cx: &'a mut TestAppContext,
    ) -> (Self, &'a mut VisualTestContext) {
        cx.update(|cx| {
            zlog::init_test();
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            cx.set_global(db::AppDatabase::test_new());
            command_palette_hooks::init(cx);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            menu::init();
            editor::init(cx);
            file_finder::init(cx);
            markdown_live_preview::init(cx);
            suzuri_line::init(cx);
            init(cx);
            let cancel = editor::actions::Cancel;
            cx.bind_keys([gpui::KeyBinding::new("escape", cancel, Some("Editor"))]);
        });
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(
            path!("/notes"),
            json!({ "Intervals.md": source, "Other.txt": "Plain text", "Intervals.qmd": source }),
        )
        .await;
        Self::window(fs, cx).await
    }

    async fn window(fs: Arc<FakeFs>, cx: &mut TestAppContext) -> (Self, &mut VisualTestContext) {
        Self::started(fs, false, cx).await
    }

    /// With `is_grammar_late` the note is drawn before it can be told what is in it, as when the
    /// app has just been started.
    async fn started(
        fs: Arc<FakeFs>,
        is_grammar_late: bool,
        cx: &mut TestAppContext,
    ) -> (Self, &mut VisualTestContext) {
        let project = Project::test(fs.clone(), [path!("/notes").as_ref()], cx).await;
        let (root, cx) =
            cx.add_window_view(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
        let workspace = root.read_with(cx, |root, _| root.workspace().clone());
        let add_grammars = |cx: &mut VisualTestContext| {
            project.read_with(cx, |project, _| {
                project.languages().add(language::markdown_lang());
                project.languages().add(Arc::new(language::Language::new(
                    language::LanguageConfig {
                        name: "Markdown-Inline".into(),
                        hidden: true,
                        ..Default::default()
                    },
                    Some(tree_sitter_md::INLINE_LANGUAGE.into()),
                )));
            });
        };
        if !is_grammar_late {
            add_grammars(cx);
        }
        let note = workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.open_abs_path(
                    PathBuf::from(path!("/notes/Intervals.md")),
                    Default::default(),
                    window,
                    cx,
                )
            })
            .await
            .unwrap()
            .downcast::<Editor>()
            .unwrap();
        cx.update(|window, _| window.resize(size(px(900.), px(650.))));
        draw(cx);
        let mut drew_unparsed = false;
        if is_grammar_late {
            frames(cx);
            drew_unparsed = cx.debug_bounds("evening-words-away").is_some();
            add_grammars(cx);
            frames(cx);
        }
        (
            Self {
                fs,
                workspace,
                note,
                drew_unparsed,
            },
            cx,
        )
    }

    fn evening(&self, cx: &mut VisualTestContext) -> Option<Entity<Evening>> {
        self.workspace
            .read_with(cx, |workspace, cx| workspace.active_modal(cx))
    }

    fn at(&self, row: u32, cx: &mut VisualTestContext) {
        self.note.update_in(cx, |note, window, cx| {
            note.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
                selections.select_ranges([Point::new(row, 2)..Point::new(row, 2)])
            });
        });
        draw(cx);
    }

    fn words(&self, cx: &mut VisualTestContext) -> Option<String> {
        self.note.read_with(cx, |note, cx| note.evening_place(cx).1)
    }
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.simulate_next_frame(cx);
        window.refresh();
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
}

fn release(key: &'static str, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.dispatch_event(
            PlatformInput::KeyUp(KeyUpEvent {
                keystroke: Keystroke::parse(key).unwrap(),
            }),
            cx,
        );
    });
}

#[gpui::test]
async fn evening_takes_keys_until_the_page_is_back(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.at(4, cx);
    cx.dispatch_action(GoodNight);
    draw(cx);
    assert!(desk.evening(cx).is_some());
    cx.simulate_input("scratch");
    cx.simulate_keystrokes("escape");
    draw(cx);
    assert!(desk.evening(cx).is_none());
    assert_eq!(desk.words(cx), None);

    cx.dispatch_action(GoodNight);
    draw(cx);
    cx.simulate_input("compare the slopes");
    cx.simulate_keystrokes("enter");
    assert_eq!(desk.words(cx).as_deref(), Some("compare the slopes"));
    cx.simulate_keystrokes("escape");
    draw(cx);
    assert_eq!(desk.words(cx), None);
    assert!(desk.evening(cx).is_some());
    cx.simulate_input(" first");
    cx.simulate_keystrokes("enter enter");
    draw(cx);
    assert!(
        desk.evening(cx)
            .unwrap()
            .read_with(cx, |evening, _| matches!(evening.phase, Phase::Dark))
    );
    cx.simulate_keystrokes("x");
    release("x", cx);
    cx.executor().advance_clock(CROSS_FADE);
    draw(cx);
    assert!(desk.evening(cx).is_none());
    assert_eq!(desk.words(cx).as_deref(), Some("compare the slopes first"));
    assert_eq!(desk.note.read_with(cx, |note, cx| note.text(cx)), NOTE);
}

#[gpui::test]
async fn evening_with_empty_words_is_still_and_has_a_line(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    cx.update(|_, cx| cx.set_reduce_motion(true));
    desk.at(4, cx);
    cx.dispatch_action(GoodNight);
    draw(cx);
    cx.simulate_keystrokes("enter");
    cx.executor().advance_clock(CROSS_FADE);
    draw(cx);
    let evening = desk.evening(cx).unwrap();
    assert!(evening.read_with(cx, |evening, _| matches!(evening.phase, Phase::Dark)));
    assert_eq!(cx.update(|window, cx| window.simulate_next_frame(cx)), 0);
    desk.note.read_with(cx, |note, cx| {
        let (line, words) = note.evening_place(cx);
        let text = note.buffer().read(cx).snapshot(cx);
        assert_eq!(line.unwrap().find(&text).unwrap().row, 4);
        assert!(words.is_none());
        assert_eq!(note.text(cx), NOTE);
    });
    cx.simulate_keystrokes("escape");
    release("escape", cx);
    cx.executor().advance_clock(CROSS_FADE);
    draw(cx);
    assert!(desk.evening(cx).is_none());
}

#[gpui::test]
async fn evening_chooses_attention_or_the_sheet_edge(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.at(4, cx);
    let row = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let line = evening_line(&desk.note, cx).unwrap();
            let text = desk.note.read(cx).buffer().read(cx).snapshot(cx);
            line.range.start.to_point(&text).row
        })
    };
    assert_eq!(row(cx), 4);

    cx.dispatch_action(ToggleReadingMode);
    draw(cx);
    cx.dispatch_action(ToggleSheet);
    draw(cx);
    assert_eq!(row(cx), 4);
    desk.at(2, cx);
    assert_eq!(row(cx), 4);
    cx.dispatch_action(GoodNight);
    draw(cx);
    assert!(desk.evening(cx).is_some());
    cx.simulate_keystrokes("escape");
    draw(cx);

    cx.dispatch_action(ToggleLivePreview);
    draw(cx);
    cx.dispatch_action(GoodNight);
    draw(cx);
    assert!(
        desk.evening(cx).is_some(),
        "a Markdown source view can say good night too"
    );

    desk.workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.open_abs_path(
                PathBuf::from(path!("/notes/Other.txt")),
                Default::default(),
                window,
                cx,
            )
        })
        .await
        .unwrap();
    draw(cx);
    assert!(desk.evening(cx).is_none());
    cx.dispatch_action(GoodNight);
    draw(cx);
    assert!(desk.evening(cx).is_none(), "Good Night is for Markdown");
}

#[gpui::test]
async fn evening_survives_window_activation_changes(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.at(4, cx);
    let reactivate = |cx: &mut VisualTestContext| {
        cx.deactivate_window();
        draw(cx);
        cx.update(|window, _| {
            assert!(!window.is_window_active());
            window.activate_window();
        });
        draw(cx);
        cx.update(|window, _| assert!(window.is_window_active()));
    };
    cx.dispatch_action(GoodNight);
    draw(cx);
    cx.simulate_input("compare");
    reactivate(cx);
    let evening = desk.evening(cx).unwrap();
    evening.read_with(cx, |evening, cx| {
        assert!(matches!(evening.phase, Phase::Asking));
        assert_eq!(evening.input.read(cx).text(cx), "compare");
    });

    cx.simulate_input(" the slopes");
    cx.simulate_keystrokes("enter enter");
    draw(cx);
    reactivate(cx);
    evening.read_with(cx, |evening, _| {
        assert!(matches!(evening.phase, Phase::Dark))
    });

    cx.simulate_keystrokes("x");
    cx.deactivate_window();
    draw(cx);
    evening.read_with(cx, |evening, _| {
        assert!(matches!(evening.phase, Phase::Returning(_)))
    });
    cx.update(|window, _| window.activate_window());
    draw(cx);
    evening.read_with(cx, |evening, _| {
        assert!(matches!(evening.phase, Phase::Returning(_)))
    });
    cx.executor().advance_clock(CROSS_FADE);
    draw(cx);
    assert!(desk.evening(cx).is_none());
    assert_eq!(desk.words(cx).as_deref(), Some("compare the slopes"));
    assert_eq!(desk.note.read_with(cx, |note, cx| note.text(cx)), NOTE);
}

#[gpui::test]
async fn evening_stays_dark_when_the_file_changes(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.at(4, cx);
    cx.dispatch_action(GoodNight);
    draw(cx);
    cx.simulate_keystrokes("enter enter");
    draw(cx);
    let file = std::path::Path::new(path!("/notes/Intervals.md"));
    let moved = format!("New introduction.\n\n{NOTE}");
    desk.fs
        .save(file, &moved.clone().into(), Default::default())
        .await
        .unwrap();
    draw(cx);
    let evening = desk.evening(cx).unwrap();
    evening.read_with(cx, |evening, cx| {
        assert!(matches!(evening.phase, Phase::Dark));
        let note = desk.note.read(cx);
        assert_eq!(note.text(cx), moved);
        let text = note.buffer().read(cx).snapshot(cx);
        assert_eq!(
            evening
                .paper
                .line()
                .unwrap()
                .range
                .start
                .to_point(&text)
                .row,
            6
        );
    });

    let removed = moved.replace("Compare the two readings.\n\n", "");
    desk.fs
        .save(file, &removed.clone().into(), Default::default())
        .await
        .unwrap();
    draw(cx);
    assert!(desk.evening(cx).is_some());
    evening.read_with(cx, |evening, cx| {
        assert!(matches!(evening.phase, Phase::Dark));
        assert!(evening.paper.line().is_none());
        assert_eq!(desk.note.read(cx).text(cx), removed);
    });
}

fn pen_is_drawn(cx: &mut VisualTestContext) -> bool {
    use theme::ActiveTheme as _;
    cx.update(|window, cx| {
        let pen = cx.theme().colors().text_accent.opacity(0.85);
        window.painted_quads().iter().any(|quad| {
            quad.background == pen.into()
                && quad.bounds.size.height == px(2.).scale(window.scale_factor())
        })
    })
}

impl Desk {
    async fn open(&self, name: &str, cx: &mut VisualTestContext) -> Entity<Editor> {
        self.workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.open_abs_path(PathBuf::from(name), Default::default(), window, cx)
            })
            .await
            .unwrap()
            .downcast::<Editor>()
            .unwrap()
    }

    async fn close(&self, cx: &mut VisualTestContext) {
        self.workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.active_pane().update(cx, |pane, cx| {
                    pane.close_active_item(&workspace::CloseActiveItem::default(), window, cx)
                })
            })
            .await
            .unwrap();
        cx.run_until_parked();
    }

    fn keep_words(&self, cx: &mut VisualTestContext) {
        self.at(4, cx);
        self.note.update_in(cx, |note, window, cx| {
            let text = note.buffer().read(cx).snapshot(cx);
            let line = Spot::new(Point::new(4, 2), &text);
            note.set_evening_place(Some(line), Some("Check the sum.".into()), window, cx);
        });
    }
}

#[gpui::test]
async fn morning_fades_but_leaves_the_words_until_something_is_written(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    assert!(!pen_is_drawn(cx));
    desk.keep_words(cx);
    desk.close(cx).await;
    let note = desk.open(path!("/notes/Intervals.md"), cx).await;
    draw(cx);
    assert!(pen_is_drawn(cx));

    cx.executor().advance_clock(Duration::from_secs(4));
    draw(cx);
    assert!(!pen_is_drawn(cx));
    assert_eq!(cx.update(|window, cx| window.simulate_next_frame(cx)), 0);

    cx.update(|_, cx| {
        cx.bind_keys([gpui::KeyBinding::new(
            "left",
            editor::actions::MoveLeft,
            None,
        )])
    });
    cx.simulate_keystrokes("left");
    cx.executor().advance_clock(Duration::from_millis(120));
    draw(cx);
    assert_eq!(
        note.read_with(cx, |note, cx| note.note_work(cx).words)
            .as_deref(),
        Some("Check the sum.")
    );
    cx.simulate_keystrokes("x");
    assert_eq!(
        note.read_with(cx, |note, cx| note.text(cx)),
        NOTE.replacen("Compare", "Cxompare", 1)
    );
    assert_eq!(
        note.read_with(cx, |note, cx| note.note_work(cx).words),
        None
    );
}

#[gpui::test]
async fn morning_opens_twice_but_does_not_restart_when_a_tab_is_selected(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.keep_words(cx);
    desk.close(cx).await;
    let note = desk.open(path!("/notes/Intervals.md"), cx).await;
    draw(cx);
    assert!(pen_is_drawn(cx));
    desk.open(path!("/notes/Other.txt"), cx).await;
    let same_note = desk.open(path!("/notes/Intervals.md"), cx).await;
    assert_eq!(same_note.entity_id(), note.entity_id());
    draw(cx);
    assert!(!pen_is_drawn(cx));
    desk.close(cx).await;
    let reopened = desk.open(path!("/notes/Intervals.md"), cx).await;
    assert_ne!(reopened.entity_id(), note.entity_id());
    draw(cx);
    assert!(pen_is_drawn(cx));
    cx.simulate_keystrokes("x");
    assert_eq!(
        reopened.read_with(cx, |note, cx| note.text(cx)),
        NOTE.replacen("Compare", "Coxmpare", 1)
    );
}

#[gpui::test]
async fn morning_restores_the_sheet_before_drawing_and_covers_more_if_the_line_went(
    cx: &mut TestAppContext,
) {
    let (desk, cx) = Desk::new(cx).await;
    desk.at(4, cx);
    cx.dispatch_action(ToggleSheet);
    draw(cx);
    let covered = |note: &Entity<Editor>, cx: &mut VisualTestContext| {
        note.update_in(cx, |note, _, cx| {
            markdown_live_preview::covered_from(note, cx)
        })
    };
    assert_eq!(covered(&desk.note, cx), Some(Point::new(6, 0)));
    desk.close(cx).await;
    let reopened = desk.open(path!("/notes/Intervals.md"), cx).await;
    assert_eq!(covered(&reopened, cx), Some(Point::new(6, 0)));
    assert!(reopened.read_with(cx, |note, _| {
        !note
            .drawn_text()
            .unwrap()
            .snapshot()
            .text()
            .contains("Leave the last one")
    }));

    desk.close(cx).await;
    desk.fs
        .insert_file(
            path!("/notes/Intervals.md"),
            NOTE.replace("Compare the two readings.\n\n", "")
                .into_bytes(),
        )
        .await;
    cx.run_until_parked();
    let reopened = desk.open(path!("/notes/Intervals.md"), cx).await;
    assert_eq!(covered(&reopened, cx), Some(Point::new(4, 0)));
    cx.dispatch_action(ToggleSheet);
    draw(cx);
    assert_eq!(covered(&reopened, cx), None);
    desk.close(cx).await;
    let reopened = desk.open(path!("/notes/Intervals.md"), cx).await;
    assert_eq!(covered(&reopened, cx), None);
}

#[gpui::test]
async fn morning_cost_of_opening_a_long_note(cx: &mut TestAppContext) {
    let source = (0..5_000)
        .map(|index| format!("Paragraph {index} from a long notebook.\n\n"))
        .collect::<String>();
    let (desk, cx) = Desk::with_note(&source, cx).await;
    let mut notes = [Vec::new(), Vec::new()];
    let mut note = desk.note.clone();
    for _ in 0..3 {
        for (marked, times) in notes.iter_mut().enumerate() {
            note.update_in(cx, |note, window, cx| {
                let text = note.buffer().read(cx).snapshot(cx);
                let work = (marked != 0).then(|| Spot::new(Point::new(4, 0), &text));
                note.set_evening_place(work, None, window, cx);
            });
            desk.close(cx).await;
            let start = Instant::now();
            note = desk.open(path!("/notes/Intervals.md"), cx).await;
            draw(cx);
            times.push(start.elapsed());
            assert_eq!(pen_is_drawn(cx), marked != 0);
        }
    }
    for times in &mut notes {
        times.sort();
    }
    println!(
        "Morning 10,000 rows, median warm reopen and draw: {:?} without work, {:?} with work",
        notes[0][1], notes[1][1]
    );
}

#[gpui::test]
async fn morning_keeps_the_first_piece_visible_after_a_rewrite(cx: &mut TestAppContext) {
    const WITH_TITLE: &str = "---\ntopic: minerals\n---\n# Stone samples\nThe later observation.\n";
    const WITH_PARAGRAPH: &str =
        "Stone samples were laid out.\nEach had its label.\n\nThe later observation.\n";
    const ONLY_TITLE: &str = "# Field sketches\n";
    const ORIGINAL_WITH_FORMULA: &str = r"# Intervals

Measure the first interval.

$$
\begin{aligned}
a &= b \\
  &= \frac{c}{d} \\
  &= e
\end{aligned}
$$

The closing observation.
";
    let (desk, cx) = Desk::with_note(ORIGINAL_WITH_FORMULA, cx).await;
    let path = path!("/notes/Intervals.md");
    let covered = |note: &Entity<Editor>, cx: &mut VisualTestContext| {
        note.update_in(cx, |note, _, cx| {
            markdown_live_preview::covered_from(note, cx)
        })
    };
    let rendered = |note: &Entity<Editor>, cx: &mut VisualTestContext| {
        note.read_with(cx, |note, _| note.drawn_text().unwrap().snapshot().text())
    };
    cx.update(|_, cx| {
        cx.bind_keys([gpui::KeyBinding::new(
            "escape",
            editor::actions::Cancel,
            None,
        )])
    });

    for (row, first_hidden, replacement, covered_on_reopen) in
        [(2, 4, WITH_TITLE, 4), (6, 7, WITH_PARAGRAPH, 3)]
    {
        let note = desk.open(path, cx).await;
        note.update_in(cx, |note, window, cx| {
            // The sheet of the round before is remembered with the note.
            markdown_live_preview::uncover_below(note, window, cx);
            note.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
                let position = Point::new(row, 2);
                selections.select_ranges([position..position]);
            });
        });
        draw(cx);
        cx.dispatch_action(ToggleSheet);
        draw(cx);
        assert_eq!(covered(&note, cx).unwrap().row, first_hidden);
        desk.close(cx).await;
        desk.fs
            .insert_file(path, replacement.as_bytes().to_vec())
            .await;
        cx.run_until_parked();

        let rewritten = desk.open(path, cx).await;
        assert_eq!(
            covered(&rewritten, cx),
            Some(Point::new(covered_on_reopen, 0))
        );
        let first_frame = rendered(&rewritten, cx);
        assert!(first_frame.contains("Stone samples"));
        assert!(!first_frame.contains("The later observation."));

        cx.simulate_keystrokes("escape");
        draw(cx);
        assert_eq!(covered(&rewritten, cx), None);
        assert!(rendered(&rewritten, cx).contains("The later observation."));

        cx.dispatch_action(ToggleSheet);
        draw(cx);
        assert!(covered(&rewritten, cx).is_some());
        desk.close(cx).await;
        desk.fs
            .insert_file(path, ONLY_TITLE.as_bytes().to_vec())
            .await;
        cx.run_until_parked();
        let short = desk.open(path, cx).await;
        assert_eq!(covered(&short, cx), None);
        assert!(rendered(&short, cx).contains("Field sketches"));

        desk.close(cx).await;
        desk.fs
            .insert_file(path, ORIGINAL_WITH_FORMULA.as_bytes().to_vec())
            .await;
        cx.run_until_parked();
    }
}

/// Keeps the last line off the page, as an exam does.
fn keep_off(note: &Entity<Editor>, cx: &mut VisualTestContext) {
    note.update_in(cx, |note, window, cx| {
        let text = note.buffer().read(cx).snapshot(cx);
        let hidden = text.anchor_before(Point::new(6, 0))..text.anchor_after(text.len());
        markdown_live_preview::lay_cover(
            note,
            markdown_live_preview::CoverOf::Exam,
            markdown_live_preview::Cover::parts(vec![hidden], vec![]),
            window,
            cx,
        );
    });
    draw(cx);
}

#[gpui::test]
async fn evening_does_not_come_while_a_part_is_kept_off_the_page(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.at(4, cx);
    keep_off(&desk.note, cx);
    cx.dispatch_action(GoodNight);
    draw(cx);
    assert!(desk.evening(cx).is_none());
}

#[gpui::test]
async fn a_sheet_of_ones_own_is_kept_and_a_lent_one_is_not(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let covered = |note: &Entity<Editor>, cx: &mut VisualTestContext| {
        note.update_in(cx, |note, _, cx| {
            markdown_live_preview::covered_from(note, cx)
        })
    };
    // Laid by another, as an exam lays it over a question that comes back.
    desk.note.update_in(cx, |note, window, cx| {
        let text = note.buffer().read(cx).snapshot(cx);
        let from = text.anchor_after(Point::new(4, 0));
        let below = text.anchor_before(Point::new(4, 0));
        markdown_live_preview::show_and_cover_below(note, from, below, window, cx);
    });
    draw(cx);
    assert!(covered(&desk.note, cx).is_some());
    desk.close(cx).await;
    let note = desk.open(path!("/notes/Intervals.md"), cx).await;
    assert_eq!(covered(&note, cx), None);

    cx.dispatch_action(ToggleSheet);
    draw(cx);
    assert!(covered(&note, cx).is_some());
    desk.close(cx).await;
    let note = desk.open(path!("/notes/Intervals.md"), cx).await;
    assert!(covered(&note, cx).is_some());

    // An exam that goes on when the note is opened takes the page from it.
    keep_off(&note, cx);
    assert_eq!(covered(&note, cx), None);
}

const DERIVATION: &str = r"# Beam

**Step 1.** Take the moment of the load about the wall:

$$
M = F L
$$

**Step 2.** The outer fibre is half the height of the section away from the axis:

$$
c = \frac{h}{2}
$$

**Step 3.** Insert both into the bending formula:

$$
\sigma = \frac{M c}{I}
$$

The end.
";

/// Good Night on the second step of a derivation that is read.
async fn good_night_in_the_book(
    width: f32,
    cx: &mut TestAppContext,
) -> (
    Vec<Bounds<Pixels>>,
    Bounds<Pixels>,
    Bounds<Pixels>,
    Pixels,
    Entity<Evening>,
    &mut VisualTestContext,
) {
    let (desk, cx) = Desk::with_note(DERIVATION, cx).await;
    cx.simulate_resize(size(px(width), px(800.)));
    cx.dispatch_action(ToggleReadingMode);
    for _ in 0..6 {
        draw(cx);
    }
    desk.note.update_in(cx, |note, window, cx| {
        let text = note.buffer().read(cx).snapshot(cx);
        let start = text.text().find("outer fibre").expect("it is in the note");
        let range = MultiBufferOffset(start)..MultiBufferOffset(start + 5);
        note.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
            selections.select_ranges([range])
        });
    });
    draw(cx);
    let (on_page, lit_bottom) = cx.update(|_, cx| {
        let text = desk.note.read(cx).buffer().read(cx).snapshot(cx);
        let rows = |words: &str| {
            let start = text.text().find(words).expect("it is in the note");
            let range = text.anchor_after(MultiBufferOffset(start))
                ..text.anchor_before(MultiBufferOffset(start + words.len()));
            text_on_page(&desk.note, &range, cx)
                .into_iter()
                .map(|row| row.words.bounds)
                .collect::<Vec<_>>()
        };
        let mut on_page =
            rows("The outer fibre is half the height of the section away from the axis:");
        assert!(on_page.len() > 1, "the reason has two rows: {on_page:?}");
        on_page.extend(rows("Insert both into the bending formula:"));
        let formulas = formulas_on_page(&desk.note, cx);
        // How far down the reason of the lit step and its formula reach.
        let reason = rows("The outer fibre is half the height of the section away from the axis:");
        let mut lit_bottom = px(0.);
        for row in &reason {
            lit_bottom = lit_bottom.max(row.bottom());
        }
        for formula in &formulas {
            let picture = formula.picture;
            if reason
                .iter()
                .any(|row| row.top() < picture.bottom() && picture.top() < row.bottom())
            {
                lit_bottom = lit_bottom.max(picture.bottom());
            }
        }
        on_page.extend(formulas.iter().map(|formula| formula.picture));
        (on_page, lit_bottom)
    });
    cx.dispatch_action(GoodNight);
    draw(cx);
    let evening = desk.evening(cx).expect("the evening comes");
    let (field, window) = cx.update(|window, cx| {
        let input = &evening.read(cx).input;
        let field = input.read(cx).drawn_text().expect("it is drawn").bounds();
        (
            field,
            Bounds::new(Default::default(), window.viewport_size()),
        )
    });
    (on_page, field, window, lit_bottom, evening, cx)
}

#[gpui::test]
async fn evening_words_cover_nothing_of_a_step(cx: &mut TestAppContext) {
    let (on_page, field, window, _, evening, cx) = good_night_in_the_book(1600., cx).await;
    assert!(field.intersects(&window), "{field:?}");
    for bounds in &on_page {
        assert!(!field.intersects(bounds), "{field:?} on {bounds:?}");
    }
    // Nor is what comes next faded, as long as the words lie beside the step.
    let note = evening.read_with(cx, |evening, _| evening.note.upgrade());
    let note = note.expect("the note is open");
    let next = "Insert both into the bending formula:";
    frames(cx);
    let in_the_evening = is_faded(&rows_of(&note, next, cx), cx);
    cx.simulate_input("the middle");
    cx.simulate_keystrokes("enter enter");
    draw(cx);
    let workspace = cx.update(|window, _| window.root::<MultiWorkspace>().flatten());
    let workspace = workspace
        .expect("it is the window")
        .read_with(cx, |root, _| root.workspace().clone());
    workspace.update_in(cx, |workspace, window, cx| workspace.hide_modal(window, cx));
    frames(cx);
    assert!(cx.debug_bounds("evening-words-away").is_some());
    let in_the_morning = is_faded(&rows_of(&note, next, cx), cx);
    assert_eq!((in_the_evening, in_the_morning), (false, false));
}

/// Whether a fade, which is the one thing of two colors, lies over any of `rows`.
fn is_faded(rows: &[Bounds<Pixels>], cx: &mut VisualTestContext) -> bool {
    assert!(!rows.is_empty(), "what is looked at is on the page");
    cx.update(|window, _| {
        let scale = window.scale_factor();
        window.painted_quads().iter().any(|quad| {
            let shown = quad.bounds.intersect(&quad.content_mask.bounds);
            quad.background.as_solid().is_none()
                && rows.iter().any(|row| shown.intersects(&row.scale(scale)))
        })
    })
}

#[gpui::test]
async fn evening_without_room_still_shows_what_is_typed(cx: &mut TestAppContext) {
    let (_, _, window, lit_bottom, evening, cx) = good_night_in_the_book(900., cx).await;
    cx.simulate_input("what holds it up in the middle of the night");
    frames(cx);
    let input = evening.read_with(cx, |evening, _| evening.input.clone());
    let (field, caret) = input.update(cx, |input, _| {
        let text = input.drawn_text().expect("it is drawn");
        let caret = input.selections.newest_anchor().head();
        let row = caret.to_display_point(text.snapshot()).row();
        (text.bounds(), text.row_bounds(row).expect("in sight"))
    });
    assert!(input.read_with(cx, |input, cx| input.text(cx).ends_with("night")));
    for bounds in [field, caret] {
        assert!(bounds.top() >= window.top() && bounds.bottom() <= window.bottom());
        assert!(bounds.left() >= window.left() && bounds.right() <= window.right());
    }
    assert!(field.top() >= lit_bottom, "{field:?} {lit_bottom:?}");
    // And in room of their own: what is next has made way.
    let note = evening.read_with(cx, |evening, _| evening.note.upgrade());
    let note = note.expect("the note is open");
    let next = rows_of(&note, "Insert both into the bending formula:", cx);
    assert!(
        next.iter().all(|row| row.top() >= field.bottom()),
        "{field:?} on {next:?}"
    );
}

/// The rows on the page of `words`, which are in the note.
fn rows_of(note: &Entity<Editor>, words: &str, cx: &mut VisualTestContext) -> Vec<Bounds<Pixels>> {
    cx.update(|_, cx| {
        let text = note.read(cx).buffer().read(cx).snapshot(cx);
        let start = text.text().find(words).expect("it is in the note");
        let range = text.anchor_after(MultiBufferOffset(start))
            ..text.anchor_before(MultiBufferOffset(start + words.len()));
        let rows = text_on_page(note, &range, cx).into_iter();
        rows.map(|row| row.words.bounds).collect()
    })
}

fn frames(cx: &mut VisualTestContext) {
    for _ in 0..4 {
        draw(cx);
    }
}

fn has_room(note: &Entity<Editor>, cx: &mut VisualTestContext) -> bool {
    note.read_with(cx, |note, cx| note.opening(cx)).is_some()
}

#[gpui::test]
async fn evening_has_room_of_its_own_under_the_line(cx: &mut TestAppContext) {
    const NEXT: &str = "Compare the two readings.";
    let (desk, cx) = Desk::new(cx).await;
    desk.at(2, cx);
    let was = rows_of(&desk.note, NEXT, cx);
    // A handle that is kept would keep the evening, and its ear for keys, for longer than it is
    // there.
    {
        cx.dispatch_action(GoodNight);
        frames(cx);
        let evening = desk.evening(cx).expect("the evening comes");
        let input = evening.read_with(cx, |evening, _| evening.input.clone());
        let field = |cx: &mut VisualTestContext| {
            input.update(cx, |input, _| input.drawn_text().expect("drawn").bounds())
        };
        let next = rows_of(&desk.note, NEXT, cx);
        let shown = field(cx);
        assert!(next[0].top() >= shown.bottom(), "{shown:?} on {next:?}");

        // And as high as what is typed gets.
        cx.simulate_input(&"and then the other one ".repeat(30));
        frames(cx);
        let grown = field(cx);
        assert!(grown.size.height > shown.size.height);
        let next = rows_of(&desk.note, NEXT, cx);
        assert!(next[0].top() >= grown.bottom(), "{grown:?} on {next:?}");
    }
    cx.simulate_keystrokes("escape");
    frames(cx);
    assert!(!has_room(&desk.note, cx));
    assert_eq!(rows_of(&desk.note, NEXT, cx), was);

    // The words that stay for the night keep their room until they go.
    cx.dispatch_action(GoodNight);
    draw(cx);
    cx.simulate_input("check the sum");
    cx.simulate_keystrokes("enter enter");
    draw(cx);
    cx.simulate_keystrokes("x");
    release("x", cx);
    cx.executor().advance_clock(CROSS_FADE);
    frames(cx);
    assert_eq!(desk.words(cx).as_deref(), Some("check the sum"));
    assert!(desk.evening(cx).is_none());
    assert!(has_room(&desk.note, cx));
    assert!(rows_of(&desk.note, NEXT, cx)[0].top() > was[0].top());

    cx.simulate_keystrokes("escape");
    frames(cx);
    assert!(!has_room(&desk.note, cx));
    assert_eq!(rows_of(&desk.note, NEXT, cx), was);
}

#[gpui::test]
async fn morning_words_have_room_of_their_own(cx: &mut TestAppContext) {
    const NEXT: &str = "Leave the last one for later.";
    let (desk, cx) = Desk::new(cx).await;
    desk.keep_words(cx);
    let was = rows_of(&desk.note, NEXT, cx);
    desk.close(cx).await;
    let note = desk.open(path!("/notes/Intervals.md"), cx).await;
    frames(cx);
    assert!(has_room(&note, cx));
    let next = rows_of(&note, NEXT, cx);
    // The words and the day under them.
    let line = was[0].size.height;
    assert!(
        next[0].top() - was[0].top() > line * 1.5,
        "{was:?} {next:?}"
    );

    cx.simulate_keystrokes("escape");
    cx.executor().advance_clock(Duration::from_millis(120));
    frames(cx);
    assert!(!has_room(&note, cx));
    assert_eq!(rows_of(&note, NEXT, cx), was);
}

const KEYMAPS: [&str; 3] = [
    "keymaps/default-linux.json",
    "keymaps/default-windows.json",
    "keymaps/default-macos.json",
];

fn use_keys(path: &str, cx: &mut VisualTestContext) {
    cx.update(|_, cx| {
        let keys = settings::KeymapFile::load_asset_allow_partial_failure(path, cx)
            .expect("the shipped keymap");
        cx.clear_key_bindings();
        cx.bind_keys(keys);
    });
    draw(cx);
}

fn workspace_keys(path: &str) -> [&'static str; 6] {
    if path.contains("macos") {
        ["cmd-e", "cmd-n", "cmd-w", "ctrl-tab", "f9", "cmd-p"]
    } else {
        ["ctrl-e", "ctrl-n", "ctrl-w", "ctrl-tab", "f9", "ctrl-p"]
    }
}

#[gpui::test]
async fn study_keys_leave_the_evening_draft_in_place(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.at(4, cx);
    for path in KEYMAPS {
        use_keys(path, cx);
        cx.dispatch_action(GoodNight);
        draw(cx);
        cx.simulate_keystrokes("a b");
        let evening = desk.evening(cx).expect("the words are open");
        let [keys @ .., the_line] = workspace_keys(path);
        for key in keys {
            cx.simulate_keystrokes(key);
            draw(cx);
            assert_eq!(desk.evening(cx), Some(evening.clone()), "{path} {key}");
            assert!(
                cx.update(|window, cx| {
                    let input = &evening.read(cx).input;
                    input.focus_handle(cx).is_focused(window) && input.read(cx).text(cx) == "ab"
                }),
                "{path} {key}"
            );
        }

        // That key is for the line, and what was written is there when one comes back.
        drop(evening);
        cx.simulate_keystrokes(the_line);
        draw(cx);
        assert_eq!(desk.evening(cx), None, "{path}");
        assert!(cx.debug_bounds("the-line-foot").is_some(), "{path}");
        assert_eq!(desk.words(cx), None);
        cx.simulate_keystrokes("escape");
        for _ in 0..20 {
            cx.executor().advance_clock(Duration::from_millis(50));
            draw(cx);
        }
        let is_left = desk.workspace.update_in(cx, |workspace, window, cx| {
            !workspace.has_active_modal(window, cx)
        });
        assert!(is_left, "{path}");
        cx.dispatch_action(GoodNight);
        draw(cx);
        cx.simulate_keystrokes("c");
        let written = |cx: &mut VisualTestContext| {
            let evening = desk.evening(cx).expect("the words are open again");
            evening.read_with(cx, |evening, cx| evening.input.read(cx).text(cx))
        };
        assert_eq!(written(cx), "abc", "{path}");

        // Who leaves with Escape has given them up.
        cx.simulate_keystrokes("escape");
        draw(cx);
        cx.dispatch_action(GoodNight);
        draw(cx);
        assert_eq!(written(cx), "", "{path}");
        cx.simulate_keystrokes("escape");
        draw(cx);
    }
}

#[gpui::test]
async fn study_keys_leave_the_reminder_draft_in_place(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    for path in KEYMAPS {
        use_keys(path, cx);
        desk.at(4, cx);
        cx.simulate_keystrokes("shift-f7");
        draw(cx);
        assert!(
            cx.debug_bounds("mdlp-question-box").is_some(),
            "open the box with {path}"
        );
        cx.simulate_keystrokes("a b");
        draw(cx);
        let focus = cx.update(|window, cx| {
            assert!(
                window
                    .context_stack()
                    .iter()
                    .any(|context| context.contains("StudyDraft")),
                "{:?}",
                window.context_stack()
            );
            window.focused(cx).expect("the question has the keys")
        });
        for key in workspace_keys(path) {
            cx.simulate_keystrokes(key);
            draw(cx);
            assert!(
                cx.debug_bounds("mdlp-question-box").is_some()
                    && cx.update(|window, _| focus.is_focused(window)),
                "{path} {key}"
            );
        }
        cx.dispatch_action(editor::actions::SelectAll);
        cx.dispatch_action(editor::actions::Copy);
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some("ab"),
            "{path}"
        );
        cx.simulate_keystrokes("escape");
        draw(cx);
    }
}

#[gpui::test]
async fn study_keys_work_in_quarto_notes(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let note = desk.open(path!("/notes/Intervals.qmd"), cx).await;
    draw(cx);
    let covered = |cx: &mut VisualTestContext| {
        note.update(cx, |editor, cx| {
            markdown_live_preview::covered_from(editor, cx).is_some()
        })
    };
    for path in KEYMAPS {
        use_keys(path, cx);
        let read = if path.contains("macos") {
            "cmd-e"
        } else {
            "ctrl-e"
        };
        cx.simulate_keystrokes(read);
        draw(cx);
        assert!(
            note.read_with(cx, |editor, _| markdown_live_preview::reading::is_reading(
                editor
            )),
            "{path}"
        );
        cx.simulate_keystrokes("f7");
        draw(cx);
        assert!(covered(cx), "{path}");
        cx.simulate_keystrokes("f7");
        draw(cx);
        assert!(!covered(cx), "{path}");
        cx.simulate_keystrokes("shift-f7");
        draw(cx);
        assert!(cx.debug_bounds("mdlp-question-box").is_some(), "{path}");
        cx.simulate_keystrokes("escape");
        draw(cx);
        cx.simulate_keystrokes(read);
        draw(cx);
    }
}

#[gpui::test]
async fn the_words_stand_after_the_whole_of_a_list_item(cx: &mut TestAppContext) {
    let item = "Measure each of the intervals twice and compare the readings. ".repeat(5);
    let item = format!("{item}Keep them\n  in the table.");
    let note = format!("# Intervals\n\nTwo checks.\n\n- {item}\n- Write the sum.\n");
    let (desk, cx) = Desk::with_note(&note, cx).await;
    desk.note.update(cx, |note, _| note.set_soft_wrap());
    desk.at(4, cx);
    let narrow = |cx: &mut VisualTestContext| {
        cx.simulate_resize(size(px(490.), px(650.)));
        frames(cx);
    };
    {
        cx.dispatch_action(GoodNight);
        frames(cx);
        let evening = desk.evening(cx).expect("the evening comes");
        let input = evening.read_with(cx, |evening, _| evening.input.clone());
        narrow(cx);
        let rows = rows_of(&desk.note, &item, cx);
        assert!(rows.len() > 1, "{rows:?}");
        let is_after_the_item = |field: Bounds<Pixels>, cx: &mut VisualTestContext| {
            let rows = rows_of(&desk.note, &item, cx);
            let last = rows.last().expect("the item is drawn");
            let next = rows_of(&desk.note, "Write the sum.", cx);
            assert!(
                last.bottom() <= field.top() && field.bottom() <= next[0].top(),
                "{field:?} between {last:?} and {next:?}"
            );
            let together = rows
                .windows(2)
                .all(|pair| pair[1].top() - pair[0].bottom() < pair[0].size.height / 2.);
            assert!(together, "{rows:?}");
        };
        let field = |cx: &mut VisualTestContext| {
            input.read_with(cx, |input, _| input.drawn_text().expect("drawn").bounds())
        };
        let empty = field(cx);
        is_after_the_item(empty, cx);
        cx.simulate_input("Check each sum against the length of the whole interval.");
        frames(cx);
        let filled = field(cx);
        is_after_the_item(filled, cx);
    }
    cx.simulate_keystrokes("escape");
    frames(cx);
    cx.simulate_resize(size(px(900.), px(650.)));
    frames(cx);
    desk.keep_words(cx);
    desk.close(cx).await;
    let note = desk.open(path!("/notes/Intervals.md"), cx).await;
    note.update(cx, |note, _| note.set_soft_wrap());
    frames(cx);
    narrow(cx);
    let rows = rows_of(&note, &item, cx);
    let last = rows.last().expect("the item is drawn");
    let next = rows_of(&note, "Write the sum.", cx);
    assert!(
        next[0].top() - last.bottom() > last.size.height,
        "{last:?} and {next:?}"
    );
    assert!(rows[1].top() - rows[0].bottom() < rows[0].size.height);
}

/// A paragraph goes on over the lines of the note, up to a formula or the next item.
#[gpui::test]
async fn the_light_is_on_a_whole_paragraph(cx: &mut TestAppContext) {
    let source = "# Count\n\nRead the scale\nand write down\nwhat it says.\n\n1. Take the sum of\n   both readings.\n2. Put it in\n   $$\n   x = 3\n   $$\n   and look again.\n";
    let (desk, cx) = Desk::with_note(source, cx).await;
    for (row, lit) in [
        (3, "Read the scale\nand write down\nwhat it says."),
        (6, "1. Take the sum of\n   both readings."),
        (7, "1. Take the sum of\n   both readings."),
        (8, "2. Put it in"),
        (12, "and look again."),
    ] {
        desk.at(row, cx);
        let line = cx.update(|_, cx| {
            let line = evening_line(&desk.note, cx).expect("a line");
            let text = desk.note.read(cx).buffer().read(cx).snapshot(cx);
            text.text_for_range(line.range).collect::<String>()
        });
        assert_eq!(line.trim(), lit, "from line {row}");
    }
}

/// The page shows the start of a paragraph that was over its top, and the field after the end of
/// one that is longer than the page.
#[gpui::test]
async fn the_words_are_in_sight_after_a_long_paragraph(cx: &mut TestAppContext) {
    for lines in [8, 60] {
        let long = "Read the scale.\n".repeat(lines);
        let source = format!("Before it.\n\n{long}\n{}", "After it.\n\n".repeat(40));
        let (desk, cx) = Desk::with_note(&source, cx).await;
        desk.at(lines as u32, cx);
        desk.note.update_in(cx, |note, window, cx| {
            note.set_scroll_position(gpui::point(0., lines as f64 - 2.), window, cx);
        });
        frames(cx);
        cx.dispatch_action(GoodNight);
        frames(cx);
        cx.simulate_input("Check again.");
        frames(cx);
        let evening = desk.evening(cx).expect("the evening comes");
        let (field, page) = cx.update(|_, cx| {
            let input = evening.read(cx).input.read(cx);
            let page = desk.note.read(cx).drawn_text().expect("page").bounds();
            (input.drawn_text().expect("words").bounds(), page)
        });
        let rows = rows_of(&desk.note, long.trim_end(), cx);
        let last = rows.last().expect("its end is drawn");
        assert!(
            last.bottom() <= field.top() && field.bottom() <= page.bottom(),
            "{lines}: {field:?} after {last:?} in {page:?}"
        );
        let next = rows_of(&desk.note, "After it.", cx);
        assert!(next.first().is_none_or(|next| field.bottom() <= next.top()));
        if lines == 8 {
            assert!(rows[0].top() >= page.top(), "{rows:?}");
        }
        drop(evening);
        cx.simulate_keystrokes("escape");
        frames(cx);
    }
}

#[gpui::test]
async fn the_words_clear_formulas_tables_and_the_last_line(cx: &mut TestAppContext) {
    let source = "# Count\n\n$$\nx = 3\n$$\n\nAfter the sum.\n\n| Key | Count |\n| --- | --- |\n| a | 3 |\n\nAfter the table.\n\nOne last check.";
    let (desk, cx) = Desk::with_note(source, cx).await;
    for (row, next) in [
        (3, Some("After the sum.")),
        (10, Some("After the table.")),
        (14, None),
    ] {
        desk.at(row, cx);
        let line = cx.update(|_, cx| evening_line(&desk.note, cx).expect("a line"));
        cx.dispatch_action(GoodNight);
        frames(cx);
        cx.simulate_input("Check again.");
        frames(cx);
        let (lit, field, page) = cx.update(|_, cx| {
            let lit = markdown_live_preview::evening_line_bounds(&desk.note, &line, cx)
                .expect("still lit");
            let evening = desk
                .workspace
                .read(cx)
                .active_modal::<Evening>(cx)
                .expect("the evening comes");
            let input = evening.read(cx).input.read(cx);
            let page = desk.note.read(cx).drawn_text().expect("page").bounds();
            (lit, input.drawn_text().expect("words").bounds(), page)
        });
        assert!(
            field.top() >= lit.bottom() && field.bottom() <= page.bottom(),
            "{row}: {field:?} below {lit:?} in {page:?}"
        );
        if let Some(next) = next {
            assert!(field.bottom() <= rows_of(&desk.note, next, cx)[0].top());
        }
        cx.simulate_keystrokes("escape");
        frames(cx);
    }
}

#[gpui::test]
async fn the_words_bring_the_foot_of_the_page_into_sight(cx: &mut TestAppContext) {
    let source = "Read the scale.\n".repeat(60);
    let (desk, cx) = Desk::with_note(&source, cx).await;
    let row = desk.note.read_with(cx, |note, _| {
        let drawn = note.drawn_text().expect("page");
        drawn.visible_rows().end.0 - 2
    });
    desk.at(row, cx);
    let line = cx.update(|_, cx| evening_line(&desk.note, cx).expect("a line"));
    cx.dispatch_action(GoodNight);
    frames(cx);
    cx.simulate_input(&"Check each reading. ".repeat(20));
    frames(cx);
    let evening = desk.evening(cx).expect("the evening comes");
    cx.update(|_, cx| {
        let field = evening
            .read(cx)
            .input
            .read(cx)
            .drawn_text()
            .expect("words")
            .bounds();
        let bottom = desk
            .note
            .read(cx)
            .drawn_text()
            .expect("page")
            .bounds()
            .bottom();
        let lit = markdown_live_preview::evening_line_bounds(&desk.note, &line, cx).expect("lit");
        assert!(
            field.top() >= lit.bottom() && field.bottom() <= bottom,
            "{field:?} below {lit:?}, bottom {bottom:?}"
        );
    });
}

#[gpui::test]
async fn the_page_is_where_it_was_after_words_at_its_foot(cx: &mut TestAppContext) {
    let source = "Read the scale.\n".repeat(60);
    let (desk, cx) = Desk::with_note(&source, cx).await;
    let row = desk.note.read_with(cx, |note, _| {
        note.drawn_text().expect("page").visible_rows().end.0 - 2
    });
    desk.at(row, cx);
    let scrolled =
        |cx: &mut VisualTestContext| desk.note.update(cx, |note, cx| note.scroll_position(cx).y);
    let before = scrolled(cx);
    // Where the reader takes the page meanwhile, it stays.
    for taken_to in [None, Some(before + 9.)] {
        cx.dispatch_action(GoodNight);
        frames(cx);
        cx.simulate_input(&"Check each reading. ".repeat(20));
        frames(cx);
        assert!(scrolled(cx) > before);
        if let Some(y) = taken_to {
            desk.note.update_in(cx, |note, window, cx| {
                note.set_scroll_position(gpui::point(0., y), window, cx);
            });
            cx.simulate_input("And again.");
            frames(cx);
        }
        cx.simulate_keystrokes("escape");
        frames(cx);
        assert_eq!(scrolled(cx), taken_to.unwrap_or(before));
    }
}

#[gpui::test]
async fn the_words_lie_on_nothing_in_a_callout(cx: &mut TestAppContext) {
    let source = "# Box\n\n> [!note] Box\n> The first words.\n>\n> The second words.\n>\n> The third words.\n\nAfter the box.\n";
    let (desk, cx) = Desk::with_note(source, cx).await;
    cx.dispatch_action(ToggleReadingMode);
    frames(cx);
    let at = source.find("The first").expect("in the note");
    let line = cx.update(|_, cx| {
        let snapshot = desk.note.read(cx).buffer().read(cx).snapshot(cx);
        let at = snapshot.anchor_after(MultiBufferOffset(at));
        markdown_live_preview::evening_line_at(&desk.note, at, cx).expect("a line")
    });
    desk.workspace.update_in(cx, |workspace, window, cx| {
        let (note, handle) = (desk.note.clone(), cx.entity());
        workspace.toggle_modal(window, cx, move |window, cx| {
            let evening = Evening::new(note, line, handle, window, cx);
            evening.paper.settle_line();
            evening
        });
    });
    frames(cx);
    cx.simulate_input("Check it again.");
    frames(cx);
    let evening = desk.evening(cx).expect("the evening comes");
    let (field, next) = cx.update(|_, cx| {
        let snapshot = desk.note.read(cx).buffer().read(cx).snapshot(cx);
        let start = source.find("The second").expect("in the note");
        let at = snapshot.anchor_after(MultiBufferOffset(start));
        let next = markdown_live_preview::thing_containing(&desk.note, at..at, cx).expect("next");
        let next = markdown_live_preview::bounds_of(&desk.note, &next, cx).expect("on the page");
        let input = evening.read(cx).input.read(cx);
        (input.drawn_text().expect("words").bounds(), next)
    });
    assert!(field.bottom() <= next.top(), "{field:?} on {next:?}");
}

/// Stands for the tool that shows one step at a time over all of the page.
struct OverThePage(Rc<std::cell::Cell<bool>>);

impl markdown_live_preview::PageLayer for OverThePage {
    fn draw(
        &self,
        _: &editor::TextOverlayContext,
        _: &Entity<Editor>,
        _: &mut Window,
        _: &mut App,
    ) -> markdown_live_preview::LayerElements {
        Default::default()
    }

    fn dismiss(&self, _: &mut Window, _: &mut App) -> bool {
        self.0.take()
    }
}

#[gpui::test]
async fn the_evening_does_not_come_over_a_page_that_nobody_sees(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let is_open = Rc::new(std::cell::Cell::new(true));
    desk.note.update(cx, |note, cx| {
        let layer = Rc::new(OverThePage(is_open.clone()));
        set_page_layer(note, LayerOwner::Stand, Some(layer), cx);
    });
    cx.dispatch_action(GoodNight);
    draw(cx);
    assert!(desk.evening(cx).is_some());
    assert!(!is_open.get(), "what lay over the page is closed first");
}

/// The lit row and the field of the evening that is there.
fn row_and_field(desk: &Desk, cx: &mut VisualTestContext) -> (String, Bounds<Pixels>) {
    cx.update(|_, cx| {
        let evening = desk.workspace.read(cx).active_modal::<Evening>(cx);
        let evening = evening.expect("the evening comes").read(cx);
        let line = evening.paper.line().expect("a row").range;
        let text = desk.note.read(cx).buffer().read(cx).snapshot(cx);
        let field = evening.input.read(cx).drawn_text().expect("the field");
        let line = text.text_for_range(line).collect::<String>();
        (line.trim().to_string(), field.bounds())
    })
}

/// Moves the page so that `bounds` is where the eye is.
fn bring_to_the_eye(note: &Entity<Editor>, bounds: Bounds<Pixels>, cx: &mut VisualTestContext) {
    note.update_in(cx, |note, window, cx| {
        let page = note.drawn_text().expect("a page").bounds();
        let row = note.style(cx).text.line_height_in_pixels(window.rem_size());
        let eye = page.top() + page.size.height * 0.455;
        let map = note.display_snapshot(cx);
        let mut scroll = note.scroll_position(cx);
        let by = f64::from((bounds.center().y - eye) / row);
        scroll.y = map.row_after_visual_offset(scroll.y, by);
        note.set_scroll_position(scroll, window, cx);
    });
    frames(cx);
}

/// No row is chosen, and the eye is on a formula that is part of a list item.
#[gpui::test]
async fn the_words_clear_the_line_after_a_formula_in_a_list(cx: &mut TestAppContext) {
    let before = "Read the scale.\n\n".repeat(20);
    let after = "Write it down.\n\n".repeat(20);
    let source = format!(
        "# Count\n\n{before}1. Take both sums:\n   $$x = 3$$\n   $$y = \\frac{{4}}{{5}}$$\n2. Compare them.\n\n{after}"
    );
    let (desk, cx) = Desk::with_note(&source, cx).await;
    cx.dispatch_action(ToggleReadingMode);
    frames(cx);
    let item = rows_of_far(&desk.note, "Take both sums:", cx);
    bring_to_the_eye(&desk.note, item, cx);
    let formulas = cx.update(|_, cx| formulas_on_page(&desk.note, cx));
    bring_to_the_eye(&desk.note, formulas[1].picture, cx);

    cx.dispatch_action(GoodNight);
    frames(cx);
    let (row, field) = row_and_field(&desk, cx);
    assert_eq!(row, "$$y = \\frac{4}{5}$$");
    let next = rows_of(&desk.note, "Compare them.", cx)[0];
    assert!(field.bottom() <= next.top(), "{field:?} on {next:?}");
    let formulas = cx.update(|_, cx| formulas_on_page(&desk.note, cx));
    assert!(formulas[1].picture.bottom() <= field.top());
}

/// The first row of `words`, which need not be in sight yet.
fn rows_of_far(note: &Entity<Editor>, words: &str, cx: &mut VisualTestContext) -> Bounds<Pixels> {
    note.update_in(cx, |note, window, cx| {
        let text = note.buffer().read(cx).snapshot(cx);
        let start = MultiBufferOffset(text.text().find(words).expect("it is in the note"));
        let map = note.display_snapshot(cx);
        let row = start.to_display_point(&map).row();
        note.set_scroll_position(gpui::point(0., f64::from(row.0) - 3.), window, cx);
    });
    frames(cx);
    rows_of(note, words, cx)[0]
}

/// Whoever says good night from a line that has pushed the page apart was reading what stood in
/// the middle before.
#[gpui::test]
async fn the_evening_takes_the_row_of_the_page_as_it_is_now(cx: &mut TestAppContext) {
    let source = (1..60)
        .map(|row| format!("Row {row} of the count.\n\n"))
        .collect::<String>();
    let (desk, cx) = Desk::with_note(&source, cx).await;
    // So low that the page has to move for the words.
    cx.simulate_resize(size(px(620.), px(300.)));
    cx.dispatch_action(ToggleReadingMode);
    frames(cx);
    cx.dispatch_action(GoodNight);
    frames(cx);
    let words = "Check each reading. ".repeat(20);
    cx.simulate_input(&words);
    frames(cx);
    let read = row_and_field(&desk, cx);
    cx.simulate_keystrokes("escape");
    frames(cx);

    let opening = |height: Option<Pixels>, cx: &mut App| {
        desk.note.update(cx, |note, cx| {
            let text = note.buffer().read(cx).snapshot(cx);
            let top = text.anchor_after(MultiBufferOffset(0));
            note.set_opening(height.map(|height| (top, height)), cx);
        });
    };
    cx.update(|_, cx| opening(Some(px(150.)), cx));
    frames(cx);
    // The page is not drawn between the two.
    cx.update(|window, cx| {
        opening(None, cx);
        window.dispatch_action(Box::new(GoodNight), cx);
    });
    frames(cx);
    cx.simulate_input(&words);
    frames(cx);
    assert_eq!(row_and_field(&desk, cx), read);
    cx.simulate_keystrokes("escape");
    frames(cx);
    let scrolled = desk.note.update(cx, |note, cx| note.scroll_position(cx).y);
    assert_eq!(scrolled, 0.);
}

/// Under the field it says how to go on, and both can be clicked.
#[gpui::test]
async fn the_evening_says_how_to_go_on(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.at(2, cx);
    for width in [900., 420.] {
        cx.simulate_resize(size(px(width), px(650.)));
        frames(cx);
        cx.dispatch_action(GoodNight);
        frames(cx);
        let field = row_and_field(&desk, cx).1;
        let end = cx.debug_bounds("evening-end").expect("it is said");
        let back = cx.debug_bounds("evening-back").expect("it is said");
        let next = rows_of(&desk.note, "Compare the two readings.", cx)[0];
        assert!(field.bottom() <= end.top(), "{width}: {field:?} {end:?}");
        assert!(end.bottom() <= next.top() && back.bottom() <= next.top());
        assert!(back.right() <= px(width), "{width}: {back:?}");

        cx.simulate_click(back.center(), gpui::Modifiers::default());
        frames(cx);
        assert!(desk.evening(cx).is_none());
        assert_eq!(desk.words(cx), None);
        assert!(!has_room(&desk.note, cx));
    }

    cx.dispatch_action(GoodNight);
    frames(cx);
    cx.simulate_input("check the sum");
    frames(cx);
    let end = cx.debug_bounds("evening-end").expect("it is said");
    let next = rows_of(&desk.note, "Compare the two readings.", cx);
    cx.simulate_click(end.center(), gpui::Modifiers::default());
    frames(cx);
    assert_eq!(desk.words(cx).as_deref(), Some("check the sum"));
    assert!(cx.debug_bounds("evening-end").is_none());
    assert_eq!(rows_of(&desk.note, "Compare the two readings.", cx), next);
}

/// The page is read in another font than it is written in.
#[gpui::test]
async fn the_hint_has_the_font_of_the_page(cx: &mut TestAppContext) {
    use gpui::BorrowAppContext as _;

    let (desk, cx) = Desk::new(cx).await;
    cx.update(|_, cx| {
        cx.update_global(|store: &mut SettingsStore, cx| {
            store.update_user_settings(cx, |content| {
                let written = content.markdown_preview.get_or_insert_default();
                written.font_family = Some(settings::FontFamilyName("Written".into()));
                let page = content.markdown_live_preview.get_or_insert_default();
                let reading = page.reading.get_or_insert_default();
                reading.font_family = Some(settings::FontFamilyName("Read".into()));
            });
        });
    });
    for family in ["Written", "Read"] {
        cx.update(|_, cx| {
            let mut row = paper::Hint::row(&desk.note, cx);
            let of_hint = row.style().text.font_family.clone();
            assert_eq!(of_hint.as_deref(), Some(family));
            let (of_page, _) = markdown_live_preview::text_font(&desk.note, cx);
            assert_eq!(of_page.family.as_ref(), family);
        });
        cx.dispatch_action(ToggleReadingMode);
        draw(cx);
    }
}
