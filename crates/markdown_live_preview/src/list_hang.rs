//! Lists while writing: the rows an item is wrapped to go on under its words, not under its mark.
//!
//! The mark stays as it is written, or as it is drawn in its place. Only the space after it is
//! made a placeholder, which is as wide as it takes for the words to begin at a whole number of
//! spaces, because wrapped rows can stand in by whole spaces only. On a page being read the marks
//! are drawn by [`Plan::conceal`](crate::reading::page::Plan::conceal) instead.

use std::any::TypeId;

use editor::{FoldPlaceholder, display_map::Concealment};
use gpui::SharedString;
use multi_buffer::{MultiBufferOffset, MultiBufferSnapshot, ToOffset as _};

use crate::{LivePreviewFoldTag, MarkerSet};

/// Distinct from what [`marker_content_key`](crate::marker_content_key) gives.
const CONTENT_KEY: u64 = u64::MAX - 1;

pub(crate) fn conceal(
    markers: &MarkerSet,
    snapshot: &MultiBufferSnapshot,
    concealments: &mut Vec<Concealment>,
) {
    let placeholder = FoldPlaceholder {
        constrain_width: false,
        merge_adjacent: false,
        type_tag: Some(TypeId::of::<LivePreviewFoldTag>()),
        collapsed_text: Some(SharedString::new_static(" ")),
        hangs_line: true,
        ..FoldPlaceholder::default()
    };
    concealments.extend(markers.list_items.iter().filter_map(|item| {
        let words = item.words_start().to_offset(snapshot);
        let space = MultiBufferOffset(words.0.checked_sub(1)?);
        // Without a space the item is still being written.
        if !matches!(snapshot.chars_at(space).next(), Some(' ' | '\t')) {
            return None;
        }
        Some(Concealment {
            // What is typed on either side stays outside.
            range: snapshot.anchor_after(space)..snapshot.anchor_before(words),
            placeholder: placeholder.clone(),
            content_key: CONTENT_KEY,
        })
    }));
}
