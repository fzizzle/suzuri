//! Page-adapted SVG drawings in notes, callouts, tables, writing view, and reading view.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    Context, Hsla, ImageCacheError, ImageSource, IntoElement, Render, RenderImage, Rgba,
    SvgRenderer, TestAppContext, Window, img, rgb,
};
use pdf_viewer::lamp_pictures::{self, Lines, PictureLight};
use theme::{GlobalTheme, Theme};
use usvg::{Group, Node, Paint};

use super::note_files::Vault;
use super::reading_behaviour::{active, frames, switch};
use super::*;

const DARK_INK_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="160" height="80" viewBox="0 0 160 80">
  <line x1="10" y1="30" x2="150" y2="30" stroke="#1b1b2b" stroke-width="4"/>
  <text x="20" y="62" font-size="16" fill="#1b1b2b">F = ma</text>
</svg>"##;

const BORDERLINE_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100" viewBox="0 0 200 100">
  <line x1="10" y1="20" x2="190" y2="20" stroke="#1b1b2b" stroke-width="3"/>
  <line x1="10" y1="45" x2="190" y2="45" stroke="#424456" stroke-width="2"/>
  <line x1="10" y1="65" x2="190" y2="65" stroke="#c8c9d4" stroke-width="2"/>
  <text x="20" y="88" font-size="14" fill="#6b6c7a">label</text>
</svg>"##;

const ALL_CALLOUT_KINDS: [CalloutKind; 13] = [
    CalloutKind::Note,
    CalloutKind::Info,
    CalloutKind::Abstract,
    CalloutKind::Todo,
    CalloutKind::Tip,
    CalloutKind::Success,
    CalloutKind::Question,
    CalloutKind::Warning,
    CalloutKind::Failure,
    CalloutKind::Bug,
    CalloutKind::Danger,
    CalloutKind::Example,
    CalloutKind::Quote,
];

pub(super) fn themed(base: &Theme, ground: u32, ink: u32) -> Arc<Theme> {
    let mut theme = base.clone();
    let colors = &mut theme.styles.colors;
    let ground: Hsla = rgb(ground).into();
    let ink: Hsla = rgb(ink).into();
    colors.background = ground;
    colors.editor_background = ground;
    colors.editor_foreground = ink;
    colors.text = ink;
    colors.text_muted = ink.opacity(0.7);
    Arc::new(theme)
}

fn note_height(vault: &mut Vault) -> f64 {
    active(vault).update(vault.cx, |editor, cx| {
        let map = editor.display_snapshot(cx);
        let end = f64::from(map.max_point().row().0) + 1.;
        map.visual_y_for_row(end)
    })
}

/// Loads `picture_source(editor, path, cx)` inside a real draw pass without
/// running background tasks first, so callers can verify both async loading
/// and cached `ImageId`s.
fn load_source_in_draw(
    vault: &mut Vault,
    path: &Path,
) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
    let editor = active(vault);
    let source = vault.cx.update(|_, cx| picture_source(&editor, path, cx));
    let observed: Rc<RefCell<Option<Result<Arc<RenderImage>, ImageCacheError>>>> =
        Rc::new(RefCell::new(None));
    let probe = ImageSource::from({
        let observed = Rc::clone(&observed);
        move |window: &mut Window, cx: &mut App| {
            let res = match &source {
                ImageSource::Custom(load) => load(window, cx),
                _ => None,
            };
            *observed.borrow_mut() = res.clone();
            res
        }
    });

    struct Probe(ImageSource);
    impl Render for Probe {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            img(self.0.clone())
        }
    }

    let view = vault.cx.update(|_, cx| cx.new(|_| Probe(probe)));
    vault.cx.draw(
        gpui::point(gpui::px(0.), gpui::px(0.)),
        gpui::size(gpui::px(200.), gpui::px(120.)),
        |_, _| view.clone().into_any_element(),
    );
    observed.borrow().clone()
}

