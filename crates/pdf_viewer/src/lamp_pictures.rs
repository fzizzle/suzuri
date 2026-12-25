//! Adapts PDF pages and figures to the lamp's light.
//!
//! Drawings on white paper lose their paper so they take the page's ground; at
//! night their ink turns light while hues stay recognisable. Photos and scans
//! keep their colours and are only dimmed. Mapping runs off the UI thread and
//! results are cached by [`ImageId`], so stepping the lamp costs no pixel work
//! and an unready page never flashes white.

use std::{collections::HashMap, sync::Arc};

use gpui::{
    App, Global, Hsla, ImageId, RenderImage, Rgba, Task, rgb, transparent_black, white,
};
use image::{Frame, ImageBuffer};
use theme::{Oklch, hsla_to_oklch, oklch_to_hsla};

/// Below 1, pale fills and thin guides stand out more from a dark ground.
const LIFT: f32 = 0.6;
const MOST_CHROMA: f32 = 0.125;
/// How much brightness a photo keeps at night.
const PHOTO_AT_NIGHT: f32 = 0.72;
/// Minimum share of near-white paper pixels for a picture to count as a drawing.
const LEAST_PAPER_SHARE: f32 = 0.4;
/// Upper bound on cached mapped bitmaps before least-recently-used entries are evicted.
const MAX_CACHE_BYTES: usize = 96 * 1024 * 1024;
/// Where the ink switches between light and dark as a sheet fades to white paper.
const PRINTED_FLIP: f32 = 0.45;

/// Whether a picture is drawn on light paper or is a continuous-tone photo/scan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PictureKind {
    Drawing,
    Photo,
}

/// How the lamp is currently lighting sheets and figures.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PictureTone {
    /// Turned off, or at noon: everything is drawn as today.
    Original,
    /// Shaded daylight: drawings drop their white paper onto the toned ground.
    ShadedDay { sheet_paper: Hsla, sheet_rim: Hsla },
    /// Night: drawings invert onto dark paper, photos are dimmed.
    Night {
        sheet_paper: Hsla,
        sheet_rim: Hsla,
        opacity: f32,
    },
}

/// Global picture lighting state set by the lamp.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LampPictureState {
    pub tone: PictureTone,
    /// `0.0` = adapted to the lamp, `1.0` = shown as printed (Space held).
    pub as_printed: f32,
    /// Page ground behind sheets and figures.
    pub ground: Hsla,
}

impl Global for LampPictureState {}

/// What a caller should paint for an image or PDF page right now.
pub struct ResolvedPicture {
    /// `None` while the mapped image is still being prepared off the UI thread.
    /// Callers must show only the non-glaring paper/ground box until this is `Some`.
    pub image: Option<Arc<RenderImage>>,
    pub opacity: f32,
    /// Optional card fill behind a figure in a note when showing "as printed" at night.
    pub figure_card: Option<Hsla>,
    pub kind: Option<PictureKind>,
}

/// Sets or clears the global lamp picture state.
pub fn set_state(state: Option<LampPictureState>, cx: &mut App) {
    match state {
        Some(state) => cx.set_global(state),
        None => {
            if cx.has_global::<LampPictureState>() {
                cx.remove_global::<LampPictureState>();
            }
        }
    }
}

/// Returns the current lamp picture state, if any.
pub fn state(cx: &App) -> Option<LampPictureState> {
    cx.try_global::<LampPictureState>().copied()
}

/// Whether the lamp is currently altering sheets and figures.
pub fn is_active(cx: &App) -> bool {
    state(cx).is_some_and(|state| !matches!(state.tone, PictureTone::Original))
}

/// The paper fill behind a PDF sheet (both rendered and while waiting).
pub fn sheet_paper(cx: &App) -> Hsla {
    let Some(state) = state(cx) else {
        return white();
    };
    let printed = state.as_printed.clamp(0.0, 1.0);
    match state.tone {
        PictureTone::Original => white(),
        PictureTone::ShadedDay { sheet_paper, .. } | PictureTone::Night { sheet_paper, .. } => {
            if printed <= 0.0 {
                sheet_paper
            } else if printed >= 1.0 {
                white()
            } else {
                blend_opaque(sheet_paper, white(), printed)
            }
        }
    }
}

