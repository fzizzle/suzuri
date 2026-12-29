use std::{sync::Arc, time::Duration};

use assets::Assets;
use fs::FakeFs;
use gpui::{
    Action as _, AppContext as _, Bounds, Entity, Hsla, KeyDownEvent, KeyUpEvent, Keystroke,
    Modifiers, MouseButton, Pixels, TestAppContext, UpdateGlobal as _, VisualTestContext, point,
    px, size,
};
use pdf_viewer::lamp_pictures::{self, Lines};
use project::Project;
use settings::{DEFAULT_KEYMAP_PATH, KeymapFile, Settings as _, SettingsStore};
use theme::{ActiveTheme as _, LoadThemes, Theme, ThemeRegistry};
use workspace::MultiWorkspace;

use crate::{
    Lamp, TheLamp,
    color::{DAY_EDGE, NIGHT, NIGHT_EDGE, NOON, STOPS, ThemePair, contrast_ratio},
};

const LIGHT: &str =
    r#"{ "theme": { "mode": "light", "light": "Suzuri Light", "dark": "Suzuri Dark" } }"#;
const DARK: &str = r#"{ "theme": "Suzuri Dark" }"#;

fn init(settings: &str, cx: &mut TestAppContext) {
    cx.update(|cx| {
        zlog::init_test();
        if !cx.has_global::<db::AppDatabase>() {
            cx.set_global(db::AppDatabase::test_new());
        }
        let store = SettingsStore::test(cx);
        cx.set_global(store);
        choose(settings, cx);
        theme_settings::init(LoadThemes::All(Box::new(Assets)), cx);
        theme_settings::reload_theme(cx);
        editor::init(cx);
        markdown_live_preview::init(cx);
        crate::init(cx);
        let keys = KeymapFile::load_asset_allow_partial_failure(DEFAULT_KEYMAP_PATH, cx);
        cx.bind_keys(keys.expect("the keymap"));
    });
}

/// Writes the settings of the user.
fn choose(settings: &str, cx: &mut gpui::App) {
    SettingsStore::update_global(cx, |store, cx| {
        store.set_user_settings(settings, cx).result()
    })
    .expect("settings");
}

struct Page<'a> {
    lamp: Entity<Lamp>,
    cx: &'a mut VisualTestContext,
    frames: usize,
}

async fn open<'a>(settings: &str, cx: &'a mut TestAppContext) -> Page<'a> {
    init(settings, cx);
    let project = Project::test(FakeFs::new(cx.executor()), [], cx).await;
    let (_, cx) = cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
    cx.simulate_resize(size(px(1000.), px(700.)));
    let lamp = cx.update(|window, cx| {
        window.activate_window();
        Lamp::global(cx).expect("the lamp")
    });
    let mut page = Page {
        lamp,
        cx,
        frames: 0,
    };
    page.wait(100);
    page
}

