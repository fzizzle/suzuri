//! The signs that have no picture of their own. An editor marks each with a grey box, since one of
//! them in a program can be a trap. In a note they are wanted: a space that breaks no line stands
//! between a number and its unit. So a wide space is a space here, on the line that is being edited
//! too, and what has no width is seen only there. The source view marks both.

use std::ops::Range;

use multi_buffer::ToOffset as _;

use crate::extraction::Extraction;

pub(crate) fn has_no_width(sign: char) -> bool {
    matches!(
        sign,
        '\u{ad}'
            | '\u{61c}'
            | '\u{200b}'
            | '\u{200c}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206f}'
            | '\u{feff}'
    )
}

impl Extraction<'_> {
    /// Hides the signs without a width off the line that is being edited. Those in code stay.
    pub(crate) fn hide_signs_without_width(&mut self) {
        if self.text.is_ascii() || !self.text.contains(has_no_width) {
            return;
        }
        // What is drawn in another's place has them within itself.
        let mut taken: Vec<Range<usize>> = self
            .inline
            .iter()
            .map(|marker| {
                marker.range.start.to_offset(self.snapshot).0
                    ..marker.range.end.to_offset(self.snapshot).0
            })
            .chain(self.code_spans.iter().cloned())
            .collect();
        taken.sort_by_key(|range| (range.start, range.end));

        let regions = self
            .prose_regions
            .iter()
            .chain(&self.heading_regions)
            .cloned()
            .collect::<Vec<_>>();
        for region in regions {
            let Some(text) = self.text.get(region.clone()) else {
                continue;
            };
            for (offset, sign) in text.match_indices(has_no_width) {
                let start = region.start + offset;
                let range = start..start + sign.len();
                let before = taken.partition_point(|other| other.start < range.end);
                if taken[..before].iter().any(|other| other.end > range.start) {
                    continue;
                }
                let line_start = self.text[..start].rfind('\n').map_or(0, |at| at + 1);
                let line_end = self.text[start..]
                    .find('\n')
                    .map_or(self.text.len(), |at| start + at);
                self.hide(range, line_start..line_end);
            }
        }
    }
}