/// Optional border color around a PDF sheet when the lamp is active.
pub fn sheet_rim(cx: &App) -> Option<Hsla> {
    let state = state(cx)?;
    match state.tone {
        PictureTone::Original => None,
        PictureTone::ShadedDay { sheet_rim, .. } | PictureTone::Night { sheet_rim, .. } => {
            if state.as_printed > 0.5 {
                Some(transparent_black())
            } else {
                Some(sheet_rim)
            }
        }
    }
}

/// Resolves the image to paint for `original` under the current lamp state.
///
/// When the lamp is off, at day (`Original`), or showing as printed, returns
/// `original` immediately with no background work. Otherwise returns the cached
/// adapted image, or spawns background mapping and returns `image: None` until
/// ready so no white flash occurs.
pub fn resolve(original: &Arc<RenderImage>, cx: &mut App) -> ResolvedPicture {
    let Some(state) = state(cx) else {
        return ResolvedPicture {
            image: Some(original.clone()),
            opacity: 1.0,
            figure_card: None,
            kind: None,
        };
    };
    let printed = state.as_printed.clamp(0.0, 1.0);
    let figure_card = |kind: Option<PictureKind>| -> Option<Hsla> {
        if printed <= 0.0 || matches!(kind, Some(PictureKind::Photo)) {
            return None;
        }
        match state.tone {
            PictureTone::Night { .. } => {
                let card: Hsla = rgb(0xf6f8fd).into();
                Some(card.opacity(printed))
            }
            PictureTone::ShadedDay { .. } | PictureTone::Original => None,
        }
    };

    match state.tone {
        PictureTone::Original => ResolvedPicture {
            image: Some(original.clone()),
            opacity: 1.0,
            figure_card: None,
            kind: None,
        },
        _ if printed >= PRINTED_FLIP => {
            let kind = cx
                .try_global::<LampPictureCache>()
                .and_then(|cache| cache.kind_of(original.id));
            ResolvedPicture {
                image: Some(original.clone()),
                opacity: 1.0,
                figure_card: figure_card(kind),
                kind,
            }
        }
        PictureTone::ShadedDay { .. } => match lookup_or_queue(original, cx) {
            Lookup::Ready {
                kind: PictureKind::Drawing,
                day,
                ..
            } => ResolvedPicture {
                image: Some(day.unwrap_or_else(|| original.clone())),
                opacity: 1.0,
                figure_card: None,
                kind: Some(PictureKind::Drawing),
            },
            Lookup::Ready {
                kind: PictureKind::Photo,
                ..
            } => ResolvedPicture {
                image: Some(original.clone()),
                opacity: 1.0,
                figure_card: None,
                kind: Some(PictureKind::Photo),
            },
            Lookup::Pending => ResolvedPicture {
                image: None,
                opacity: 1.0,
                figure_card: None,
                kind: None,
            },
        },
        PictureTone::Night { opacity, .. } => match lookup_or_queue(original, cx) {
            Lookup::Ready { kind, night, .. } => ResolvedPicture {
                image: Some(night.unwrap_or_else(|| original.clone())),
                opacity,
                figure_card: figure_card(Some(kind)),
                kind: Some(kind),
            },
            Lookup::Pending => ResolvedPicture {
                image: None,
                opacity,
                figure_card: None,
                kind: None,
            },
        },
    }
}

/// Opacity multiplier for figures in notes under the current lamp state.
pub fn figure_opacity(cx: &App) -> f32 {
    let Some(state) = state(cx) else {
        return 1.0;
    };
    if state.as_printed >= PRINTED_FLIP {
        return 1.0;
    }
    match state.tone {
        PictureTone::Night { opacity, .. } => opacity,
        PictureTone::Original | PictureTone::ShadedDay { .. } => 1.0,
    }
}

/// Optional paper card behind a figure in a note when showing "as printed" at night.
pub fn figure_card(cx: &App) -> Option<Hsla> {
    let state = state(cx)?;
    let printed = state.as_printed.clamp(0.0, 1.0);
    if printed <= 0.0 {
        return None;
    }
    match state.tone {
        PictureTone::Night { .. } => {
            let card: Hsla = rgb(0xf6f8fd).into();
            Some(card.opacity(printed))
        }
        PictureTone::Original | PictureTone::ShadedDay { .. } => None,
    }
}

/// Drops all cached mapped pictures (e.g. when tearing down).
pub fn clear_cache(cx: &mut App) {
    if !cx.has_global::<LampPictureCache>() {
        return;
    }
    let images = cx.update_global::<LampPictureCache, _>(|cache, _| cache.take_all_images());
    for image in images {
        cx.drop_image(image, None);
    }
}