impl Page<'_> {
    fn open_lamp(&mut self) {
        self.cx
            .update(|window, cx| window.dispatch_action(TheLamp.boxed_clone(), cx));
        self.wait(500);
        assert!(self.lamp.read_with(self.cx, |lamp, _| lamp.is_open()));
    }

    /// Goes on frame by frame, and draws each.
    fn wait(&mut self, milliseconds: u64) {
        for _ in 0..milliseconds.div_ceil(16) {
            self.frames += 1;
            self.cx.executor().advance_clock(Duration::from_millis(16));
            self.cx.run_until_parked();
            self.cx.update(|window, cx| {
                window.simulate_next_frame(cx);
                window.draw(cx).clear(cx);
            });
            self.cx.run_until_parked();
        }
    }

    fn down(&mut self, key: &'static str) {
        self.cx.simulate_event(KeyDownEvent {
            keystroke: Keystroke::parse(key).expect("a key"),
            is_held: false,
            prefer_character_input: false,
        });
    }

    fn up(&mut self, key: &'static str) {
        self.cx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse(key).expect("a key"),
        });
    }

    fn press(&mut self, key: &'static str) {
        self.down(key);
        self.up(key);
    }

    fn at(&mut self) -> f32 {
        self.lamp.read_with(self.cx, |lamp, _| lamp.at)
    }

    fn is_in_passage(&mut self) -> bool {
        self.lamp
            .read_with(self.cx, |lamp, _| lamp.passage.is_some())
    }

    fn theme(&mut self) -> Arc<Theme> {
        self.cx.update(|_, cx| cx.theme().clone())
    }

    fn theme_of_the_user(&mut self) -> String {
        self.cx.update(|_, cx| {
            let store = cx.global::<SettingsStore>();
            format!(
                "{:?}",
                store.raw_user_settings().map(|user| &user.content.theme)
            )
        })
    }

    /// Starts a second lamp in the same process from what was stored.
    fn assert_kept_after_a_restart(&mut self, at: f32, kept: &str) {
        self.lamp.update(self.cx, |lamp, _| lamp.end());
        self.cx.update(|_, cx| theme_settings::reload_theme(cx));
        assert_ne!(look(&self.theme()), kept);
        self.cx.update(|_, cx| {
            let again = Lamp::init(cx);
            assert_eq!(again.read(cx).lit(), Some(at));
            assert_eq!(look(cx.theme()), kept);
        });
    }

    /// Whether another frame is asked for although nothing has happened.
    fn waits_for_a_frame(&mut self) -> bool {
        self.cx
            .update(|window, cx| window.simulate_next_frame(cx) > 0)
    }
}

fn pair(cx: &mut TestAppContext) -> ThemePair {
    cx.update(|cx| ThemePair::from_settings(cx))
}

/// What a theme looks like. Themes have no equality of their own.
fn look(theme: &Theme) -> String {
    format!("{:?}", theme.styles)
}

#[gpui::test]
fn test_the_two_usual_places_have_the_themes_as_they_are(cx: &mut TestAppContext) {
    init(LIGHT, cx);
    let pair = pair(cx);
    let own = |name: &str, cx: &mut TestAppContext| {
        cx.update(|cx| look(&ThemeRegistry::global(cx).get(name).expect("a theme")))
    };
    assert_eq!(look(&pair.theme_at(NOON)), own("Suzuri Light", cx));
    assert_eq!(look(&pair.theme_at(NIGHT)), own("Suzuri Dark", cx));
    // Next to them it is nearly so: nothing jumps when the light leaves.
    for usual in [NOON, NIGHT] {
        let (at, near) = (pair.theme_at(usual), pair.theme_at(usual + 0.0005));
        let texts = |theme: &Theme| {
            let colors = theme.colors();
            [
                colors.text,
                colors.text_muted,
                colors.text_accent,
                colors.panel_background,
                colors.border,
            ]
        };
        for (a, b) in texts(&at).into_iter().zip(texts(&near)) {
            assert!(contrast_ratio(a, b) < 1.02, "{a:?} jumps to {b:?}");
        }
    }
}

