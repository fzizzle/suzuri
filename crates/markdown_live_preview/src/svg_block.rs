//! A drawing that is written in the note itself, `<svg>…</svg>`. It is drawn as a picture file is,
//! by the same renderer: no script runs, and nothing is fetched.

use std::{borrow::Cow, ops::Range};

use gpui::{App, Entity, ImageSource, Window};
use multi_buffer::{MultiBufferOffset, ToOffset as _, ToPoint as _};
use pdf_viewer::lamp_pictures;
use suzuri_ink::{DrawingCache, WrittenDrawing};

use crate::{extraction::Extraction, markers::BlockRenderKind};

const OPENS: &str = "<svg";
const CLOSES: &str = "</svg>";
/// The first height, in rows.
const LIKELY_HEIGHT: u32 = 8;

/// The drawing that `source` is, as a file would have it. A page of HTML needs no names for what
/// its tags are, but a file does.
pub(crate) fn written_drawing(source: &str) -> WrittenDrawing {
    let source = source.trim();
    let tag = opening_tag(source).map_or("", |length| &source[..length]);
    let mut names = String::new();
    if !tag.contains("xmlns=") {
        names.push_str(r#" xmlns="http://www.w3.org/2000/svg""#);
    }
    if source.contains("xlink:") && !source.contains("xmlns:xlink=") {
        names.push_str(r#" xmlns:xlink="http://www.w3.org/1999/xlink""#);
    }
    let source = match source.strip_prefix(OPENS) {
        Some(rest) if !names.is_empty() => Cow::Owned(format!("{OPENS}{names}{rest}")),
        _ => Cow::Borrowed(source),
    };
    WrittenDrawing::new(source.as_bytes())
}

pub(crate) fn drawing_source(
    drawing: &WrittenDrawing,
    drawing_cache: &Entity<DrawingCache>,
) -> ImageSource {
    let drawing = drawing.clone();
    let drawing_cache = drawing_cache.clone();
    ImageSource::from(move |window: &mut Window, cx: &mut App| {
        let page = lamp_pictures::page_colors(cx);
        drawing_cache.update(cx, |drawing_cache, cx| {
            drawing_cache.load_written(&drawing, page, window, cx)
        })
    })
}

/// How long the drawing at the start of `text` is, with the drawings in it.
fn drawing_length(text: &str) -> Option<usize> {
    let mut depth = 0_usize;
    let mut at = 0;
    loop {
        let rest = text.get(at..)?;
        let next = [rest.find(OPENS), rest.find(CLOSES)];
        at += next.into_iter().flatten().min()?;
        let rest = text.get(at..)?;
        if rest.starts_with(CLOSES) {
            at += CLOSES.len();
            depth = depth.checked_sub(1)?;
            if depth == 0 {
                return Some(at);
            }
            continue;
        }
        let tag = opening_tag(rest)?;
        depth += usize::from(!rest[..tag].ends_with("/>"));
        if depth == 0 {
            return None;
        }
        at += tag;
    }
}

/// Only the outer tag is needed to size a drawing with its own dimensions or view box.
pub(super) fn header_size(
    bytes: &[u8],
    renderer: &gpui::SvgRenderer,
) -> Option<gpui::Size<gpui::Pixels>> {
    let text = String::from_utf8_lossy(bytes);
    let tag = &text[text.find(OPENS)?..];
    let tag = &tag[..opening_tag(tag)?];
    let root = format!("{}/>", tag.strip_suffix('>')?.trim_end_matches('/'));
    Some(renderer.parse_svg(root.as_bytes()).ok()?.natural_size())
}

/// The length of the tag that `text` begins with, where that is one of a drawing.
fn opening_tag(text: &str) -> Option<usize> {
    let attributes = text.strip_prefix(OPENS)?;
    if !attributes.starts_with(|next: char| next.is_whitespace() || "/>".contains(next)) {
        return None;
    }
    let mut quote = None;
    for (at, character) in attributes.char_indices() {
        match (quote, character) {
            (None, '>') => return Some(OPENS.len() + at + 1),
            (None, '"' | '\'') => quote = Some(character),
            (Some(open), _) if open == character => quote = None,
            _ => {}
        }
    }
    None
}

impl Extraction<'_> {
    /// Finds the drawings that are written in the note. One that has its lines to itself is a
    /// block, and one in a line of text is drawn under it, as a picture there is.
    pub(crate) fn scan_drawings(&mut self) {
        let text = self.text;
        let mut from = 0;
        while let Some(found) = text.get(from..).and_then(|rest| rest.find(OPENS)) {
            let start = from + found;
            from = start + OPENS.len();
            let is_text = [&self.literal_regions, &self.code_spans, &self.comments]
                .into_iter()
                .flatten()
                .any(|region| region.contains(&start));
            if is_text {
                continue;
            }
            if let Some(length) = text.get(start..).and_then(drawing_length) {
                from = start + length;
                self.claim_drawing(start..from);
            }
        }
    }

    fn claim_drawing(&mut self, drawing: Range<usize>) {
        let (before, after) = (&self.text[..drawing.start], &self.text[drawing.end..]);
        let line_start = before.rfind('\n').map_or(0, |newline| newline + 1);
        let line_end = drawing.end + after.find('\n').unwrap_or(after.len());
        let is_alone = before[line_start..].trim().is_empty()
            && self.text[drawing.end..line_end].trim().is_empty();
        let row = |offset| MultiBufferOffset(offset).to_point(self.snapshot).row;
        let (first_row, last_row) = (row(drawing.start), row(drawing.end));
        if !is_alone && first_row != last_row {
            return;
        }

        if is_alone {
            // What the Markdown made of it, such as a block of HTML up to the next blank line.
            let mut end_of_html = None;
            let mut inner = Vec::new();
            for (index, block) in self.blocks.iter().enumerate() {
                let range = self.offsets(&block.range);
                if range.end <= line_start || line_end <= range.start {
                    continue;
                }
                let is_html = matches!(block.kind, BlockRenderKind::Markdown);
                let goes_on = line_end < range.end;
                // Another block has the drawing in it, or they are not one in the other.
                if range.start < line_start || goes_on && !is_html {
                    return;
                }
                if goes_on {
                    end_of_html = Some(row(range.end));
                }
                inner.push(index);
            }
            for index in inner.into_iter().rev() {
                self.blocks.remove(index);
            }
            self.push_block_rows(first_row, last_row, LIKELY_HEIGHT, BlockRenderKind::Svg);
            // The node of the parser has the blank line at its end too.
            let is_blank = |row: &u32| self.are_rows_blank(*row..*row + 1);
            let html = end_of_html.map(|end| last_row + 1..end + 1);
            let start = html
                .clone()
                .and_then(|mut rows| rows.find(|row| !is_blank(row)));
            let end = html.and_then(|rows| rows.rev().find(|row| !is_blank(row)));
            if let (Some(start), Some(end)) = (start, end) {
                self.push_block_rows(start, end, end - start + 1, BlockRenderKind::Markdown);
            }
        }
        // Nothing in it is a link or a tag of the note.
        let snapshot = self.snapshot;
        self.inline.retain(|marker| {
            let start = marker.range.start.to_offset(snapshot).0;
            !drawing.contains(&start)
        });
        self.code_spans.push(drawing.clone());
        self.literal_regions.push(drawing.clone());
        if !is_alone {
            self.picture_in_line(drawing, BlockRenderKind::Svg, LIKELY_HEIGHT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_a_drawing_ends() {
        let whole = |text: &str| drawing_length(text).map(|length| text[..length].to_string());
        for drawing in [
            "<svg><g/></svg>",
            "<svg a=\"x > y\"><svg x='1'/><svg><g/></svg></svg>",
            "<svg\n width=\"3\">\n\n<g/>\n</svg>",
        ] {
            let text = format!("{drawing} and <svg></svg>");
            assert_eq!(whole(&text).as_deref(), Some(drawing));
        }
        for text in [
            "<svg>",
            "<svgs></svg>",
            "<svg/>",
            "<svg <g/></svg",
            "<svg a=\"></svg>",
        ] {
            assert_eq!(whole(text), None, "{text}");
        }
    }
}