enum Lookup {
    Pending,
    Ready {
        kind: PictureKind,
        day: Option<Arc<RenderImage>>,
        night: Option<Arc<RenderImage>>,
    },
}

struct MappedVersions {
    kind: PictureKind,
    day: Option<Arc<RenderImage>>,
    night: Option<Arc<RenderImage>>,
}

enum CacheEntry {
    Pending {
        _task: Task<()>,
    },
    Ready {
        kind: PictureKind,
        day: Option<Arc<RenderImage>>,
        night: Option<Arc<RenderImage>>,
        bytes: usize,
        last_used: u64,
    },
}

#[derive(Default)]
struct LampPictureCache {
    entries: HashMap<ImageId, CacheEntry>,
    clock: u64,
}

impl Global for LampPictureCache {}

impl LampPictureCache {
    fn kind_of(&self, id: ImageId) -> Option<PictureKind> {
        match self.entries.get(&id) {
            Some(CacheEntry::Ready { kind, .. }) => Some(*kind),
            _ => None,
        }
    }

    fn evict_if_needed(&mut self, keep: ImageId) -> Vec<Arc<RenderImage>> {
        let total: usize = self
            .entries
            .values()
            .map(|entry| match entry {
                CacheEntry::Ready { bytes, .. } => *bytes,
                CacheEntry::Pending { .. } => 0,
            })
            .sum();
        if total <= MAX_CACHE_BYTES {
            return Vec::new();
        }
        let mut ready: Vec<(ImageId, u64, usize)> = self
            .entries
            .iter()
            .filter_map(|(&id, entry)| match entry {
                CacheEntry::Ready {
                    last_used, bytes, ..
                } if id != keep => Some((id, *last_used, *bytes)),
                _ => None,
            })
            .collect();
        ready.sort_by_key(|&(_, last_used, _)| last_used);
        let mut remaining = total;
        let mut dropped = Vec::new();
        for (id, _, bytes) in ready {
            if remaining <= MAX_CACHE_BYTES {
                break;
            }
            if let Some(CacheEntry::Ready { day, night, .. }) = self.entries.remove(&id) {
                remaining = remaining.saturating_sub(bytes);
                dropped.extend(day);
                dropped.extend(night);
            }
        }
        dropped
    }

    fn take_all_images(&mut self) -> Vec<Arc<RenderImage>> {
        let mut dropped = Vec::new();
        for (_, entry) in self.entries.drain() {
            if let CacheEntry::Ready { day, night, .. } = entry {
                dropped.extend(day);
                dropped.extend(night);
            }
        }
        dropped
    }
}

fn lookup_or_queue(original: &Arc<RenderImage>, cx: &mut App) -> Lookup {
    if !cx.has_global::<LampPictureCache>() {
        cx.set_global(LampPictureCache::default());
    }
    let id = original.id;
    let found = cx.update_global::<LampPictureCache, _>(|cache, _| {
        cache.clock += 1;
        let now = cache.clock;
        match cache.entries.get_mut(&id) {
            Some(CacheEntry::Ready {
                kind,
                day,
                night,
                last_used,
                ..
            }) => {
                *last_used = now;
                Some(Lookup::Ready {
                    kind: *kind,
                    day: day.clone(),
                    night: night.clone(),
                })
            }
            Some(CacheEntry::Pending { .. }) => Some(Lookup::Pending),
            None => None,
        }
    });
    if let Some(found) = found {
        return found;
    }

    let source = original.clone();
    let task = cx.spawn(async move |cx| {
        let mapped = cx
            .background_spawn(async move { map_for_lamp(&source) })
            .await;
        cx.update(|cx| {
            let evicted = cx.update_global::<LampPictureCache, _>(|cache, _| {
                cache.clock += 1;
                let now = cache.clock;
                let bytes = mapped.day.as_deref().map_or(0, image_bytes)
                    + mapped.night.as_deref().map_or(0, image_bytes);
                cache.entries.insert(
                    id,
                    CacheEntry::Ready {
                        kind: mapped.kind,
                        day: mapped.day,
                        night: mapped.night,
                        bytes,
                        last_used: now,
                    },
                );
                cache.evict_if_needed(id)
            });
            for image in evicted {
                cx.drop_image(image, None);
            }
            cx.refresh_windows();
        });
    });

    cx.update_global::<LampPictureCache, _>(|cache, _| {
        cache
            .entries
            .insert(id, CacheEntry::Pending { _task: task });
    });
    Lookup::Pending
}