#[gpui::test]
fn test_everything_can_be_read_at_every_place(cx: &mut TestAppContext) {
    init(LIGHT, cx);
    cx.update(|cx| {
        let names = [
            ("Suzuri Light", "Suzuri Dark"),
            ("One Light", "One Dark"),
            ("Gruvbox Light", "Gruvbox Dark"),
        ];
        for (day, night) in names {
            let get = |name| ThemeRegistry::global(cx).get(name).expect("a theme");
            let pair = ThemePair {
                day: get(day),
                night: get(night),
            };
            for index in 0..40 {
                let at = index as f32 / 39.;
                if DAY_EDGE < at && at < NIGHT_EDGE {
                    continue;
                }
                let is_night = at >= NIGHT_EDGE;
                let own = if is_night { &pair.night } else { &pair.day };
                let theme = pair.theme_at(at);
                let title = |theme: &Theme| {
                    let title = theme.syntax().style_for_name("title");
                    title.and_then(|style| style.color).expect("a title")
                };
                type Read = fn(&Theme) -> Hsla;
                // Under what the theme itself has, no colour has to go.
                let limits: [(&str, Read, f32); 4] = if is_night {
                    [
                        ("text", |theme| theme.colors().text, 11.1),
                        ("muted", |theme| theme.colors().text_muted, 5.6),
                        ("link", |theme| theme.colors().text_accent, 4.4),
                        ("error", |theme| theme.status().error, 4.4),
                    ]
                } else {
                    [
                        ("text", |theme| theme.colors().text, 9.8),
                        ("muted", |theme| theme.colors().text_muted, 5.8),
                        ("link", |theme| theme.colors().text_accent, 4.4),
                        ("error", |theme| theme.status().error, 4.4),
                    ]
                };
                let ground = |theme: &Theme| theme.colors().editor_background;
                let check = |name: &str, is: Hsla, was: Hsla, limit: f32| {
                    let limit = limit.min(contrast_ratio(was, ground(own)));
                    let is = contrast_ratio(is, ground(&theme));
                    assert!(
                        is > limit - 0.06,
                        "{name} of {night} at {at}: {is} < {limit}"
                    );
                };
                for (name, read, limit) in limits {
                    check(name, read(&theme), read(own), limit);
                }
                let limit = if is_night { 8.2 } else { 5.2 };
                check("title", title(&theme), title(own), limit);
            }
        }
    });
}

#[gpui::test]
async fn test_a_press_is_a_stop_and_a_held_key_glides(cx: &mut TestAppContext) {
    let mut page = open(LIGHT, cx).await;
    page.open_lamp();
    page.press("down");
    page.wait(1000);
    assert_eq!(page.at(), 0.125);
    // Two quick presses are two stops.
    page.press("up");
    page.press("down");
    page.press("down");
    page.wait(1200);
    assert_eq!(page.at(), DAY_EDGE);

    // The horizon crosses the page once, and the other side is there at the end.
    page.down("down");
    let mut last = page.at();
    for _ in 0..120 {
        page.wait(16);
        assert!(page.at() >= last);
        last = page.at();
        page.down("down");
    }
    page.up("down");
    let released = page.at();
    page.wait(3000);
    let rest = page.at();
    assert!(
        STOPS.contains(&rest) && rest >= released.min(NIGHT_EDGE),
        "{rest}"
    );
    assert!(!page.is_in_passage());
    page.down("up");
    page.wait(100);
    page.up("up");
    page.wait(3000);
    assert!(page.at() < rest);
}

#[gpui::test]
async fn test_escape_from_within_the_passage_brings_back_what_was(cx: &mut TestAppContext) {
    let mut page = open(LIGHT, cx).await;
    let before = look(&page.theme());
    page.open_lamp();
    page.press("down");
    page.press("down");
    page.press("down");
    for _ in 0..200 {
        page.wait(16);
        if (0.35..0.42).contains(&page.at()) {
            break;
        }
    }
    assert!(page.is_in_passage());
    assert_ne!(look(&page.theme()), before);
    page.press("escape");
    page.wait(1500);
    assert!(!page.is_in_passage());
    assert_eq!(look(&page.theme()), before);
    page.cx.update(|_, cx| {
        assert_eq!(lamp_pictures::light(cx), None);
    });
    // The lamp is closed, and asks for nothing.
    page.wait(100);
    assert!(!page.waits_for_a_frame());
    assert!(page.lamp.read_with(page.cx, |lamp, _| lamp.lit().is_none()));
}

