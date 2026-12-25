use std::{path::PathBuf, sync::Arc};

use editor::SelectionEffects;
use fs::{FakeFs, Fs as _};
use gpui::{KeyUpEvent, Keystroke, PlatformInput, TestAppContext, VisualTestContext, px, size};
use language::Point;
use markdown_live_preview::{ToggleLivePreview, ToggleSheet, reading::ToggleReadingMode};
use project::Project;
use serde_json::json;
use settings::SettingsStore;
use util::path;
use workspace::MultiWorkspace;

use super::*;

const NOTE: &str = "# Intervals\n\nMeasure the first interval.\n\nCompare the two readings.\n\nLeave the last one for later.\n";

struct Desk {
    fs: Arc<FakeFs>,
    workspace: Entity<Workspace>,
    note: Entity<Editor>,
}

impl Desk {
    async fn new(cx: &mut TestAppContext) -> (Self, &mut VisualTestContext) {
        cx.update(|cx| {
            zlog::init_test();
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            cx.set_global(db::AppDatabase::test_new());
            command_palette_hooks::init(cx);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            menu::init();
            editor::init(cx);
            markdown_live_preview::init(cx);
            init(cx);
        });
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(
            path!("/notes"),
            json!({ "Intervals.md": NOTE, "Other.txt": "Plain text" }),
        )
        .await;
        let project = Project::test(fs.clone(), [path!("/notes").as_ref()], cx).await;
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
        let (root, cx) =
            cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
        let workspace = root.read_with(cx, |root, _| root.workspace().clone());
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
        (
            Self {
                fs,
                workspace,
                note,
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