fn map_for_lamp(picture: &RenderImage) -> MappedVersions {
    if is_on_paper(picture) {
        MappedVersions {
            kind: PictureKind::Drawing,
            day: without_paper(picture),
            night: at_night(picture),
        }
    } else {
        MappedVersions {
            kind: PictureKind::Photo,
            day: None,
            night: photo_at_night(picture),
        }
    }
}

fn image_bytes(image: &RenderImage) -> usize {
    image.as_bytes(0).map_or(0, <[u8]>::len)
}

fn blend_opaque(from: Hsla, to: Hsla, t: f32) -> Hsla {
    let a = Rgba::from(from);
    let b = Rgba::from(to);
    Rgba {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: 1.0,
    }
    .into()
}

/// Removes white paper from a drawing so it takes any light ground behind it.
/// Composited back over pure white, the result matches the original within 1/255.
pub fn without_paper(picture: &RenderImage) -> Option<Arc<RenderImage>> {
    map_pixels(picture, |color| {
        let paper = color.into_iter().min().unwrap_or(255);
        let alpha = 255 - paper;
        // Transparent pixels still contribute RGB where bilinear filtering samples neighbours.
        let [blue, green, red] = color.map(|channel| share(channel - paper, alpha, 0));
        [blue, green, red, alpha]
    })
}

/// Adapts a drawing on white paper for dark grounds: paper becomes transparent,
/// black ink becomes light, and hues stay recognisable with lifted pale fills.
pub fn at_night(picture: &RenderImage) -> Option<Arc<RenderImage>> {
    map_pixels(picture, |color| {
        let [b, g, r] = color.map(|channel| f32::from(channel) / 255.0);
        let oklch = hsla_to_oklch(Rgba { r, g, b, a: 1.0 }.into());
        let turned = Oklch {
            l: (1.0 - oklch.l).max(0.0).powf(LIFT),
            chroma: oklch.chroma.min(MOST_CHROMA),
            hue: oklch.hue,
        };
        let turned = Rgba::from(oklch_to_hsla(turned, 1.0));
        let turned = [turned.b, turned.g, turned.r].map(|channel| (channel * 255.0).round() as u8);
        let alpha = turned.into_iter().max().unwrap_or(0);
        let [blue, green, red] = turned.map(|channel| share(channel, alpha, 255));
        [blue, green, red, alpha]
    })
}

/// Dims a photo or scan for dark grounds while keeping its original colours.
pub fn photo_at_night(picture: &RenderImage) -> Option<Arc<RenderImage>> {
    let size = picture.size(0);
    let mut pixels = picture.as_bytes(0)?.to_vec();
    for pixel in pixels.chunks_exact_mut(4) {
        pixel[3] = (f32::from(pixel[3]) * PHOTO_AT_NIGHT).round() as u8;
    }
    let buffer = ImageBuffer::from_raw(size.width.into(), size.height.into(), pixels)?;
    Some(Arc::new(RenderImage::new(vec![Frame::new(buffer)])))
}

/// Whether most of a picture is flat light paper, as in a PDF sheet or drawing.
/// Photos and grainy/off-white scans return `false` so they are dimmed instead of inverted.
pub fn is_on_paper(picture: &RenderImage) -> bool {
    let Some(pixels) = picture.as_bytes(0) else {
        return false;
    };
    let (mut paper, mut all) = (0usize, 0usize);
    for pixel in pixels.chunks_exact(4).step_by(7) {
        paper += usize::from(on_white(pixel).iter().all(|channel| *channel >= 244));
        all += 1;
    }
    all > 0 && (paper as f32) > LEAST_PAPER_SHARE * (all as f32)
}

/// Unpremultiplies a channel for GPU blending.
fn share(channel: u8, alpha: u8, without_alpha: u8) -> u8 {
    if alpha == 0 {
        return without_alpha;
    }
    (f32::from(channel) / f32::from(alpha) * 255.0).round() as u8
}

/// Composites a BGRA pixel onto white paper.
fn on_white(pixel: &[u8]) -> [u8; 3] {
    let alpha = u32::from(pixel[3]);
    [0, 1, 2].map(|channel| ((u32::from(pixel[channel]) * alpha + 255 * (255 - alpha)) / 255) as u8)
}

