//! Sheets and figures in the light of the lamp.
//!
//! A drawing on white paper loses its paper, so that it stands on the ground of the page. At
//! night its lines turn light and its hues stay. Photos and scans are only dimmed. Pictures are
//! made anew in the background and kept, so that a step of the lamp works on no pixel.

use std::{
    collections::HashMap,
    sync::{Arc, Weak},
};

use gpui::{
    App, AppContext as _, Bounds, Corners, Global, Hsla, ImageId, Pixels, RenderImage, Rgba, Task,
    Window, fill, rgb, white,
};
use theme::{ActiveTheme as _, Oklch, hsla_to_oklch, oklch_to_hsla};

/// Below 1, pale fills and thin guides stand out more from a dark ground.
const LIFT: f32 = 0.6;
const MOST_CHROMA: f32 = 0.125;
/// How much of a picture has to be white for it to be a drawing.
const LEAST_PAPER: f32 = 0.4;
/// From here on a sheet is so white that its original does not glare on it.
const WHITE_ENOUGH: f32 = 0.9;

/// What the lamp makes of sheets and figures. While there is no such global, they are shown as
/// they are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PictureLight {
    pub lines: Lines,
    /// The paper of a sheet: white, as far as it covers the ground.
    pub paper: Hsla,
    /// The edge of a sheet, or `None` for the one it has without the lamp.
    pub rim: Option<Hsla>,
    /// What stands behind a figure in a note.
    pub card: Hsla,
    pub drawing_opacity: f32,
    pub photo_opacity: f32,
    /// Whether to have the pictures of the other side ready too, as the lamp may go there.
    pub both: bool,
}

impl Global for PictureLight {}

/// How the lines of a drawing look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lines {
    /// The picture itself, at noon.
    AsTheyAre,
    /// As printed, on a light ground.
    Dark,
    /// Turned light, on a dark ground.
    Light,
}

/// The two versions that are made of a drawing, by their lines.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Dark,
    Light,
}

impl Lines {
    fn side(self) -> Option<Side> {
        match self {
            Self::AsTheyAre => None,
            Self::Dark => Some(Side::Dark),
            Self::Light => Some(Side::Light),
        }
    }
}

/// What to paint for a picture now.
pub struct Shown {
    /// As large as the original, also while the right one is still being made.
    pub image: Arc<RenderImage>,
    pub opacity: f32,
}

/// Sets how the lamp lights pictures, or `None` for as they are.
pub fn set_light(light: Option<PictureLight>, cx: &mut App) {
    let Some(light) = light else {
        if cx.has_global::<PictureLight>() {
            cx.remove_global::<PictureLight>();
        }
        if cx.has_global::<Pictures>() {
            cx.remove_global::<Pictures>();
        }
        suzuri_ink::set_keep_both(false, cx);
        return;
    };
    if self::light(cx) == Some(light) {
        return;
    }
    cx.set_global(light);
    suzuri_ink::set_keep_both(light.both, cx);
    if !light.both && cx.has_global::<Pictures>() {
        for picture in cx.global_mut::<Pictures>().0.values_mut() {
            if light.lines != Lines::Light {
                picture.light = Version::Missing;
            }
            if light.lines != Lines::Dark {
                picture.dark = Version::Missing;
            }
        }
    }
}

pub fn light(cx: &App) -> Option<PictureLight> {
    cx.try_global::<PictureLight>().copied()
}

/// The paper of a sheet, also of one that is still to be drawn.
pub fn paper(cx: &App) -> Hsla {
    light(cx).map_or_else(white, |light| light.paper)
}

/// The edge of a sheet, or the one it has without the lamp.
pub fn rim(cx: &App, without_lamp: Hsla) -> Hsla {
    light(cx)
        .and_then(|light| light.rim)
        .unwrap_or(without_lamp)
}

