//! The height of the rows with formulas in them, which stays when the cursor goes into a formula
//! and its source shows.

use std::{collections::BTreeMap, ops::Range};

use multi_buffer::{Anchor, MultiBufferSnapshot, ToOffset as _};

use crate::{
    formulas::MathKey,
    markers::{InlineKind, InlineMarker},
};

/// A formula in a line of text.
#[derive(Clone)]
pub(crate) struct InlineMath {
    /// Where the row is that is as high as the formula.
    pub(crate) range: Range<Anchor>,
    pub(crate) key: MathKey,
    pub(crate) shows_source: bool,
}

impl InlineMath {
    /// `None` for all but formulas. The source can take several rows, and only the first of them
    /// is as high as the formula was.
    pub(crate) fn shown_as_source(marker: &InlineMarker) -> Option<Self> {
        let InlineKind::Math { source, style } = &marker.kind else {
            return None;
        };
        Some(Self {
            range: marker.range.start..marker.range.start,
            key: MathKey {
                source: source.clone(),
                style: *style,
            },
            shows_source: true,
        })
    }

    /// The key of the line style this formula had in `styles`, for as long as what is typed into
    /// it is not a formula or not drawn yet. The row would jump with every letter otherwise.
    pub(crate) fn style_while_typed(
        &self,
        styles: &BTreeMap<usize, Vec<Range<Anchor>>>,
        snapshot: &MultiBufferSnapshot,
    ) -> Option<usize> {
        if !self.shows_source {
            return None;
        }
        let start = self.range.start.to_offset(snapshot);
        styles
            .iter()
            .find(|(_, ranges)| {
                ranges
                    .iter()
                    .any(|range| range.start.to_offset(snapshot) == start)
            })
            .map(|(key, _)| *key)
    }
}