fn map_pixels(picture: &RenderImage, map: impl Fn([u8; 3]) -> [u8; 4]) -> Option<Arc<RenderImage>> {
    let size = picture.size(0);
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
    let buffer = ImageBuffer::from_raw(size.width.into(), size.height.into(), pixels)?;
    Some(Arc::new(RenderImage::new(vec![Frame::new(buffer)])))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_page_image;
    use gpui::TestAppContext;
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
    fn test_lamp_sheet_goes_dark_and_keeps_hues() {
        let page = render_page_image(invented_sheet_pdf().as_bytes(), 0, 800)
            .expect("sheet renders")
            .image;
        assert!(is_on_paper(&page));

        let day = without_paper(&page).expect("day mapping");
        let night = at_night(&page).expect("night mapping");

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

    #[test]
    fn test_lamp_photo_and_scan_are_told_from_drawing() {
        let drawing = make_drawing();
        let light_photo = make_photo(250.0);
        let dark_photo = make_photo(120.0);
        let scan = make_grainy_scan();

        assert!(is_on_paper(&drawing));
        assert!(!is_on_paper(&light_photo));
        assert!(!is_on_paper(&dark_photo));
        assert!(!is_on_paper(&scan));

        let dimmed = photo_at_night(&light_photo).expect("dimmed photo");
        let orig = light_photo.as_bytes(0).expect("orig frame");
        let night = dimmed.as_bytes(0).expect("night frame");
        assert_eq!(orig[..3], night[..3]);
        assert!(night[3] < orig[3]);
    }

    #[gpui::test]
    async fn test_lamp_picture_cache_maps_off_thread_without_white_flash(cx: &mut TestAppContext) {
        let drawing = make_drawing();
        let photo = make_photo(220.0);

        // Lamp off: original returned immediately, paper is white.
        cx.update(|cx| {
            assert_eq!(sheet_paper(cx), white());
            let resolved = resolve(&drawing, cx);
            assert_eq!(resolved.image.as_ref().map(|i| i.id), Some(drawing.id));
            assert_eq!(resolved.opacity, 1.0);
        });

        // Lamp at night: first resolve returns None (no white flash) and dark paper.
        let dark_ground: Hsla = rgb(0x1c1d28).into();
        let dark_paper: Hsla = rgb(0x232431).into();
        cx.update(|cx| {
            set_state(
                Some(LampPictureState {
                    tone: PictureTone::Night {
                        sheet_paper: dark_paper,
                        sheet_rim: rgb(0x3a3b4e).into(),
                        opacity: 0.9,
                    },
                    as_printed: 0.0,
                    ground: dark_ground,
                }),
                cx,
            );
            assert_eq!(sheet_paper(cx), dark_paper);
            assert!(resolve(&drawing, cx).image.is_none());
            assert!(resolve(&photo, cx).image.is_none());
        });

        cx.run_until_parked();

        // After background mapping completes, both return adapted images.
        cx.update(|cx| {
            let resolved_drawing = resolve(&drawing, cx);
            let mapped_drawing = resolved_drawing.image.expect("mapped drawing ready");
            assert_ne!(mapped_drawing.id, drawing.id);
            assert_eq!(resolved_drawing.kind, Some(PictureKind::Drawing));
            assert_eq!(resolved_drawing.opacity, 0.9);
            assert_eq!(resolved_drawing.figure_card, None);

            let resolved_photo = resolve(&photo, cx);
            let mapped_photo = resolved_photo.image.expect("mapped photo ready");
            assert_ne!(mapped_photo.id, photo.id);
            assert_eq!(resolved_photo.kind, Some(PictureKind::Photo));
        });

        // Space held ("as printed"): original returned, white paper, card behind drawing, none behind photo.
        cx.update(|cx| {
            set_state(
                Some(LampPictureState {
                    tone: PictureTone::Night {
                        sheet_paper: dark_paper,
                        sheet_rim: rgb(0x3a3b4e).into(),
                        opacity: 0.9,
                    },
                    as_printed: 1.0,
                    ground: dark_ground,
                }),
                cx,
            );
            assert_eq!(sheet_paper(cx), white());
            let printed_drawing = resolve(&drawing, cx);
            assert_eq!(
                printed_drawing.image.as_ref().map(|i| i.id),
                Some(drawing.id)
            );
            assert!(printed_drawing.figure_card.is_some());

            let printed_photo = resolve(&photo, cx);
            assert_eq!(printed_photo.image.as_ref().map(|i| i.id), Some(photo.id));
            assert_eq!(printed_photo.figure_card, None);

            clear_cache(cx);
            set_state(None, cx);
        });
    }
}