#[gpui::test]
async fn test_what_was_kept_is_there_after_a_restart(cx: &mut TestAppContext) {
    let mut page = open(LIGHT, cx).await;
    let before = page.theme_of_the_user();
    page.open_lamp();
    page.press("down");
    page.wait(1000);
    // It closes at once, and the light goes on to where it was going.
    page.press("down");
    page.press("enter");
    assert!(!page.lamp.read_with(page.cx, |lamp, _| lamp.is_open()));
    page.wait(1500);
    assert_eq!(page.at(), DAY_EDGE);
    assert!(!page.waits_for_a_frame());
    assert_eq!(page.theme_of_the_user(), before);
    let kept = look(&page.theme());

    page.assert_kept_after_a_restart(DAY_EDGE, &kept);
}

#[gpui::test]
async fn test_what_was_kept_is_back_after_escape_and_a_restart(cx: &mut TestAppContext) {
    let mut page = open(LIGHT, cx).await;
    let noon = look(&page.theme());
    page.open_lamp();
    page.press("down");
    page.press("down");
    page.wait(1200);
    page.press("enter");
    page.wait(400);
    assert_eq!(page.at(), DAY_EDGE);
    let kept = look(&page.theme());
    assert_ne!(kept, noon);

    for (keys, to, to_wait, back_wait) in [
        (&["down", "down", "down"][..], NIGHT, 1800, 1500),
        (&["up", "up"][..], NOON, 1200, 1000),
    ] {
        page.open_lamp();
        for key in keys {
            page.press(key);
        }
        page.wait(to_wait);
        assert_eq!(page.at(), to);
        assert_ne!(look(&page.theme()), kept);
        page.press("escape");
        page.wait(back_wait);
        assert!(!page.lamp.read_with(page.cx, |lamp, _| lamp.is_open()));
        assert_eq!(page.at(), DAY_EDGE, "after {keys:?}");
        assert_eq!(look(&page.theme()), kept, "after {keys:?}");
    }
    page.assert_kept_after_a_restart(DAY_EDGE, &kept);
}

#[gpui::test]
async fn test_a_theme_chosen_the_ordinary_way_wins(cx: &mut TestAppContext) {
    let mut page = open(LIGHT, cx).await;
    page.open_lamp();
    page.press("down");
    page.press("enter");
    page.wait(1500);
    let kept = look(&page.theme());

    // Read again, as when the user's own themes have been loaded: the light stays.
    page.cx.update(|_, cx| theme_settings::reload_theme(cx));
    assert_eq!(look(&page.theme()), kept);

    page.cx.update(|_, cx| choose(DARK, cx));
    page.cx.run_until_parked();
    let dark = page
        .cx
        .update(|_, cx| ThemeRegistry::global(cx).get("Suzuri Dark"));
    assert_eq!(look(&page.theme()), look(&dark.expect("a theme")));
    page.cx.update(|_, cx| choose(LIGHT, cx));
    page.cx.run_until_parked();
    assert_ne!(look(&page.theme()), kept, "it is forgotten");
    assert!(page.lamp.read_with(page.cx, |lamp, _| lamp.lit().is_none()));
}

#[gpui::test]
async fn test_a_theme_only_looked_at_leaves_the_kept_light(cx: &mut TestAppContext) {
    let mut page = open(LIGHT, cx).await;
    let before = page.theme_of_the_user();

    page.open_lamp();
    page.press("down");
    page.press("enter");
    page.wait(1500);
    assert_eq!(page.at(), STOPS[1]);
    assert_eq!(
        page.lamp.read_with(page.cx, |lamp, _| lamp.lit()),
        Some(STOPS[1])
    );
    let kept = look(&page.theme());

    let workspace = page.cx.update(|window, cx| {
        let root = window.root::<MultiWorkspace>().flatten().expect("a window");
        root.read(cx).workspace().clone()
    });
    let has_modal = |page: &mut Page| {
        workspace.update_in(page.cx, |workspace, window, cx| {
            workspace.has_active_modal(window, cx)
        })
    };

    page.cx.update(|_, cx| theme_selector::init(cx));
    page.cx
        .dispatch_action(zed_actions::theme_selector::Toggle {
            themes_filter: None,
        });
    page.wait(100);
    assert!(has_modal(&mut page), "the theme selector is open");

    page.cx.simulate_input("One Dark");
    page.wait(100);
    let dark = page
        .cx
        .update(|_, cx| ThemeRegistry::global(cx).get("One Dark"));
    let preview = look(&dark.expect("a theme"));
    assert_eq!(look(&page.theme()), preview);
    assert_ne!(preview, kept);
    assert_eq!(page.theme_of_the_user(), before);

    page.press("escape");
    page.wait(500);
    assert!(!has_modal(&mut page), "the theme selector is closed");
    assert_eq!(look(&page.theme()), kept);
    assert_eq!(
        page.lamp.read_with(page.cx, |lamp, _| lamp.lit()),
        Some(STOPS[1])
    );
    assert_eq!(page.theme_of_the_user(), before);

    page.assert_kept_after_a_restart(STOPS[1], &kept);
}