fn sample_bgra_on(
    image: &RenderImage,
    svg_w: usize,
    svg_h: usize,
    x: usize,
    y: usize,
    bg: u32,
) -> Hsla {
    let size = image.size(0);
    let width = i32::from(size.width) as usize;
    let height = i32::from(size.height) as usize;
    let sx = x * width / svg_w;
    let sy = y * height / svg_h;
    let pixels = image.as_bytes(0).expect("rendered pixels");
    let i = (sy * width + sx) * 4;
    let a = f32::from(pixels[i + 3]) / 255.0;
    let bg = rgb(bg);
    let mix = |fg: u8, under: f32| (f32::from(fg) / 255.0) * a + under * (1.0 - a);
    Rgba {
        r: mix(pixels[i + 2], bg.r),
        g: mix(pixels[i + 1], bg.g),
        b: mix(pixels[i], bg.b),
        a: 1.0,
    }
    .into()
}

#[gpui::test]
async fn test_a_dark_drawing_shows_on_a_dark_page_and_after_a_change_of_theme(
    cx: &mut TestAppContext,
) {
    let note = "# Force\n\nBefore.\n\n![[force.svg]]\n\nAfter.\n";
    let mut vault = Vault::open(
        cx,
        &[("Force.md", note), ("force.svg", DARK_INK_SVG)],
        "Force.md",
        "",
    )
    .await;
    let svg_path = vault.folder.join("force.svg");
    let base = vault.cx.update(|_, cx| GlobalTheme::theme(cx).clone());

    for reading in [false, true] {
        if reading {
            switch(&mut vault);
        }
        let dark = themed(&base, 0x121314, 0xe4e3ec);
        vault.cx.update(|_, cx| {
            GlobalTheme::update_theme(cx, dark);
            cx.refresh_windows();
        });
        frames(&mut vault);

        let dark_page = vault.cx.update(|_, cx| page_colors(cx));
        assert!(dark_page.is_dark());
        let dark_img = load_source_in_draw(&mut vault, &svg_path)
            .expect("loaded on dark page")
            .expect("ok");
        vault.cx.update(|_, cx| {
            assert_eq!(suzuri_ink::made_for(dark_img.id, cx), Some(dark_page));
        });
        let dark_line = sample_bgra_on(&dark_img, 160, 80, 80, 30, 0x121314);
        assert!(
            suzuri_ink::contrast(dark_line, rgb(0x121314).into()) >= 3.0,
            "dark drawing must be readable on dark page (reading={reading})"
        );
        let height_dark = note_height(&mut vault);

        let light = themed(&base, 0xffffff, 0x1b1b2b);
        vault.cx.update(|_, cx| {
            GlobalTheme::update_theme(cx, light);
            cx.refresh_windows();
        });
        // Even before background finishes, the note height stays steady.
        let height_mid = note_height(&mut vault);
        assert_eq!(height_dark, height_mid);

        frames(&mut vault);
        let light_page = vault.cx.update(|_, cx| page_colors(cx));
        assert!(!light_page.is_dark());
        let light_img = load_source_in_draw(&mut vault, &svg_path)
            .expect("loaded on light page")
            .expect("ok");
        vault.cx.update(|_, cx| {
            assert_eq!(suzuri_ink::made_for(light_img.id, cx), Some(light_page));
        });
        let light_line = sample_bgra_on(&light_img, 160, 80, 80, 30, 0xffffff);
        assert!(
            suzuri_ink::contrast(light_line, rgb(0xffffff).into()) >= 3.0,
            "drawing must stay readable on light page (reading={reading})"
        );
        assert_eq!(height_dark, note_height(&mut vault));
    }
}