/// The colours of the page a drawing stands on, taking the active theme and
/// any lamp card into account.
pub fn page_colors(cx: &App) -> suzuri_ink::PageColors {
    let colors = cx.theme().colors();
    let background = opaque(colors.editor_background);
    let (ground, strength) = match light(cx) {
        Some(light) => (over(light.card, background), light.drawing_opacity),
        None => (background, 1.0),
    };
    let fg = opaque(colors.editor_foreground);
    let ink = if suzuri_ink::contrast(fg, ground) >= 4.5 {
        fg
    } else {
        let black: Hsla = rgb(0x000000).into();
        let pure_white: Hsla = rgb(0xffffff).into();
        if suzuri_ink::contrast(black, ground) >= suzuri_ink::contrast(pure_white, ground) {
            black
        } else {
            pure_white
        }
    };
    suzuri_ink::PageColors {
        ground,
        ink,
        strength,
        is_print: false,
    }
}

fn opaque(color: Hsla) -> Hsla {
    let rgba = Rgba::from(color);
    Hsla::from(Rgba { a: 1.0, ..rgba })
}

fn over(fg: Hsla, bg: Hsla) -> Hsla {
    let a = fg.a.clamp(0.0, 1.0);
    let f = Rgba::from(fg);
    let b = Rgba::from(bg);
    Hsla::from(Rgba {
        r: (f.r * a + b.r * (1.0 - a)).clamp(0.0, 1.0),
        g: (f.g * a + b.g * (1.0 - a)).clamp(0.0, 1.0),
        b: (f.b * a + b.b * (1.0 - a)).clamp(0.0, 1.0),
        a: 1.0,
    })
}

/// What to paint for a picture. While a picture is still being made the original is there for
/// its size alone, unless it stands on white anyway.
pub fn show(original: &Arc<RenderImage>, cx: &mut App) -> Shown {
    let as_it_is = |opacity| Shown {
        image: original.clone(),
        opacity,
    };
    if let Some(made) = suzuri_ink::made_for(original.id, cx) {
        let current = page_colors(cx);
        let opacity = if made.is_dark() != current.is_dark() {
            0.0
        } else {
            current.strength
        };
        return as_it_is(opacity);
    }
    let Some(light) = light(cx) else {
        return as_it_is(1.);
    };
    // Pictures that move are left alone, and dimmed like photos.
    if original.frame_count() > 1 {
        return as_it_is(light.photo_opacity);
    }
    for side in [Side::Dark, Side::Light] {
        if light.both || light.lines.side() == Some(side) {
            make(original, side, cx);
        }
    }
    let Some(side) = light.lines.side() else {
        return as_it_is(1.);
    };
    let made = cx
        .try_global::<Pictures>()
        .and_then(|pictures| pictures.0.get(&original.id));
    match made.map(|picture| picture.version(side)) {
        Some(Version::Made(Some(image))) => Shown {
            image: image.clone(),
            opacity: light.drawing_opacity,
        },
        Some(Version::Made(None)) => as_it_is(light.photo_opacity),
        _ if side == Side::Dark && light.paper.a >= WHITE_ENOUGH => as_it_is(1.),
        _ => as_it_is(0.),
    }
}