#[gpui::test]
async fn test_sheets_are_as_printed_while_the_key_is_held(cx: &mut TestAppContext) {
    let mut page = open(DARK, cx).await;
    let light = |page: &mut Page| page.cx.update(|_, cx| lamp_pictures::light(cx));
    assert_eq!(light(&mut page), None);
    page.open_lamp();
    assert_eq!(page.at(), NIGHT);
    let lamp = light(&mut page).expect("lit");
    assert_eq!(lamp.lines, Lines::Light);
    assert!(lamp.paper.a < 0.1);

    page.down("space");
    page.wait(400);
    let printed = light(&mut page).expect("lit");
    assert_eq!(printed.card.a, 1.);
    assert_eq!((printed.lines, printed.paper.a), (Lines::Dark, 1.));
    assert_eq!((printed.drawing_opacity, printed.photo_opacity), (1., 1.));
    page.up("space");
    page.wait(400);
    assert_eq!(light(&mut page), Some(lamp));

    page.press("escape");
    page.wait(500);
    assert_eq!(light(&mut page), None);
}

#[gpui::test]
async fn test_with_reduced_motion_the_light_changes_at_once(cx: &mut TestAppContext) {
    let mut page = open(LIGHT, cx).await;
    page.cx.update(|_, cx| cx.set_reduce_motion(true));
    page.open_lamp();
    for stop in &STOPS[1..4] {
        page.press("down");
        assert_eq!(page.at(), *stop);
        assert!(!page.is_in_passage());
    }
    page.press("escape");
    assert_eq!(page.at(), NOON);
}

#[gpui::test]
async fn test_the_light_goes_with_the_hand_and_rests_beside_the_passage(cx: &mut TestAppContext) {
    let mut page = open(LIGHT, cx).await;
    page.open_lamp();
    let y = px(700.) - px(45.);
    let page_width = Bounds::new(point(px(0.), px(0.)), size(px(1000.), px(700.)));
    // The line is in the middle, and the hand starts beside the mark.
    let place = |x: Pixels| point(page_width.center().x + x, y);
    let none = Modifiers::default();
    page.cx
        .simulate_mouse_down(place(px(180.)), MouseButton::Left, none);
    page.wait(400);
    let first = page.at();
    assert!(NOON < first && first < DAY_EDGE, "{first}");
    for x in [150., 120., 90., 60.] {
        page.cx
            .simulate_mouse_move(place(px(x)), MouseButton::Left, none);
        page.wait(100);
    }
    assert!(page.is_in_passage());
    // It stays there for as long as it is held, and nothing is drawn meanwhile.
    page.wait(200);
    assert!(!page.waits_for_a_frame());
    page.cx
        .simulate_mouse_up(place(px(60.)), MouseButton::Left, none);
    page.wait(1500);
    assert!(!page.is_in_passage());
    let rest = page.at();
    assert!(rest == DAY_EDGE || rest == NIGHT_EDGE, "{rest}");
}

