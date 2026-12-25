use std::time::Duration;

use assets::Assets;
use fs::FakeFs;
use gpui::{
    Entity, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, TestAppContext, VisualTestContext, px,
    size, white,
};
use pdf_viewer::lamp_pictures;
use project::Project;
use settings::{Settings as _, SettingsStore};
use theme::{GlobalTheme, LoadThemes, ThemeRegistry};
use workspace::MultiWorkspace;

use crate::{
    CancelLamp, KeepLight, TheLamp,
    color::{DAY_EDGE, DEEP_NIGHT, NIGHT_EDGE, NIGHT_USUAL, NOON, ThemePair, contrast_ratio},
    controller, init,
    lamp::LampController,
};

fn init_app(cx: &mut TestAppContext) {
    cx.update(|cx| {
        zlog::init_test();
        cx.set_global(db::AppDatabase::test_new());
        let settings = SettingsStore::test(cx);
        cx.set_global(settings);
        theme_settings::init(LoadThemes::All(Box::new(Assets)), cx);
        cx.update_global::<SettingsStore, _>(|store, cx| {
            store
                .set_user_settings(
                    r#"{
                        "theme": {
                            "mode": "light",
                            "light": "Suzuri Light",
                            "dark": "Suzuri Dark"
                        }
                    }"#,
                    cx,
                )
                .result()
                .expect("valid theme settings");
        });
        editor::init(cx);
        markdown_live_preview::init(cx);
        init(cx);
    });
}

async fn open_window(cx: &mut TestAppContext) -> (Entity<MultiWorkspace>, &mut VisualTestContext) {
    init_app(cx);
    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
    cx.simulate_resize(size(px(1000.0), px(700.0)));
    cx.update(|window, cx| window.simulate_next_frame(cx));
    cx.run_until_parked();
    (workspace, cx)
}

