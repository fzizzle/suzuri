//! The heading the page has come to is lit for a moment, and then it is a heading again.

use std::{
    ops::Range,
    time::{Duration, Instant},
};

use editor::{Editor, HighlightKey};
use gpui::{Context, HighlightStyle, Hsla, Rgba, Task, Window};
use multi_buffer::{Anchor, ToPoint as _};
use text::Point;
use theme::ActiveTheme as _;

use super::{edge, page::Look, screens::chapter_level};
use crate::LivePreviewAddon;

/// After the headings' own keys and those of lines with formulas.
const LIGHT: HighlightKey = HighlightKey::MarkdownLivePreview(1001);
const RISES: Duration = Duration::from_millis(200);
const STAYS: Duration = Duration::from_millis(1350);
const FADES: Duration = Duration::from_millis(800);

pub(super) struct Light {
    heading: Range<Anchor>,
    from: Instant,
    /// How much of it was seen in the frame before.
    share: f32,
    _fades: Task<()>,
}

/// Lights the line at `heading` once the page is nearly there.
pub(super) fn turn_on(
    editor: &mut Editor,
    heading: Anchor,
    arrives: Duration,
    window: &Window,
    cx: &mut Context<Editor>,
) {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let start = heading.to_point(&snapshot);
    let row = multi_buffer::MultiBufferRow(start.row);
    let end = snapshot.anchor_after(Point::new(start.row, snapshot.line_len(row)));
    let delay = arrives.saturating_sub(RISES);
    let fades = cx.spawn_in(window, async move |editor, cx| {
        for wait in [delay, RISES + STAYS] {
            cx.background_executor().timer(wait).await;
            editor
                .update_in(cx, |editor, window, cx| {
                    edge::ask_for_frame(editor, window, cx)
                })
                .ok();
        }
    });
    let from = cx.background_executor().now() + delay;
    editor.clear_highlights(LIGHT, cx);
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.reading.edge.light = Some(Light {
            heading: heading..end,
            from,
            share: 0.,
            _fades: fades,
        });
    }
}

pub(super) fn turn_off(editor: &mut Editor, cx: &mut Context<Editor>) {
    let light = editor
        .addon_mut::<LivePreviewAddon>()
        .and_then(|addon| addon.reading.edge.light.take());
    if light.is_some() {
        editor.clear_highlights(LIGHT, cx);
    }
}

/// Moves it on by a frame. Returns whether it goes on changing by itself.
pub(super) fn shine(editor: &mut Editor, cx: &mut Context<Editor>) -> bool {
    let now = cx.background_executor().now();
    let accent = cx.theme().colors().text_accent;
    let is_at_once = cx.reduce_motion();
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return false;
    };
    let level = addon.markers.as_deref().and_then(chapter_level);
    let Some(light) = &mut addon.reading.edge.light else {
        return false;
    };
    let Some(time) = now.checked_duration_since(light.from) else {
        return false;
    };
    if time >= RISES + STAYS + FADES {
        turn_off(editor, cx);
        return false;
    }
    let part = |time: Duration, of: Duration| (time.as_secs_f32() / of.as_secs_f32()).min(1.);
    let share = match time.checked_sub(RISES + STAYS) {
        _ if is_at_once => 1.,
        Some(time) => 1. - part(time, FADES),
        None => part(time, RISES),
    };
    if std::mem::replace(&mut light.share, share) != share {
        let heading = light.heading.clone();
        let own = Look::Reading.heading_color(level.unwrap_or(1), cx);
        let style = HighlightStyle {
            color: Some(between(own, accent, share)),
            ..Default::default()
        };
        editor.highlight_text(LIGHT, vec![heading], style, cx);
    }
    time < RISES || time >= RISES + STAYS
}

fn between(from: Hsla, to: Hsla, share: f32) -> Hsla {
    let (from, to) = (Rgba::from(from), Rgba::from(to));
    let mix = |from: f32, to: f32| from + (to - from) * share;
    Rgba {
        r: mix(from.r, to.r),
        g: mix(from.g, to.g),
        b: mix(from.b, to.b),
        a: mix(from.a, to.a),
    }
    .into()
}