/// The lamp says how it is kept and left, and both can be done by a click on the words. A click on
/// the page does neither, and does not move the place in the note.
#[gpui::test]
async fn test_the_lamp_is_kept_and_left_with_the_mouse(cx: &mut TestAppContext) {
    let mut page = open(LIGHT, cx).await;
    let editor = page.cx.update(|window, cx| {
        let root = window.root::<MultiWorkspace>().flatten().expect("a window");
        let workspace = root.read(cx).workspace().clone();
        workspace.update(cx, |workspace, cx| {
            let editor = cx.new(|cx| {
                let mut editor = editor::Editor::multi_line(window, cx);
                editor.set_text("A first line of the note.\nAnd a second one.\n", window, cx);
                editor
            });
            let item = Box::new(editor.clone());
            workspace.add_item_to_active_pane(item, None, true, window, cx);
            editor
        })
    });
    page.wait(100);
    let kept = |page: &mut Page| page.lamp.read_with(page.cx, |lamp, _| lamp.lit());
    let is_open = |page: &mut Page| page.lamp.read_with(page.cx, |lamp, _| lamp.is_open());
    let place = |page: &mut Page| {
        editor.read_with(page.cx, |editor, _| {
            editor.selections.newest_anchor().range()
        })
    };
    let words = |page: &mut Page, words: &'static str| {
        let bounds = page.cx.debug_bounds(words).expect("the lamp says it");
        bounds.center()
    };
    let before = place(&mut page);
    for is_kept in [false, true] {
        page.open_lamp();
        page.press("down");
        page.wait(1500);
        let at = page.at();
        assert!(at > NOON);
        for y in [20., 40., 300.] {
            page.cx
                .simulate_click(point(px(300.), px(y)), Modifiers::default());
            page.wait(100);
            assert!(is_open(&mut page), "{y}");
            assert_eq!(
                (place(&mut page), kept(&mut page)),
                (before.clone(), None),
                "{y}"
            );
        }
        let at_words = words(&mut page, if is_kept { "lamp-keep" } else { "lamp-leave" });
        page.cx.simulate_click(at_words, Modifiers::default());
        page.wait(1500);
        assert!(!is_open(&mut page));
        let goes_to = if is_kept { at } else { NOON };
        assert_eq!(
            (page.at(), kept(&mut page)),
            (goes_to, is_kept.then_some(at))
        );
    }
}

/// Text on each selection of `theme` can be read, and the selection is seen on the page.
fn assert_selections_read(theme: &Theme, what: &str) {
    let colors = theme.colors();
    let ground = Hsla {
        a: 1.,
        ..colors.editor_background
    };
    let selections = [
        theme.players().local().selection,
        colors.element_selection_background,
    ];
    for selection in selections {
        let shown = ground.blend(selection);
        for ink in [colors.editor_foreground, colors.text] {
            let ratio = contrast_ratio(shown.blend(ink), shown);
            assert!(ratio >= 4.5, "text on a selection of {what}: {ratio:.2}");
        }
        let seen = contrast_ratio(shown, ground);
        assert!(seen >= 1.2, "a selection of {what} on the page: {seen:.2}");
    }
}

/// Every place of the lamp between the two themes, and each theme by itself.
fn assert_selections_read_everywhere(day: Arc<Theme>, night: Arc<Theme>) {
    let pair = ThemePair { day, night };
    assert_selections_read(&pair.day, &pair.day.name);
    assert_selections_read(&pair.night, &pair.night.name);
    for index in 0..40 {
        let at = index as f32 / 39.;
        if DAY_EDGE < at && at < NIGHT_EDGE {
            continue;
        }
        let what = format!("{} or {} at {at}", pair.day.name, pair.night.name);
        assert_selections_read(&pair.theme_at(at), &what);
    }
}