#[gpui::test]
fn test_a_drawing_can_be_read_in_every_callout(cx: &mut TestAppContext) {
    init_test(cx);
    let renderer = SvgRenderer::new(Arc::new(assets::Assets));
    let base = cx.read(|cx| GlobalTheme::theme(cx).clone());

    let themes = [
        ("dark-121314", themed(&base, 0x121314, 0xe4e3ec)),
        ("dark-1c1d28", themed(&base, 0x1c1d28, 0xe4e3ec)),
        ("light-ffffff", themed(&base, 0xffffff, 0x1b1b2b)),
        ("light-eeeff8", themed(&base, 0xeeeff8, 0x1b1b2b)),
    ];

    fn collect_paints(group: &Group, lines: &mut Vec<Hsla>, words: &mut Vec<Hsla>) {
        for node in group.children() {
            match node {
                Node::Group(g) => collect_paints(g, lines, words),
                Node::Path(p) => {
                    if let Some(stroke) = p.stroke()
                        && let Paint::Color(c) = stroke.paint()
                    {
                        lines.push(
                            Rgba {
                                r: f32::from(c.red) / 255.0,
                                g: f32::from(c.green) / 255.0,
                                b: f32::from(c.blue) / 255.0,
                                a: 1.0,
                            }
                            .into(),
                        );
                    }
                }
                Node::Text(t) => {
                    for chunk in t.chunks() {
                        for span in chunk.spans() {
                            if let Some(fill) = span.fill()
                                && let Paint::Color(c) = fill.paint()
                            {
                                words.push(
                                    Rgba {
                                        r: f32::from(c.red) / 255.0,
                                        g: f32::from(c.green) / 255.0,
                                        b: f32::from(c.blue) / 255.0,
                                        a: 1.0,
                                    }
                                    .into(),
                                );
                            }
                        }
                    }
                }
                Node::Image(_) => {}
            }
        }
    }

    let mut failures = Vec::new();
    for (theme_name, theme) in themes {
        cx.update(|cx| GlobalTheme::update_theme(cx, theme));
        let page = cx.read(page_colors);
        let fitted = suzuri_ink::fit(BORDERLINE_SVG.as_bytes(), &page, &renderer);
        let parsed = renderer.parse_svg(&fitted.svg).expect("parse fitted");
        let (mut lines, mut words) = (Vec::new(), Vec::new());
        collect_paints(parsed.tree().root(), &mut lines, &mut words);
        assert!(!lines.is_empty());
        assert!(!words.is_empty());

        for kind in ALL_CALLOUT_KINDS {
            let callout_bg = cx.read(|cx| {
                let page_bg = cx.theme().colors().editor_background;
                page_bg.blend(crate::reading::callout::fill(kind, cx))
            });
            for (paints, least, what) in [(&lines, 3.0, "line"), (&words, 4.5, "word")] {
                for paint in paints {
                    let ratio = suzuri_ink::contrast(*paint, callout_bg);
                    if ratio < least {
                        failures.push(format!("{theme_name} {kind:?} {what} {ratio:.2}"));
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[gpui::test]
async fn test_a_photo_is_not_touched(cx: &mut TestAppContext) {
    let mut vault = Vault::open(cx, &[("Note.md", "![](photo.png)\n")], "Note.md", "").await;
    let png_path = vault.folder.join("photo.png");
    let pixels = vec![120u8; 8 * 6 * 4];
    image::save_buffer_with_format(
        &png_path,
        &pixels,
        8,
        6,
        image::ColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .expect("save png");

    // Load through `picture_source`, which must use `RetainAllImageCache`, not `DrawingCache`.
    let _ = load_source_in_draw(&mut vault, &png_path);
    vault.cx.run_until_parked();
    let img = load_source_in_draw(&mut vault, &png_path)
        .expect("png loaded")
        .expect("ok");
    assert_eq!(
        img.size(0),
        gpui::size(gpui::DevicePixels(8), gpui::DevicePixels(6))
    );

    let editor = active(&mut vault);
    vault.cx.update(|_, cx| {
        assert_eq!(suzuri_ink::made_for(img.id, cx), None);
        let addon = editor.read(cx).addon::<LivePreviewAddon>().expect("addon");
        assert!(!addon.image_cache.read(cx).is_empty());
    });
}

#[gpui::test]
async fn test_a_failed_drawing_retries_when_it_changes_or_appears(cx: &mut TestAppContext) {
    let note = "![[broken.svg]]\n\n![[later.svg]]\n";
    let mut vault = Vault::open(
        cx,
        &[("Note.md", note), ("broken.svg", "<svg>not closed")],
        "Note.md",
        "",
    )
    .await;
    let broken_path = vault.folder.join("broken.svg");
    let later_path = vault.folder.join("later.svg");

    // 1. Corrupt SVG fails to load first, then succeeds once overwritten.
    let _ = load_source_in_draw(&mut vault, &broken_path);
    vault.cx.run_until_parked();
    let first = load_source_in_draw(&mut vault, &broken_path).expect("failed result cached");
    assert!(first.is_err(), "corrupt svg must fail first");

    vault.write("broken.svg", DARK_INK_SVG).await;
    vault.cx.run_until_parked();
    let _ = load_source_in_draw(&mut vault, &broken_path);
    vault.cx.run_until_parked();
    let repaired = load_source_in_draw(&mut vault, &broken_path)
        .expect("repaired loaded")
        .expect("repaired ok");
    vault.cx.update(|_, cx| {
        assert!(suzuri_ink::made_for(repaired.id, cx).is_some());
    });

    // 2. Missing SVG fails via `picture_source`, then loads once created on disk.
    let _ = load_source_in_draw(&mut vault, &later_path);
    vault.cx.run_until_parked();
    let missing = load_source_in_draw(&mut vault, &later_path).expect("missing error cached");
    assert!(missing.is_err(), "missing svg must fail first");

    vault.write("later.svg", DARK_INK_SVG).await;
    vault.cx.run_until_parked();
    let _ = load_source_in_draw(&mut vault, &later_path);
    vault.cx.run_until_parked();
    let appeared = load_source_in_draw(&mut vault, &later_path)
        .expect("appeared loaded")
        .expect("appeared ok");
    vault.cx.update(|_, cx| {
        assert!(suzuri_ink::made_for(appeared.id, cx).is_some());
    });
}

#[gpui::test]
async fn test_ten_drawings_scroll_and_lamp_moves_without_extra_renders(cx: &mut TestAppContext) {
    let mut note = String::from("# Ten drawings\n\n");
    let mut files_owned: Vec<(String, String)> = Vec::new();
    for i in 0..10 {
        let name = format!("fig-{i}.svg");
        note.push_str(&format!(
            "## Section {i}\n\nParagraph {i}.\n\n![[{name}]]\n\n"
        ));
        files_owned.push((
            name,
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="160" height="80" viewBox="0 0 160 80">
  <line x1="10" y1="{}" x2="150" y2="{}" stroke="#1b1b2b" stroke-width="3"/>
</svg>"##,
                20 + i * 4,
                20 + i * 4
            ),
        ));
    }
    let mut refs: Vec<(&str, &str)> = vec![("Ten.md", &note)];
    for (name, body) in &files_owned {
        refs.push((name.as_str(), body.as_str()));
    }
    let mut vault = Vault::open(cx, &refs, "Ten.md", "").await;
    let paths: Vec<PathBuf> = (0..10)
        .map(|i| vault.folder.join(format!("fig-{i}.svg")))
        .collect();

    let base = vault.cx.update(|_, cx| GlobalTheme::theme(cx).clone());
    let dark = themed(&base, 0x121314, 0xe4e3ec);
    vault.cx.update(|_, cx| GlobalTheme::update_theme(cx, dark));
    for path in &paths {
        let _ = load_source_in_draw(&mut vault, path);
    }
    vault.cx.run_until_parked();

    let mut initial_ids = Vec::with_capacity(10);
    for path in &paths {
        let img = load_source_in_draw(&mut vault, path)
            .expect("drawing loaded")
            .expect("ok");
        initial_ids.push(img.id);
    }

    // Scrolling up and down across the note causes zero new drawing renders.
    for row in [0.0f64, 5.0, 12.0, 20.0, 10.0, 0.0] {
        active(&mut vault).update_in(vault.cx, |editor, window, cx| {
            let target = editor.display_snapshot(cx).row_for_visual_y(row);
            editor.set_scroll_position(gpui::point(0., target), window, cx);
        });
        vault.cx.update(|window, cx| window.draw(cx).clear(cx));
        vault.cx.run_until_parked();
    }
    for (path, expected_id) in paths.iter().zip(&initial_ids) {
        let img = load_source_in_draw(&mut vault, path)
            .expect("cached")
            .expect("ok");
        assert_eq!(
            img.id, *expected_id,
            "scrolling must not re-render drawings"
        );
    }

    // Moving the lamp across 20 dark-side grounds (16 ms apart) causes zero
    // re-renders while moving, and settles cleanly once the lamp rests for 120 ms.
    for step in 1..=20u32 {
        vault.cx.executor().advance_clock(Duration::from_millis(16));
        let ground = 0x121314 + step * 0x010101;
        let step_theme = themed(&base, ground, 0xe4e3ec);
        vault.cx.update(|_, cx| {
            GlobalTheme::update_theme(cx, step_theme);
            lamp_pictures::set_light(
                Some(PictureLight {
                    lines: Lines::Light,
                    paper: gpui::white().opacity(0.04),
                    rim: None,
                    card: gpui::white().opacity(0.0),
                    drawing_opacity: 0.9,
                    photo_opacity: 0.7,
                    both: true,
                }),
                cx,
            );
            cx.refresh_windows();
        });
        for (path, expected_id) in paths.iter().zip(&initial_ids) {
            let img = load_source_in_draw(&mut vault, path)
                .expect("old picture stays while lamp moves")
                .expect("ok");
            assert_eq!(
                img.id, *expected_id,
                "lamp moving at step {step} must not re-render"
            );
        }
        vault.cx.run_until_parked();
    }

    // After resting 120 ms, each drawing updates once to the final ground.
    vault
        .cx
        .executor()
        .advance_clock(Duration::from_millis(120));
    vault.cx.run_until_parked();
    let final_page = vault.cx.update(|_, cx| page_colors(cx));
    for (path, old_id) in paths.iter().zip(&initial_ids) {
        let settled = load_source_in_draw(&mut vault, path)
            .expect("settled drawing")
            .expect("ok");
        assert_ne!(settled.id, *old_id);
        vault.cx.update(|_, cx| {
            assert_eq!(suzuri_ink::made_for(settled.id, cx), Some(final_page));
        });
    }
    vault.cx.update(|_, cx| lamp_pictures::set_light(None, cx));
}

#[gpui::test]
async fn test_drawings_in_tables_callouts_and_html_fit_the_page(cx: &mut TestAppContext) {
    let note = "Before.\n\n| Figure |\n| --- |\n| ![](in-table.svg) |\n\n> [!note]\n> ![[in-callout.svg]]\n\n<img src=\"in-html.svg\">\n\nAfter.\n";
    let names = ["in-table.svg", "in-callout.svg", "in-html.svg"];
    let mut files = vec![("Note.md", note)];
    files.extend(names.map(|name| (name, DARK_INK_SVG)));
    let mut vault = Vault::open(cx, &files, "Note.md", "").await;

    for (reading, ground, ink) in [(false, 0x121314, 0xe4e3ec), (true, 0xffffff, 0x1b1b2b)] {
        if reading {
            switch(&mut vault);
        }
        let base = vault.cx.update(|_, cx| GlobalTheme::theme(cx).clone());
        let theme = themed(&base, ground, ink);
        vault.cx.update(|_, cx| {
            GlobalTheme::update_theme(cx, theme);
            cx.refresh_windows();
        });
        frames(&mut vault);
        let page = vault.cx.update(|_, cx| page_colors(cx));
        let missing: Vec<&str> = names
            .into_iter()
            .filter(|name| {
                // The first load does not wait, so there is a picture for this
                // page only if the page itself asked for one.
                let path = vault.folder.join(name);
                let made = load_source_in_draw(&mut vault, &path)
                    .and_then(Result::ok)
                    .and_then(|image| vault.cx.update(|_, cx| suzuri_ink::made_for(image.id, cx)));
                made != Some(page)
            })
            .collect();
        assert!(missing.is_empty(), "reading={reading}: {missing:?}");
    }
}
