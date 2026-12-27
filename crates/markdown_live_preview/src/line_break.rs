//! `<br>`, `<br/>` and `<br />` in a note begin a new line where they stand, also in a list or a
//! box. While the page is read, or written elsewhere, nothing of the mark is seen. On the line that
//! is being edited it shows, and its last sign ends the row, so that nothing below moves.

use std::{any::TypeId, borrow::Cow, ops::Range, sync::Arc};

use editor::display_map::{Concealment, FoldPlaceholder};
use gpui::{App, SharedString};
use multi_buffer::{MultiBufferOffset, ToOffset as _};
use theme::ActiveTheme as _;
use ui::prelude::*;

use crate::{
    LivePreviewFoldTag, comments,
    extraction::Extraction,
    formulas::at_editor_font_size,
    markers::{InlineKind, InlineMarker},
    reading::page::Look,
    sections,
};

/// Apart from every other key of a concealment, which are small numbers or hashes.
pub(crate) const BREAKS_CONTENT_KEY: u64 = u64::MAX - 1;
pub(crate) const HIDDEN_CONTENT_KEY: u64 = u64::MAX - 2;
const SHOWN_CONTENT_KEY: u64 = u64::MAX - 3;

/// Whether `tag` is `<br>`, in any case, with or without a slash, spaces and attributes. As the
/// `markdown` crate reads it in a table.
pub(crate) fn is_line_break(tag: &str) -> bool {
    let Some(inner) = tag
        .trim()
        .strip_prefix('<')
        .and_then(|rest| rest.strip_suffix('>'))
    else {
        return false;
    };
    inner
        .strip_suffix('/')
        .unwrap_or(inner)
        .split_ascii_whitespace()
        .next()
        .is_some_and(|name| name.eq_ignore_ascii_case("br"))
}

/// What of the end of a line is on the page: without comments of both kinds, the id of a block
/// and the space around them.
fn on_the_page(text: &str) -> Cow<'_, str> {
    let mut text = comments::without_comments(text);
    while let Some(start) = text.find("<!--") {
        let Some(end) = text.get(start..).and_then(|rest| rest.find("-->")) else {
            break;
        };
        text.to_mut().replace_range(start..start + end + 3, "");
    }
    let end = sections::trailing_block_id(&text).map_or(text.len(), |id| id.start);
    let length = text.get(..end).map_or(0, |shown| shown.trim_end().len());
    match text {
        Cow::Borrowed(text) => Cow::Borrowed(&text[..length]),
        Cow::Owned(mut text) => {
            text.truncate(length);
            Cow::Owned(text)
        }
    }
}

/// Whether the last thing a line shows is the mark.
pub(crate) fn ends_with_line_break(line: &str) -> bool {
    if !line.contains('<') {
        return false;
    }
    let line = on_the_page(line);
    line.ends_with('>')
        && line
            .rfind('<')
            .and_then(|start| line.get(start..))
            .is_some_and(is_line_break)
}

/// Where the marks are in a line of Markdown, leaving out those in code.
pub(crate) fn marks_in(text: &str) -> Vec<Range<usize>> {
    if !text.contains('<') {
        return Vec::new();
    }
    let code = pulldown_cmark::Parser::new(text)
        .into_offset_iter()
        .filter(|(event, _)| matches!(event, pulldown_cmark::Event::Code(_)))
        .map(|(_, range)| range)
        .collect::<Vec<_>>();
    let mut marks: Vec<Range<usize>> = Vec::new();
    for (start, _) in text.match_indices('<') {
        let is_escaped = text.get(..start).is_some_and(|before| {
            before
                .bytes()
                .rev()
                .take_while(|byte| *byte == b'\\')
                .count()
                % 2
                == 1
        });
        if is_escaped || code.iter().any(|code| code.contains(&start)) {
            continue;
        }
        let Some(end) = text
            .get(start..)
            .and_then(|rest| rest.find('>'))
            .map(|end| start + end + 1)
        else {
            break;
        };
        if text.get(start..end).is_some_and(is_line_break) {
            marks.push(start..end);
        }
    }
    marks
}

impl Extraction<'_> {
    /// Claims an `html_tag` that is a break. Code, formulas and comments never get here, because
    /// they are other nodes, and a row of a table stays one row where its source shows.
    pub(crate) fn line_break(&mut self, node: tree_sitter::Node) {
        let tag = node.byte_range();
        if !self.text.get(tag.clone()).is_some_and(is_line_break) || self.is_in_table(tag.start) {
            return;
        }
        let line_start = self.text[..tag.start].rfind('\n').map_or(0, |end| end + 1);
        let line_end = self.text[tag.end..]
            .find('\n')
            .map_or(self.text.len(), |end| tag.end + end);
        let after = &self.text[tag.end..line_end];
        let rest = after.trim_start_matches([' ', '\t']);
        let end = tag.end + after.len() - rest.len();
        self.inline.push(InlineMarker {
            range: self.anchor_range(tag.start..end),
            kind: InlineKind::LineBreak {
                reveal_span: self.anchor_range(line_start..line_end),
                // The `>`.
                close: self.anchor_range(tag.end - 1..tag.end),
                // The end of the line of the file does it where nothing else is seen to follow.
                breaks: !on_the_page(rest).is_empty(),
            },
        });
    }

    fn is_in_table(&self, offset: usize) -> bool {
        let offset = MultiBufferOffset(offset);
        self.blocks.iter().any(|block| {
            matches!(block.kind, crate::markers::BlockRenderKind::Table(_))
                && block.range.start.to_offset(self.snapshot) <= offset
                && offset < block.range.end.to_offset(self.snapshot)
        })
    }
}

/// What stands in for the whole mark where it does not show: nothing that is seen.
pub(crate) fn hidden_placeholder(breaks: bool) -> FoldPlaceholder {
    FoldPlaceholder {
        render: Arc::new(|_, _, _| gpui::Empty.into_any_element()),
        constrain_width: false,
        merge_adjacent: false,
        type_tag: Some(TypeId::of::<LivePreviewFoldTag>()),
        collapsed_text: Some(SharedString::new_static("")),
        breaks_line: breaks,
        ..FoldPlaceholder::default()
    }
}

/// On the line that is edited the mark shows as it is written. Its `>` is drawn here, to end the
/// row, so that all below stays where it was.
pub(crate) fn shown(marker: &InlineMarker, look: Look) -> Option<Concealment> {
    let InlineKind::LineBreak {
        close,
        breaks: true,
        ..
    } = &marker.kind
    else {
        return None;
    };
    Some(Concealment {
        range: close.clone(),
        placeholder: FoldPlaceholder {
            render: Arc::new(move |_, _, _| {
                at_editor_font_size(move |font_size, cx| {
                    div()
                        .font(look.font(cx))
                        .text_size(font_size)
                        .text_color(mark_color(cx))
                        .child(">")
                        .into_any_element()
                })
                .into_any_element()
            }),
            constrain_width: false,
            merge_adjacent: false,
            type_tag: Some(TypeId::of::<LivePreviewFoldTag>()),
            collapsed_text: Some(SharedString::new_static(">")),
            breaks_line: true,
            ..FoldPlaceholder::default()
        },
        content_key: look.content_key(SHOWN_CONTENT_KEY),
    })
}

/// The colour that the highlighting gives the `<` of a tag.
fn mark_color(cx: &App) -> gpui::Hsla {
    cx.theme()
        .syntax()
        .style_for_name("punctuation.bracket.html")
        .or_else(|| cx.theme().syntax().style_for_name("punctuation.bracket"))
        .and_then(|style| style.color)
        .unwrap_or(cx.theme().colors().text_muted)
}