#[gpui::test]
fn test_selected_text_can_be_read_in_every_theme_at_every_place(cx: &mut TestAppContext) {
    init(LIGHT, cx);
    cx.update(|cx| {
        let registry = ThemeRegistry::global(cx);
        let get = |name: &str| registry.get(name).expect("a theme");
        let themes = registry.list();
        assert!(themes.len() >= 13, "the built-in themes: {}", themes.len());
        for theme in themes {
            assert_selections_read(&get(&theme.name), &theme.name);
        }
        for (day, night) in [
            ("Suzuri Light", "Suzuri Dark"),
            ("One Light", "One Dark"),
            ("Gruvbox Light", "Gruvbox Dark"),
            ("Gruvbox Light Hard", "Gruvbox Dark Hard"),
            ("Gruvbox Light Soft", "Gruvbox Dark Soft"),
            ("Ayu Light", "Ayu Dark"),
            ("Ayu Light", "Ayu Mirage"),
        ] {
            assert_selections_read_everywhere(get(day), get(night));
        }
    });
}

#[gpui::test]
fn test_a_solid_selection_of_a_theme_or_of_the_settings_is_made_readable(cx: &mut TestAppContext) {
    let solid = r##"{ "theme": "Violet Day", "theme_overrides": {
        "Suzuri Dark": { "players": [{ "selection": "#d9d4ffff" }] } } }"##;
    init(LIGHT, cx);
    cx.update(|cx| {
        let registry = ThemeRegistry::global(cx);
        let theme = r##"{ "name": "Violet", "author": "test", "themes": [{
            "name": "Violet Day", "appearance": "light", "style": {
                "editor.background": "#eeeff8", "editor.foreground": "#141423",
                "text": "#141423",
                "players": [{ "selection": "#6b5abeff" }] } }] }"##;
        theme_settings::load_user_theme(&registry, theme.as_bytes()).expect("a theme");
        choose(solid, cx);
        let violet = registry.get("Violet Day").expect("the theme");
        assert_selections_read(&violet, "a theme with a solid selection");
        // Still the colour of the theme, only weaker.
        let selection = violet.players().local().selection;
        assert!(selection.a < 1., "{selection:?}");
        let hue = Hsla::from(gpui::rgb(0x6b5abe)).h;
        assert!((selection.h - hue).abs() < 0.01, "{selection:?}");

        let settings = theme_settings::ThemeSettings::get_global(cx);
        let night = settings.apply_theme_overrides(registry.get("Suzuri Dark").expect("a theme"));
        assert_selections_read(&night, "a solid selection of the settings");
    });
}

#[gpui::test]
async fn escape_does_not_flash_white_behind_a_figure(cx: &mut TestAppContext) {
    let mut page = open(DARK, cx).await;
    page.cx
        .update(|window, cx| window.dispatch_action(TheLamp.boxed_clone(), cx));
    page.wait(16);
    let first = page
        .cx
        .update(|_, cx| lamp_pictures::light(cx))
        .expect("lit");
    assert_eq!(first.card.a, 0.);
    assert!(first.paper.a > 0.8, "a PDF begins white");
    page.wait(500);
    page.press("up");
    page.wait(500);
    assert!(page.at() < NIGHT);
    page.press("escape");
    for _ in 0..60 {
        page.wait(16);
        page.cx.update(|_, cx| {
            if let Some(light) = lamp_pictures::light(cx) {
                assert_eq!(light.card.a, 0., "white card while the lamp goes out");
            }
        });
    }
    assert_eq!(page.cx.update(|_, cx| lamp_pictures::light(cx)), None);
}