fn step_frames(cx: &mut VisualTestContext, count: usize, dt_ms: u64) {
    for _ in 0..count {
        cx.executor().advance_clock(Duration::from_millis(dt_ms));
        cx.run_until_parked();
        cx.update(|window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
    }
}

#[gpui::test]
fn test_theme_own_colours_at_the_two_usual_places(cx: &mut TestAppContext) {
    init_app(cx);
    cx.update(|cx| {
        let pair = ThemePair::from_settings(cx);
        let registry = ThemeRegistry::global(cx);
        let suzuri_light = registry.get("Suzuri Light").expect("Suzuri Light");
        let suzuri_dark = registry.get("Suzuri Dark").expect("Suzuri Dark");

        let at_noon = pair.theme_at(NOON);
        assert_eq!(at_noon.styles.colors, suzuri_light.styles.colors);
        assert_eq!(at_noon.styles.status, suzuri_light.styles.status);

        let at_night = pair.theme_at(NIGHT_USUAL);
        assert_eq!(at_night.styles.colors, suzuri_dark.styles.colors);
        assert_eq!(at_night.styles.status, suzuri_dark.styles.status);

        // Whole window surfaces move together away from the usual stops.
        let at_deep = pair.theme_at(DEEP_NIGHT);
        assert_ne!(
            at_deep.colors().editor_background,
            suzuri_dark.colors().editor_background
        );
        assert_ne!(
            at_deep.colors().title_bar_background,
            suzuri_dark.colors().title_bar_background
        );
        assert_ne!(
            at_deep.colors().panel_background,
            suzuri_dark.colors().panel_background
        );
    });
}

#[gpui::test]
fn test_contrast_never_under_mockup_limits_at_40_places(cx: &mut TestAppContext) {
    init_app(cx);
    cx.update(|cx| {
        let pair = ThemePair::from_settings(cx);

        for i in 0..40 {
            let u = i as f32 / 39.0;
            let light = pair.light(u);

            if light.q < 1.0 {
                let s = light.day;
                let ink_on_g = contrast_ratio(s.ink, s.ground);
                let ink_on_edge = contrast_ratio(s.ink, s.edge);
                let ink_on_paper = contrast_ratio(s.ink, s.sheet_paper);
                let muted_on_edge = contrast_ratio(s.muted, s.edge);
                let faint_on_edge = contrast_ratio(s.faint, s.edge);
                let title_on_edge = contrast_ratio(s.title, s.edge);
                let accent_on_edge = contrast_ratio(s.accent, s.edge);
                let error_on_edge = contrast_ratio(s.error, s.edge);
                let mark_on_edge = contrast_ratio(s.indicator, s.edge);

                assert!(ink_on_g >= 9.5, "day u={u:.3}: ink on ground {ink_on_g:.2}");
                assert!(
                    ink_on_edge >= 7.5,
                    "day u={u:.3}: ink on edge {ink_on_edge:.2}"
                );
                assert!(
                    ink_on_paper >= 9.5,
                    "day u={u:.3}: ink on paper {ink_on_paper:.2}"
                );
                assert!(
                    muted_on_edge >= 5.5,
                    "day u={u:.3}: muted on edge {muted_on_edge:.2}"
                );
                assert!(
                    faint_on_edge >= 4.5,
                    "day u={u:.3}: faint on edge {faint_on_edge:.2}"
                );
                assert!(
                    title_on_edge >= 4.8,
                    "day u={u:.3}: title on edge {title_on_edge:.2}"
                );
                assert!(
                    accent_on_edge >= 4.5,
                    "day u={u:.3}: accent on edge {accent_on_edge:.2}"
                );
                assert!(
                    error_on_edge >= 4.3,
                    "day u={u:.3}: error on edge {error_on_edge:.2}"
                );
                assert!(
                    mark_on_edge >= 5.5,
                    "day u={u:.3}: mark on edge {mark_on_edge:.2}"
                );
            }

            if light.q > 0.0 {
                let s = light.night;
                let ink_on_g = contrast_ratio(s.ink, s.ground);
                let ink_on_edge = contrast_ratio(s.ink, s.edge);
                let ink_on_paper = contrast_ratio(s.ink, s.sheet_paper);
                let muted_on_edge = contrast_ratio(s.muted, s.edge);
                let faint_on_edge = contrast_ratio(s.faint, s.edge);
                let title_on_edge = contrast_ratio(s.title, s.edge);
                let accent_on_edge = contrast_ratio(s.accent, s.edge);
                let error_on_edge = contrast_ratio(s.error, s.edge);
                let mark_on_edge = contrast_ratio(s.indicator, s.edge);

                assert!(
                    ink_on_g >= 10.0,
                    "night u={u:.3}: ink on ground {ink_on_g:.2}"
                );
                assert!(
                    ink_on_edge >= 6.5,
                    "night u={u:.3}: ink on edge {ink_on_edge:.2}"
                );
                assert!(
                    ink_on_paper >= 9.0,
                    "night u={u:.3}: ink on paper {ink_on_paper:.2}"
                );
                assert!(
                    muted_on_edge >= 5.2,
                    "night u={u:.3}: muted on edge {muted_on_edge:.2}"
                );
                assert!(
                    faint_on_edge >= 4.5,
                    "night u={u:.3}: faint on edge {faint_on_edge:.2}"
                );
                assert!(
                    title_on_edge >= 5.0,
                    "night u={u:.3}: title on edge {title_on_edge:.2}"
                );
                assert!(
                    accent_on_edge >= 5.0,
                    "night u={u:.3}: accent on edge {accent_on_edge:.2}"
                );
                assert!(
                    error_on_edge >= 4.3,
                    "night u={u:.3}: error on edge {error_on_edge:.2}"
                );
                assert!(
                    mark_on_edge >= 5.5,
                    "night u={u:.3}: mark on edge {mark_on_edge:.2}"
                );
            }
        }
    });
}

#[gpui::test]
async fn test_escape_from_middle_of_passage_and_nothing_awaited_when_closed(
    cx: &mut TestAppContext,
) {
    let (_workspace, cx) = open_window(cx).await;
    let lamp = cx.update(|_, cx| controller(cx).expect("lamp initialized"));
    let initial_bg = cx.update(|_, cx| GlobalTheme::theme(cx).colors().editor_background);

    cx.dispatch_action(TheLamp);
    step_frames(cx, 2, 16);
    assert!(lamp.read_with(cx, |l, _| l.is_open()));

    cx.update(|window, cx| {
        lamp.update(cx, |l, cx| {
            l.drag_to(DAY_EDGE, window, cx);
        });
    });
    step_frames(cx, 2, 16);

    cx.update(|window, cx| {
        let entity = lamp.clone();
        lamp.update(cx, |l, cx| l.step_stop(entity, 1, window, cx));
    });
    // Advance halfway through the 850ms passage.
    step_frames(cx, 20, 20);

    let (mid_u, in_passage, has_horizon) = lamp.read_with(cx, |l, _| {
        (l.position(), l.is_in_passage(), l.horizon().is_some())
    });
    assert!(
        mid_u > DAY_EDGE + 0.02 && mid_u < NIGHT_EDGE - 0.02,
        "expected mid-passage u, got {mid_u}"
    );
    assert!(
        in_passage && has_horizon,
        "horizon must be active mid-passage"
    );

    // Press Escape right in the middle of the passage.
    cx.dispatch_action(CancelLamp);
    step_frames(cx, 80, 20);

    lamp.read_with(cx, |l, _| {
        assert!(!l.is_open(), "lamp must be closed after Escape");
        assert!(!l.is_in_passage(), "horizon must be cleared");
        assert!(!l.is_animating(), "no animation running when closed");
        assert!(!l.has_scheduled_frame(), "no frame awaited when closed");
        assert!((l.position() - NOON).abs() < 1e-3, "reverted to noon");
        assert_eq!(l.active_position(), None, "reverted to inactive lamp");
    });

    cx.update(|_, cx| {
        assert_eq!(
            GlobalTheme::theme(cx).colors().editor_background,
            initial_bg
        );
        assert!(!lamp_pictures::is_active(cx));
    });
}

#[gpui::test]
async fn test_enter_persists_across_restart_and_ordinary_theme_wins(cx: &mut TestAppContext) {
    let (_workspace, cx) = open_window(cx).await;
    let lamp = cx.update(|_, cx| controller(cx).expect("lamp initialized"));

    cx.dispatch_action(TheLamp);
    step_frames(cx, 2, 16);

    // Move to deep night and keep with Enter.
    cx.update(|window, cx| {
        lamp.update(cx, |l, cx| l.drag_to(DEEP_NIGHT, window, cx));
    });
    step_frames(cx, 2, 16);
    cx.dispatch_action(KeepLight);
    step_frames(cx, 50, 20);

    let deep_bg = cx.update(|_, cx| GlobalTheme::theme(cx).colors().editor_background);
    assert_eq!(
        lamp.read_with(cx, |l, _| l.active_position()),
        Some(DEEP_NIGHT)
    );
    assert!(!lamp.read_with(cx, |l, _| l.is_open()));
    assert!(!lamp.read_with(cx, |l, _| l.has_scheduled_frame()));

    // Verify user settings were untouched and persistence lives in KeyValueStore.
    cx.update(|_, cx| {
        let configured = theme_settings::ThemeSettings::get_global(cx);
        assert_eq!(
            configured.theme.name(theme::Appearance::Light).0.as_ref(),
            "Suzuri Light"
        );
        assert!(
            db::kvp::KeyValueStore::global(cx)
                .read_kvp("suzuri_lamp_state")
                .expect("read kvp")
                .is_some(),
            "lamp state must be persisted outside settings"
        );
    });

    // Verify a fresh controller (as after a restart) restores the kept position from KeyValueStore.
    let restored_bg = cx.update(|_, cx| {
        let mut restarted = LampController::new(cx);
        restarted.restore_from_storage(cx);
        assert_eq!(restarted.active_position(), Some(DEEP_NIGHT));
        assert_eq!(restarted.position(), DEEP_NIGHT);
        GlobalTheme::theme(cx).colors().editor_background
    });
    assert_eq!(restored_bg, deep_bg);

    // Choosing a theme in the ordinary way (via settings) wins over the lamp and clears persistence.
    cx.update(|_, cx| {
        cx.update_global::<SettingsStore, _>(|store, cx| {
            store
                .set_user_settings(r#"{ "theme": "One Dark" }"#, cx)
                .result()
                .expect("valid theme");
        });
    });
    cx.run_until_parked();

    cx.update(|_, cx| {
        assert_eq!(GlobalTheme::theme(cx).name.as_ref(), "One Dark");
        assert_eq!(lamp.read(cx).active_position(), None);
        assert!(!lamp_pictures::is_active(cx));

        let mut restarted = LampController::new(cx);
        restarted.restore_from_storage(cx);
        assert_eq!(restarted.active_position(), None);
        assert_eq!(GlobalTheme::theme(cx).name.as_ref(), "One Dark");
    });
}

#[gpui::test]
async fn test_space_as_printed_and_reduced_motion(cx: &mut TestAppContext) {
    let (_workspace, cx) = open_window(cx).await;
    let lamp = cx.update(|_, cx| controller(cx).expect("lamp initialized"));

    // Reduced motion: plain change with no horizon.
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.dispatch_action(TheLamp);
    step_frames(cx, 2, 16);

    cx.update(|window, cx| {
        lamp.update(cx, |l, cx| l.drag_to(DAY_EDGE, window, cx));
    });
    cx.update(|window, cx| {
        let entity = lamp.clone();
        lamp.update(cx, |l, cx| l.step_stop(entity, 1, window, cx));
    });
    lamp.read_with(cx, |l, _| {
        assert_eq!(l.position(), NIGHT_EDGE);
        assert!(l.horizon().is_none(), "reduced motion must not run horizon");
        assert!(!l.is_animating());
    });

    // At night, sheet paper is dark; holding Space shows white paper as printed.
    assert_ne!(cx.update(|_, cx| lamp_pictures::sheet_paper(cx)), white());

    cx.simulate_event(KeyDownEvent {
        keystroke: Keystroke::parse("space").unwrap(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.run_until_parked();
    assert!(lamp.read_with(cx, |l, _| l.is_showing_printed()));
    assert_eq!(cx.update(|_, cx| lamp_pictures::sheet_paper(cx)), white());

    cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse("space").unwrap(),
    });
    cx.run_until_parked();
    assert!(!lamp.read_with(cx, |l, _| l.is_showing_printed()));
    assert_ne!(cx.update(|_, cx| lamp_pictures::sheet_paper(cx)), white());

    // Close the lamp: Down and Space no longer belong to the lamp.
    cx.dispatch_action(KeepLight);
    cx.run_until_parked();
    assert!(!lamp.read_with(cx, |l, _| l.is_open()));
    let kept = lamp.read_with(cx, |l, _| l.position());
    cx.simulate_event(KeyDownEvent {
        keystroke: Keystroke {
            modifiers: Modifiers::none(),
            key: "down".into(),
            key_char: None,
        },
        is_held: false,
        prefer_character_input: false,
    });
    cx.run_until_parked();
    assert_eq!(lamp.read_with(cx, |l, _| l.position()), kept);
}

#[gpui::test]
async fn test_drag_never_rests_in_passage_and_hold_glides(cx: &mut TestAppContext) {
    let (_workspace, cx) = open_window(cx).await;
    let lamp = cx.update(|_, cx| controller(cx).expect("lamp initialized"));

    cx.dispatch_action(TheLamp);
    step_frames(cx, 2, 16);

    // Drag into the middle of the passage (0.40) and release: must settle out of the gap to 0.50.
    cx.update(|window, cx| {
        lamp.update(cx, |l, cx| l.drag_to(0.40, window, cx));
    });
    step_frames(cx, 2, 16);
    assert!(lamp.read_with(cx, |l, _| l.is_in_passage()));

    cx.update(|window, cx| {
        let entity = lamp.clone();
        lamp.update(cx, |l, cx| l.end_drag(entity, window, cx));
    });
    step_frames(cx, 50, 20);
    lamp.read_with(cx, |l, _| {
        assert!(!l.is_in_passage());
        assert!((l.position() - NIGHT_EDGE).abs() < 1e-3);
        assert!(!l.is_animating());
    });

    // Hold Down to glide darker, then release: settles cleanly on a darker stop.
    cx.simulate_event(KeyDownEvent {
        keystroke: Keystroke {
            modifiers: Modifiers::none(),
            key: "down".into(),
            key_char: None,
        },
        is_held: false,
        prefer_character_input: false,
    });
    cx.simulate_event(KeyDownEvent {
        keystroke: Keystroke {
            modifiers: Modifiers::none(),
            key: "down".into(),
            key_char: None,
        },
        is_held: true,
        prefer_character_input: false,
    });
    step_frames(cx, 25, 25);
    cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke {
            modifiers: Modifiers::none(),
            key: "down".into(),
            key_char: None,
        },
    });
    step_frames(cx, 40, 20);
    lamp.read_with(cx, |l, _| {
        assert!(l.position() > NIGHT_EDGE + 0.05);
        assert!(!l.is_animating());
    });
}
