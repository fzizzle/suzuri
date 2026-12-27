//! Pictures in a line of text. A line has no room for one, so it is drawn under the line, or under
//! the paragraph where the lines of one are drawn as one, and its Markdown is not shown.

use std::{ops::Range, path::Path};

use collections::HashMap;
use editor::display_map::BlockPlacement;
use multi_buffer::{Anchor, MultiBufferOffset, MultiBufferRow, MultiBufferSnapshot, ToPoint as _};
use text::Point;

use crate::{
    blocks::AppliedBlock,
    extraction::Extraction,
    frames_page,
    markers::{BlockMarker, BlockRenderKind},
    note_files, pdf_page,
    pictures::is_image_extension,
    still_page::LastDrawing,
};

/// Where a picture is drawn: under the line of `under`, as the `order`th of those there.
pub(crate) struct Place {
    pub(crate) under: Anchor,
    pub(crate) order: usize,
}

impl Place {
    pub(crate) fn is_of(&self, applied: &AppliedBlock, snapshot: &MultiBufferSnapshot) -> bool {
        let BlockPlacement::Below(under) = &applied.properties.placement else {
            return false;
        };
        applied.properties.priority == self.order
            && under.to_point(snapshot).row == self.under.to_point(snapshot).row
    }
}

/// The places of `pictures`, which are in the order of the note. `joined` has the lines that are
/// drawn as one with the line after them, each with that line.
pub(crate) fn places(
    pictures: &[BlockMarker],
    joined: &HashMap<u32, u32>,
    snapshot: &MultiBufferSnapshot,
) -> Vec<Place> {
    let mut last = None;
    pictures
        .iter()
        .map(|picture| {
            let mut row = picture.range.end.to_point(snapshot).row;
            while let Some(next) = joined.get(&row).filter(|next| **next > row) {
                row = *next;
            }
            let order = match last {
                Some((last_row, order)) if last_row == row => order + 1,
                _ => 0,
            };
            last = Some((row, order));
            let end = Point::new(row, snapshot.line_len(MultiBufferRow(row)));
            Place {
                under: snapshot.anchor_after(end),
                order,
            }
        })
        .collect()
}

/// What draws the picture that `![[target|words]]` names, and its first height in rows. `None` for
/// a note.
pub(crate) fn embedded_picture(target: &str, words: &str) -> Option<(BlockRenderKind, u32)> {
    let wish = frames_page::PageWish::of_embed(words);
    if let Some((file, page_index, whole_file)) = pdf_page::pdf_embed_target(target) {
        let page = BlockRenderKind::PdfPage {
            target: file.to_string(),
            page_index,
            whole_file,
            display_width: wish.width,
        };
        return Some((page, 1));
    }
    if let Some(line) = frames_page::PageLine::embed(target, wish) {
        return Some((BlockRenderKind::SliderPage(line), 1));
    }
    let is_image = Path::new(target)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(is_image_extension);
    is_image.then(|| {
        let image = BlockRenderKind::Image {
            wish,
            destination: Some(target.to_string()),
            alt: String::new(),
        };
        (image, 8)
    })
}

impl Extraction<'_> {
    /// Whether an image without an address of its own has a label the note gives one for.
    pub(crate) fn has_address(&self, image: Range<usize>) -> bool {
        self.text.get(image).is_some_and(|text| {
            let source = format!("{text}\n\n{}", self.definitions.join("\n"));
            note_files::reference_image_destination(&source).is_some()
        })
    }

    /// Hides the Markdown of a picture that has text beside it, and has the picture drawn under
    /// that text.
    pub(crate) fn picture_in_line(
        &mut self,
        range: Range<usize>,
        kind: BlockRenderKind,
        height_estimate: u32,
    ) {
        let line_start = self.text[..range.start]
            .rfind('\n')
            .map_or(0, |newline| newline + 1);
        let indent_columns = self.text[line_start..range.start]
            .chars()
            .take_while(|character| character.is_whitespace())
            .map(|character| if character == '\t' { 4 } else { 1 })
            .sum();
        self.hide(self.with_space_beside(range.clone()), range.clone());
        self.pictures.push(BlockMarker {
            range: self.snapshot.anchor_before(MultiBufferOffset(range.start))
                ..self.snapshot.anchor_after(MultiBufferOffset(range.end)),
            height_estimate,
            kind,
            indent_columns,
            last_drawing: LastDrawing::default(),
            held: false,
        });
    }

    /// `range` with one of the spaces around it, where the text would keep one too many.
    fn with_space_beside(&self, range: Range<usize>) -> Range<usize> {
        let before = &self.text[..range.start];
        let after = &self.text[range.end..];
        let follows_space = before.is_empty() || before.ends_with([' ', '\t', '\n']);
        if follows_space && after.starts_with(' ') {
            return range.start..range.end + 1;
        }
        // The space after the mark of a list is a part of the mark.
        let follows_word = before
            .strip_suffix(' ')
            .is_some_and(|before| before.ends_with(char::is_alphabetic));
        if follows_word && after.starts_with(['.', ',', ';', ':', '!', '?', ')']) {
            return range.start - 1..range.end;
        }
        range
    }

    /// Leaves out the pictures that a table, a callout or another block draws by itself.
    pub(crate) fn drop_pictures_in_blocks(&mut self) {
        if self.pictures.is_empty() {
            return;
        }
        let blocks = self
            .blocks
            .iter()
            .filter(|block| !matches!(block.kind, BlockRenderKind::Heading { .. }))
            .map(|block| self.offsets(&block.range))
            .collect::<Vec<_>>();
        let mut pictures = std::mem::take(&mut self.pictures)
            .into_iter()
            .map(|picture| (self.offsets(&picture.range), picture))
            .filter(|(range, _)| {
                !blocks
                    .iter()
                    .any(|block| block.start < range.end && range.start < block.end)
            })
            .collect::<Vec<_>>();
        pictures.sort_by_key(|(range, _)| range.start);
        self.pictures = pictures.into_iter().map(|(_, picture)| picture).collect();
    }
}