async fn measured_old_escape_frames(cx: &mut TestAppContext) -> usize {
    let mut page = open(LIGHT, cx).await;
    let noon = look(&page.theme());
    page.open_lamp();
    for _ in 0..2 {
        page.press("down");
        page.wait(1000);
    }
    page.press("enter");
    page.wait(1500);
    assert_eq!(page.at(), DAY_EDGE);
    let kept = look(&page.theme());
    assert_ne!(kept, noon);

    // Across the horizon, then back to noon: Escape returns to what was kept.
    for (keys, to) in [
        (&["down", "down", "down"][..], NIGHT),
        (&["up", "up"][..], NOON),
    ] {
        page.open_lamp();
        for key in keys {
            page.press(key);
            page.wait(2000);
        }
        assert_eq!(page.at(), to);
        assert_ne!(look(&page.theme()), kept);
        page.press("escape");
        page.wait(2000);
        assert!(!page.lamp.read_with(page.cx, |lamp, _| lamp.is_open()));
        assert_eq!(page.at(), DAY_EDGE, "after {keys:?}");
        assert_eq!(look(&page.theme()), kept, "after {keys:?}");
    }
    page.assert_kept_after_a_restart(DAY_EDGE, &kept);
    page.frames
}

async fn measured_new_escape_frames(cx: &mut TestAppContext) -> usize {
    let mut page = open(LIGHT, cx).await;
    let noon = look(&page.theme());
    page.open_lamp();
    page.press("down");
    page.press("down");
    page.wait(1200);
    page.press("enter");
    page.wait(400);
    assert_eq!(page.at(), DAY_EDGE);
    let kept = look(&page.theme());
    assert_ne!(kept, noon);

    for (keys, to, to_wait, back_wait) in [
        (&["down", "down", "down"][..], NIGHT, 1800, 1500),
        (&["up", "up"][..], NOON, 1200, 1000),
    ] {
        page.open_lamp();
        for key in keys {
            page.press(key);
        }
        page.wait(to_wait);
        assert_eq!(page.at(), to);
        assert_ne!(look(&page.theme()), kept);
        page.press("escape");
        page.wait(back_wait);
        assert!(!page.lamp.read_with(page.cx, |lamp, _| lamp.is_open()));
        assert_eq!(page.at(), DAY_EDGE, "after {keys:?}");
        assert_eq!(look(&page.theme()), kept, "after {keys:?}");
    }
    page.assert_kept_after_a_restart(DAY_EDGE, &kept);
    page.frames
}

async fn check_old_escape_frames_1198(cx: &mut TestAppContext) {
    let frames = measured_old_escape_frames(cx).await;
    assert_eq!(frames, 1198);
}

async fn check_new_escape_frames_548(cx: &mut TestAppContext) {
    let frames = measured_new_escape_frames(cx).await;
    assert_eq!(frames, 548);
}

#[gpui::test]
async fn measure_1_new_548(cx: &mut TestAppContext) {
    check_new_escape_frames_548(cx).await;
}

#[gpui::test]
async fn measure_1_old_1198(cx: &mut TestAppContext) {
    check_old_escape_frames_1198(cx).await;
}

#[gpui::test]
async fn measure_2_new_548(cx: &mut TestAppContext) {
    check_new_escape_frames_548(cx).await;
}

#[gpui::test]
async fn measure_2_old_1198(cx: &mut TestAppContext) {
    check_old_escape_frames_1198(cx).await;
}

#[gpui::test]
async fn measure_3_new_548(cx: &mut TestAppContext) {
    check_new_escape_frames_548(cx).await;
}

#[gpui::test]
async fn measure_3_old_1198(cx: &mut TestAppContext) {
    check_old_escape_frames_1198(cx).await;
}

#[gpui::test]
async fn measure_4_new_548(cx: &mut TestAppContext) {
    check_new_escape_frames_548(cx).await;
}

#[gpui::test]
async fn measure_4_old_1198(cx: &mut TestAppContext) {
    check_old_escape_frames_1198(cx).await;
}

#[gpui::test]
async fn measure_5_new_548(cx: &mut TestAppContext) {
    check_new_escape_frames_548(cx).await;
}

#[gpui::test]
async fn measure_5_old_1198(cx: &mut TestAppContext) {
    check_old_escape_frames_1198(cx).await;
}
