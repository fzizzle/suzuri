//! SUZURI: Bold and italic text wraps at the width it is painted with. In most fonts bold is wider,
//! and a row of it would go on past the end of the text.
//!
//! A note sets several such highlights after every edit. They are taken over together, and only the
//! rows where they changed are wrapped again.

use std::{cmp::Ordering, ops::Range};

use gpui::{Context, HighlightStyle};
use multi_buffer::{
    Anchor, AnchorRangeExt as _, MultiBufferOffset, MultiBufferSnapshot, ToPoint as _,
};
use text::Bias;

use super::{DisplayMap, HighlightKey};

type Highlight = (HighlightStyle, Vec<Range<Anchor>>);

impl DisplayMap {
    /// Call after the highlights under `keys` were set or cleared. Those that name a font family
    /// are taken over by themselves, see `refresh_wrap_font_highlight`.
    pub fn refresh_wrap_faces(&mut self, keys: &[HighlightKey], cx: &mut Context<Self>) {
        let buffer = self.buffer.read(cx).snapshot(cx);
        let mut highlights = self.wrap_map.read(cx).font_highlights().as_ref().clone();
        let mut changed = Vec::new();
        for key in keys {
            let highlight = self.text_highlights.get(key).filter(|highlight| {
                highlight.0.font_weight.is_some() || highlight.0.font_style.is_some()
            });
            let known = highlights.get(key);
            let changes = changes(
                known.map(AsRef::as_ref),
                highlight.map(AsRef::as_ref),
                &buffer,
            );
            if changes.is_empty() {
                continue;
            }
            changed.extend(changes);
            match highlight {
                Some(highlight) => highlights.insert(*key, highlight.clone()),
                None => highlights.remove(key),
            };
        }
        if changed.is_empty() {
            return;
        }
        self.sync_wrap_and_defer_edits(cx);
        let tab_snapshot = self.wrap_map.read(cx).tab_snapshot().clone();
        let mut rows = changed
            .into_iter()
            .map(|range| {
                let row = |offset: MultiBufferOffset, bias| {
                    tab_snapshot
                        .point_to_tab_point(offset.to_point(&buffer), bias)
                        .row()
                };
                row(range.start, Bias::Left)..row(range.end, Bias::Right) + 1
            })
            .collect::<Vec<_>>();
        rows.sort_by_key(|rows| rows.start);
        rows.dedup_by(|next, rows| {
            let is_joined = next.start <= rows.end;
            if is_joined {
                rows.end = rows.end.max(next.end);
            }
            is_joined
        });
        self.wrap_map.update(cx, |map, cx| {
            map.set_font_highlights_in_rows(highlights.into(), &rows, cx)
        });
    }
}

/// Where text has got another face, or lost one.
fn changes(
    known: Option<&Highlight>,
    highlight: Option<&Highlight>,
    buffer: &MultiBufferSnapshot,
) -> Vec<Range<MultiBufferOffset>> {
    let offsets = |highlight: Option<&Highlight>| {
        highlight
            .map(|(_, ranges)| ranges.iter().map(|range| range.to_offset(buffer)))
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
    };
    let face = |highlight: Option<&Highlight>| {
        highlight.map(|(style, _)| (style.font_family, style.font_weight, style.font_style))
    };
    let mut old = offsets(known);
    let mut new = offsets(highlight);
    if face(known) != face(highlight) {
        old.append(&mut new);
        return old;
    }
    let mut old = old.into_iter().peekable();
    let mut new = new.into_iter().peekable();
    let mut changes = Vec::new();
    while let (Some(left), Some(right)) = (old.peek(), new.peek()) {
        let order = (left.start, left.end).cmp(&(right.start, right.end));
        let changed = match order {
            Ordering::Less => old.next(),
            Ordering::Greater => new.next(),
            Ordering::Equal => {
                old.next();
                new.next();
                None
            }
        };
        changes.extend(changed);
    }
    changes.extend(old);
    changes.extend(new);
    changes
}