/// Paints the card behind a figure in a note, and gives what to paint on it and how strongly.
pub fn paint_figure(
    original: Arc<RenderImage>,
    bounds: Bounds<Pixels>,
    corners: Corners<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> (Arc<RenderImage>, f32) {
    if let Some(light) = light(cx) {
        window.paint_quad(fill(bounds, light.card).corner_radii(corners));
    }
    let Shown { image, opacity } = show(&original, cx);
    (image, opacity)
}

/// The pictures made so far, by the original they are of.
#[derive(Default)]
struct Pictures(HashMap<ImageId, Picture>);

impl Global for Pictures {}

struct Picture {
    original: Weak<RenderImage>,
    dark: Version,
    light: Version,
}

enum Version {
    Missing,
    Coming {
        _task: Task<()>,
    },
    /// Without an image for a photo, of which the original is shown.
    Made(Option<Arc<RenderImage>>),
}

impl Picture {
    fn version(&self, side: Side) -> &Version {
        match side {
            Side::Dark => &self.dark,
            Side::Light => &self.light,
        }
    }

    fn version_mut(&mut self, side: Side) -> &mut Version {
        match side {
            Side::Dark => &mut self.dark,
            Side::Light => &mut self.light,
        }
    }
}

/// Starts to make a picture unless it is there or on its way.
fn make(original: &Arc<RenderImage>, side: Side, cx: &mut App) {
    let id = original.id;
    let known = cx
        .try_global::<Pictures>()
        .and_then(|pictures| pictures.0.get(&id))
        .is_some_and(|picture| !matches!(picture.version(side), Version::Missing));
    if known {
        return;
    }
    let source = Arc::downgrade(original);
    let making = cx.background_spawn(async move {
        let source = source.upgrade()?;
        if !is_drawing(&source) {
            return None;
        }
        match side {
            Side::Dark => without_paper(&source),
            Side::Light => with_light_lines(&source),
        }
    });
    let task = cx.spawn(async move |cx| {
        let made = making.await;
        cx.update(|cx| {
            if !cx.has_global::<Pictures>() {
                return;
            }
            if let Some(picture) = cx.global_mut::<Pictures>().0.get_mut(&id) {
                *picture.version_mut(side) = Version::Made(made);
                cx.refresh_windows();
            }
        });
    });
    let pictures = cx.default_global::<Pictures>();
    // Whoever showed the original has let go of it, so nobody asks for these again.
    pictures
        .0
        .retain(|_, picture| picture.original.strong_count() > 0);
    let picture = pictures.0.entry(id).or_insert_with(|| Picture {
        original: Arc::downgrade(original),
        dark: Version::Missing,
        light: Version::Missing,
    });
    *picture.version_mut(side) = Version::Coming { _task: task };
}

/// A drawing without its white paper. On white it looks like the original.
fn without_paper(picture: &RenderImage) -> Option<Arc<RenderImage>> {
    map_pixels(picture, |color| {
        let paper = color.into_iter().min().unwrap_or(255);
        let alpha = 255 - paper;
        // What has no alpha still gives colour to its neighbours when the image is scaled.
        let [blue, green, red] = color.map(|channel| share(channel - paper, alpha, 0));
        [blue, green, red, alpha]
    })
}

/// A drawing for a dark ground: no paper, black lines light, each hue as it was.
fn with_light_lines(picture: &RenderImage) -> Option<Arc<RenderImage>> {
    map_pixels(picture, |color| {
        let [b, g, r] = color.map(|channel| f32::from(channel) / 255.0);
        let oklch = hsla_to_oklch(Rgba { r, g, b, a: 1.0 }.into());
        let turned = Oklch {
            l: (1.0 - oklch.l).max(0.0).powf(LIFT),
            chroma: oklch.chroma.min(MOST_CHROMA),
            hue: oklch.hue,
        };
        let turned = Rgba::from(in_reach(turned));
        let turned = [turned.b, turned.g, turned.r].map(|channel| (channel * 255.0).round() as u8);
        let alpha = turned.into_iter().max().unwrap_or(0);
        let [blue, green, red] = turned.map(|channel| share(channel, alpha, 255));
        [blue, green, red, alpha]
    })
}

/// A colour with less chroma if a screen cannot show it. Cut off at the most it can show, dark
/// yellow would be brown.
fn in_reach(mut color: Oklch) -> Hsla {
    // Lightness, and the hue and chroma as a point.
    let place = |color: Oklch| {
        let (sin, cos) = color.hue.to_radians().sin_cos();
        [color.l, color.chroma * cos, color.chroma * sin]
    };
    loop {
        let shown = oklch_to_hsla(color, 1.0);
        let (wanted, reached) = (place(color), place(hsla_to_oklch(shown)));
        let is_near = |(wanted, reached): (f32, f32)| (wanted - reached).abs() < 0.003;
        if color.chroma < 0.01 || wanted.into_iter().zip(reached).all(is_near) {
            return shown;
        }
        color.chroma *= 0.85;
    }
}

/// Whether a picture is drawn on white or on nothing, unlike a photo or a scan. One with light
/// lines on nothing was made for a dark page and counts as a photo, as it would vanish.
fn is_drawing(picture: &RenderImage) -> bool {
    let Some(pixels) = picture.as_bytes(0) else {
        return false;
    };
    let (mut paper, mut clear, mut dark, mut all) = (0usize, 0usize, 0usize, 0usize);
    for pixel in pixels.chunks_exact(4).step_by(7) {
        let color = on_white(pixel);
        paper += usize::from(color.iter().all(|channel| *channel >= 244));
        clear += usize::from(pixel[3] < 16);
        dark += usize::from(color.iter().any(|channel| *channel < 128));
        all += 1;
    }
    let is_most = |count: usize| count as f32 > LEAST_PAPER * all as f32;
    is_most(paper) && (!is_most(clear) || dark > 0)
}

/// A channel as it is before its alpha is applied.
fn share(channel: u8, alpha: u8, without_alpha: u8) -> u8 {
    if alpha == 0 {
        return without_alpha;
    }
    (f32::from(channel) / f32::from(alpha) * 255.0).round() as u8
}

/// The colour of a BGRA pixel on white.
fn on_white(pixel: &[u8]) -> [u8; 3] {
    let alpha = u32::from(pixel[3]);
    [0, 1, 2].map(|channel| ((u32::from(pixel[channel]) * alpha + 255 * (255 - alpha)) / 255) as u8)
}

fn map_pixels(picture: &RenderImage, map: impl Fn([u8; 3]) -> [u8; 4]) -> Option<Arc<RenderImage>> {
    let mut pixels = picture.as_bytes(0)?.to_vec();
    let mut known = HashMap::<[u8; 3], [u8; 4]>::new();
    let mut last = ([255u8; 4], map([255; 3]));
    for pixel in pixels.chunks_exact_mut(4) {
        if *pixel != last.0 {
            let color = on_white(pixel);
            let mapped = *known.entry(color).or_insert_with(|| map(color));
            last = ([pixel[0], pixel[1], pixel[2], pixel[3]], mapped);
        }
        pixel.copy_from_slice(&last.1);
    }
    picture.with_pixels(pixels).map(Arc::new)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_page_image;
    use gpui::{TestAppContext, rgb};
    use image::{Frame, ImageBuffer};
    use ui::utils::calculate_contrast_ratio;

    const DARK_GROUNDS: [u32; 3] = [0x2b2c3d, 0x1c1d28, 0x16161e];

    fn invented_sheet_pdf() -> String {
        let mut drawing = String::from("BT /F1 11 Tf 14 TL 60 730 Td\n");
        for line in 1..=30 {
            drawing.push_str(&format!(
                "({line}. A rod of length L = {line}.0 m carries load F = {}.0 kN.) Tj T*\n",
                line * 3
            ));
        }
        drawing.push_str("ET\n");
        // Pale cream box, blue line, red line, black ink bar.
        drawing.push_str("1 0.95 0.75 rg 330 40 200 50 re f\n");
        drawing.push_str("0 0 0.8 RG 6 w 60 60 m 300 60 l S\n");
        drawing.push_str("0.8 0 0 RG 6 w 60 45 m 300 45 l S\n");
        drawing.push_str("0 g 330 20 200 10 re f\n");

        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R \
             /Resources << /Font << /F1 5 0 R >> >> >>"
                .to_string(),
            format!(
                "<< /Length {} >>\nstream\n{drawing}endstream",
                drawing.len()
            ),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        ];
        let mut pdf = "%PDF-1.7\n".to_string();
        let mut offsets = Vec::new();
        for (index, object) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.push_str(&format!("{} 0 obj\n{object}\nendobj\n", index + 1));
        }
        let table = pdf.len();
        pdf.push_str(&format!(
            "xref\n0 {}\n0000000000 65535 f \n",
            objects.len() + 1
        ));
        for offset in offsets {
            pdf.push_str(&format!("{offset:010} 00000 n \n"));
        }
        pdf.push_str(&format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n",
            objects.len() + 1
        ));
        pdf
    }

    fn composite_on(pixel: &[u8], ground: Rgba) -> Rgba {
        let [blue, green, red, alpha] = [0, 1, 2, 3].map(|i| f32::from(pixel[i]) / 255.0);
        let mix = |over: f32, under: f32| over * alpha + under * (1.0 - alpha);
        Rgba {
            r: mix(red, ground.r),
            g: mix(green, ground.g),
            b: mix(blue, ground.b),
            a: 1.0,
        }
    }

    fn sample_sheet(picture: &RenderImage, x_pt: f32, y_pt: f32, ground: u32) -> Hsla {
        let width = i32::from(picture.size(0).width) as usize;
        let scale = width as f32 / 595.0;
        let column = (x_pt * scale) as usize;
        let row = ((842.0 - y_pt) * scale) as usize;
        let pixels = picture.as_bytes(0).expect("sheet frame");
        let start = (row * width + column) * 4;
        composite_on(&pixels[start..start + 4], rgb(ground)).into()
    }

    fn make_photo(lightest: f32) -> Arc<RenderImage> {
        let mut grain = 7u32;
        let mut pixels = Vec::with_capacity(400 * 300 * 4);
        for row in 0..300 {
            for col in 0..400 {
                grain = grain.wrapping_mul(1_103_515_245).wrapping_add(12345);
                let noise = (grain >> 16) as f32 % 12.0;
                let light = (row as f32 / 70.0).sin() * (col as f32 / 90.0).cos() * 0.5 + 0.5;
                let v = (light * lightest + noise).min(255.0) as u8;
                pixels.extend_from_slice(&[v / 2, v - v / 4, v, 255]);
            }
        }
        let buffer = ImageBuffer::from_raw(400, 300, pixels).expect("photo buffer");
        Arc::new(RenderImage::new(vec![Frame::new(buffer)]))
    }

    fn make_drawing() -> Arc<RenderImage> {
        let mut pixels = vec![255u8; 200 * 120 * 4];
        // Draw a blue horizontal line and a black vertical stroke on white paper.
        for x in 20..180 {
            for y in 55..61 {
                let offset = (y * 200 + x) * 4;
                pixels[offset..offset + 4].copy_from_slice(&[210, 90, 30, 255]);
            }
        }
        for y in 15..105 {
            for x in 20..26 {
                let offset = (y * 200 + x) * 4;
                pixels[offset..offset + 4].copy_from_slice(&[20, 20, 20, 255]);
            }
        }
        let buffer = ImageBuffer::from_raw(200, 120, pixels).expect("drawing buffer");
        Arc::new(RenderImage::new(vec![Frame::new(buffer)]))
    }

    fn make_grainy_scan() -> Arc<RenderImage> {
        let mut grain = 19u32;
        let mut pixels = Vec::with_capacity(200 * 150 * 4);
        for y in 0..150 {
            for x in 0..200 {
                grain = grain.wrapping_mul(1_103_515_245).wrapping_add(12345);
                let noise = ((grain >> 16) % 16) as u8;
                let base = if (y % 20) < 3 && (20..180).contains(&x) {
                    40u8
                } else {
                    218u8
                };
                let b = base.saturating_add(noise);
                let g = base.saturating_add(noise / 2);
                let r = base.saturating_add(noise);
                pixels.extend_from_slice(&[b, g, r, 255]);
            }
        }
        let buffer = ImageBuffer::from_raw(200, 150, pixels).expect("scan buffer");
        Arc::new(RenderImage::new(vec![Frame::new(buffer)]))
    }

    #[test]
    fn test_sheet_has_light_lines_at_night_and_keeps_its_hues() {
        let page = render_page_image(invented_sheet_pdf().as_bytes(), 0, 800)
            .expect("sheet renders")
            .image;
        assert!(is_drawing(&page));

        let day = without_paper(&page).expect("day mapping");
        let night = with_light_lines(&page).expect("night mapping");

        let original = page.as_bytes(0).expect("original pixels");
        let day_pixels = day.as_bytes(0).expect("day pixels");
        let max_day_diff = original
            .chunks_exact(4)
            .zip(day_pixels.chunks_exact(4))
            .map(|(old, new)| {
                let Rgba { r, g, b, .. } = composite_on(new, rgb(0xffffff));
                let [ob, og, or] = [0, 1, 2].map(|i| f32::from(old[i]) / 255.0);
                (r - or).abs().max((g - og).abs()).max((b - ob).abs()) * 255.0
            })
            .fold(0.0f32, f32::max);
        assert!(
            max_day_diff <= 1.0,
            "day differs on white by {max_day_diff}"
        );

        for ground in DARK_GROUNDS {
            let paper = sample_sheet(&night, 30.0, 820.0, ground);
            assert_eq!(Rgba::from(paper), Rgba::from(Hsla::from(rgb(ground))));

            let ink_contrast =
                calculate_contrast_ratio(sample_sheet(&night, 430.0, 25.0, ground), paper);
            assert!(ink_contrast > 7.0, "ink contrast too low: {ink_contrast}");

            let pale = hsla_to_oklch(sample_sheet(&night, 430.0, 65.0, ground));
            assert!(
                pale.l - hsla_to_oklch(paper).l > 0.02,
                "pale fill disappeared on dark ground"
            );

            for (x, y) in [(180.0, 60.0), (180.0, 45.0)] {
                let shown = sample_sheet(&night, x, y, ground);
                let line_contrast = calculate_contrast_ratio(shown, paper);
                assert!(
                    line_contrast > 3.0,
                    "line contrast too low: {line_contrast}"
                );
                let original_hue = hsla_to_oklch(sample_sheet(&page, x, y, 0xffffff)).hue;
                let delta = (hsla_to_oklch(shown).hue - original_hue).abs();
                let hue_shift = delta.min(360.0 - delta);
                assert!(hue_shift < 25.0, "hue shifted too far: {hue_shift}");
            }
        }
    }

    /// Lines of one colour on nothing.
    fn make_lines(color: [u8; 3]) -> RenderImage {
        let [blue, green, red] = color;
        let pixels = (0..200 * 100)
            .flat_map(|index| [blue, green, red, if index / 200 % 20 < 2 { 255 } else { 0 }])
            .collect::<Vec<u8>>();
        let buffer = ImageBuffer::from_raw(200, 100, pixels).expect("as many pixels");
        RenderImage::new(vec![Frame::new(buffer)])
    }

    #[test]
    fn test_yellow_is_no_brown_at_night() {
        let hue = |pixel: &[u8]| hsla_to_oklch(composite_on(pixel, rgb(0x000000)).into()).hue;
        for yellow in [[209, 245, 255], [0, 255, 255]] {
            let day = make_lines(yellow);
            let night = with_light_lines(&day).expect("night mapping");
            let hues = [&day, &night].map(|picture| {
                let pixels = picture.as_bytes(0).expect("pixels");
                let line = pixels.chunks_exact(4).find(|pixel| pixel[3] > 0);
                hue(line.expect("a line"))
            });
            assert!((hues[0] - hues[1]).abs() < 12.0, "{hues:?}");
        }
    }

    #[test]
    fn test_drawings_are_told_from_photos_and_scans() {
        assert!(is_drawing(&make_drawing()));
        assert!(is_drawing(&make_lines([20, 20, 20])));
        assert!(!is_drawing(&make_photo(250.0)));
        assert!(!is_drawing(&make_photo(120.0)));
        assert!(!is_drawing(&make_grainy_scan()));
        // Made for a dark page: turned over it would vanish at night.
        assert!(!is_drawing(&make_lines([240, 235, 230])));
    }

    #[gpui::test]
    async fn test_pictures_are_made_once_and_never_glare_before(cx: &mut TestAppContext) {
        let (drawing, photo) = (make_drawing(), make_photo(220.0));
        let night = PictureLight {
            lines: Lines::Light,
            paper: white().opacity(0.04),
            rim: None,
            card: white().opacity(0.),
            drawing_opacity: 0.9,
            photo_opacity: 0.7,
            both: false,
        };
        let shown = |picture: &Arc<RenderImage>, cx: &mut TestAppContext| {
            cx.update(|cx| {
                let Shown { image, opacity } = show(picture, cx);
                assert_eq!(image.size(0), picture.size(0));
                (image.id, opacity)
            })
        };
        assert_eq!(shown(&drawing, cx), (drawing.id, 1.));

        cx.update(|cx| set_light(Some(night), cx));
        assert_eq!(shown(&drawing, cx), (drawing.id, 0.));
        cx.run_until_parked();
        let (dark_version, opacity) = shown(&drawing, cx);
        assert_ne!(dark_version, drawing.id);
        assert_eq!(opacity, 0.9);
        shown(&photo, cx);
        cx.run_until_parked();
        assert_eq!(shown(&photo, cx), (photo.id, 0.7));

        // Another strength of the same side makes nothing new, and the other side is there
        // before it is needed while the lamp is open.
        let deeper = PictureLight {
            drawing_opacity: 0.8,
            both: true,
            ..night
        };
        cx.update(|cx| set_light(Some(deeper), cx));
        assert_eq!(shown(&drawing, cx), (dark_version, 0.8));
        cx.run_until_parked();
        let day = PictureLight {
            lines: Lines::Dark,
            paper: white().opacity(0.4),
            ..deeper
        };
        cx.update(|cx| set_light(Some(day), cx));
        assert_eq!(shown(&drawing, cx).1, 0.8);

        // What belongs to a picture that is gone goes too.
        drop(drawing);
        let another = make_drawing();
        shown(&another, cx);
        cx.update(|cx| {
            assert_eq!(cx.global::<Pictures>().0.len(), 2);
            set_light(None, cx);
            assert!(!cx.has_global::<Pictures>());
        });
        assert_eq!(shown(&photo, cx), (photo.id, 1.));
    }

    #[gpui::test]
    async fn a_drawing_made_for_the_page_is_not_turned_again(cx: &mut TestAppContext) {
        use gpui::{Context, ImageSource, IntoElement, Render, img};
        use std::cell::RefCell;
        use std::path::Path;
        use std::rc::Rc;
        use theme::{GlobalTheme, Theme};

        let dir = tempfile::tempdir().expect("tempdir");
        let svg_path: Arc<Path> = dir.path().join("adapted.svg").into();
        std::fs::write(
            &svg_path,
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="60" viewBox="0 0 100 60">
  <line x1="10" y1="30" x2="90" y2="30" stroke="#1b1b2b" stroke-width="4"/>
</svg>"##,
        )
        .expect("write svg");

        cx.update(|cx| {
            let store = settings::SettingsStore::test(cx);
            cx.set_global(store);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
        });

        let make_theme = |base: &Theme, bg: u32, fg: u32| {
            let mut theme = base.clone();
            theme.styles.colors.editor_background = rgb(bg).into();
            theme.styles.colors.editor_foreground = rgb(fg).into();
            Arc::new(theme)
        };
        let (dark_theme, light_theme) = cx.read(|cx| {
            let base = GlobalTheme::theme(cx).as_ref();
            (
                make_theme(base, 0x121314, 0xe4e3ec),
                make_theme(base, 0xffffff, 0x1b1b2b),
            )
        });

        cx.update(|cx| {
            GlobalTheme::update_theme(cx, dark_theme.clone());
        });

        let night = PictureLight {
            lines: Lines::Light,
            paper: white().opacity(0.04),
            rim: None,
            card: white().opacity(0.0),
            drawing_opacity: 0.85,
            photo_opacity: 0.7,
            both: false,
        };
        cx.update(|cx| set_light(Some(night), cx));

        let dark_page = cx.read(page_colors);
        assert!(dark_page.is_dark());
        assert_eq!(dark_page.strength, 0.85);

        struct CacheView {
            cache: gpui::Entity<suzuri_ink::DrawingCache>,
            file: Arc<Path>,
            loaded: Rc<RefCell<Option<Arc<RenderImage>>>>,
        }
        impl Render for CacheView {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let cache = self.cache.clone();
                let file = Arc::clone(&self.file);
                let loaded = Rc::clone(&self.loaded);
                img(ImageSource::from(
                    move |window: &mut Window, cx: &mut App| {
                        let page = page_colors(cx);
                        let res = cache.update(cx, |cache, cx| cache.load(&file, page, window, cx));
                        if let Some(Ok(image)) = &res {
                            *loaded.borrow_mut() = Some(image.clone());
                        }
                        res
                    },
                ))
            }
        }

        let cache = cx.update(suzuri_ink::DrawingCache::new);
        let loaded = Rc::new(RefCell::new(None));
        let loaded_clone = Rc::clone(&loaded);
        let (_view, vcx) = cx.add_window_view(move |_window, _cx| CacheView {
            cache,
            file: svg_path,
            loaded: loaded_clone,
        });
        vcx.refresh().expect("refresh");
        vcx.run_until_parked();
        vcx.refresh().expect("refresh");

        let dark_drawing = loaded.borrow().clone().expect("dark drawing loaded");
        vcx.read(|cx| assert_eq!(suzuri_ink::made_for(dark_drawing.id, cx), Some(dark_page)));

        // On the dark page with the lamp on: returned verbatim at drawing_opacity,
        // never turned again by `Pictures`.
        vcx.update(|_window, cx| {
            let Shown { image, opacity } = show(&dark_drawing, cx);
            assert_eq!(image.id, dark_drawing.id);
            assert_eq!(opacity, night.drawing_opacity);
            assert!(
                cx.try_global::<Pictures>()
                    .is_none_or(|p| !p.0.contains_key(&dark_drawing.id))
            );
        });

        // Holding "as printed" (white card over dark background): `page_colors`
        // switches to black ink on white, and the dark drawing hides at opacity 0.
        let printed = PictureLight {
            lines: Lines::Dark,
            paper: white().opacity(1.0),
            card: white().opacity(1.0),
            drawing_opacity: 1.0,
            ..night
        };
        vcx.update(|_window, cx| {
            set_light(Some(printed), cx);
            let printed_page = page_colors(cx);
            assert!(!printed_page.is_dark());
            assert_eq!(Rgba::from(printed_page.ground), rgb(0xffffff));
            assert_eq!(Rgba::from(printed_page.ink), rgb(0x000000));
            let Shown { image, opacity } = show(&dark_drawing, cx);
            assert_eq!(image.id, dark_drawing.id);
            assert_eq!(opacity, 0.0);
        });

        // Without the lamp, on a light theme: a drawing made for a dark page is
        // still hidden at opacity 0 until its light replacement arrives.
        vcx.update(|_window, cx| {
            set_light(None, cx);
            GlobalTheme::update_theme(cx, light_theme);
            let Shown { image, opacity } = show(&dark_drawing, cx);
            assert_eq!(image.id, dark_drawing.id);
            assert_eq!(opacity, 0.0);
        });
    }
}
