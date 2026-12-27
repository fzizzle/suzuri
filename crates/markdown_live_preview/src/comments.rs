use std::{borrow::Cow, ops::Range};

use crate::{
    callout_text::{CalloutSyntax, parse_callout_header, quarto_heading_title},
    extraction::Extraction,
    markdown_block::code_span_ranges,
    markers::{BlockRenderKind, MarkerSet},
    sections,
    tables::cell_math_ranges,
};
use collections::HashMap;
use multi_buffer::{Anchor, MultiBufferOffset, MultiBufferSnapshot, ToOffset as _, ToPoint as _};

const COMMENT_MARK: &str = "%%";

/// What [`blank_ranges`] writes for hidden text. A vertical tab is as long as
/// a space and as blank, but nobody types one, so it can be taken out again.
pub(super) const BLANKED: char = '\u{b}';

/// Where each `%%` of `text` starts, leaving out the ones in `literal` ranges.
fn comment_marks(text: &str, literal: &[Range<usize>]) -> Vec<usize> {
    text.match_indices(COMMENT_MARK)
        .map(|(mark, _)| mark)
        .filter(|mark| {
            !literal
                .iter()
                .any(|range| range.start < mark + COMMENT_MARK.len() && *mark < range.end)
        })
        .collect()
}

/// Where each `%%` of a single line starts, leaving out code and formulas.
pub(super) fn comment_marks_in_line(line: &str) -> Vec<usize> {
    if !line.contains(COMMENT_MARK) {
        return Vec::new();
    }
    let mut literal = code_span_ranges(line);
    literal.extend(cell_math_ranges(line).into_iter().map(|(math, _)| math));
    comment_marks(line, &literal)
}

/// Whether `lines` leave a comment open, which then goes on in the text below
/// them if that has a mark to end it.
pub(super) fn leave_comment_open<'a>(lines: impl IntoIterator<Item = &'a str>) -> bool {
    let marks: usize = lines
        .into_iter()
        .map(|line| comment_marks_in_line(line).len())
        .sum();
    marks % 2 == 1
}

/// The comments between `marks`, sorted and disjoint. Each mark comes with the
/// table or quote it is in, and pairs only with a mark in the same one: two
/// values like `50%%` can stand in a table and in the text around it, and
/// pairing those would hide everything in between.
pub(super) fn pair_comment_marks(
    marks: impl IntoIterator<Item = (usize, Option<usize>)>,
) -> Vec<Range<usize>> {
    let mut open_marks: HashMap<Option<usize>, usize> = HashMap::default();
    let mut comments = Vec::new();
    for (mark, container) in marks {
        match open_marks.remove(&container) {
            Some(start) => comments.push(start..mark + COMMENT_MARK.len()),
            None => {
                open_marks.insert(container, mark);
            }
        }
    }
    comments.sort_by_key(|comment: &Range<usize>| comment.start);
    let mut last_end = 0;
    comments.retain(|comment| {
        let outermost = comment.start >= last_end;
        if outermost {
            last_end = comment.end;
        }
        outermost
    });
    comments
}

/// `text` without its comments, for a line or a table cell on its own.
pub(super) fn without_comments(text: &str) -> Cow<'_, str> {
    let marks = comment_marks_in_line(text);
    let comments = pair_comment_marks(marks.into_iter().map(|mark| (mark, None)));
    without_ranges(text, 0, &comments)
}

/// `text`, which starts at `start` in the note, without the parts of it that
/// are in the sorted ranges `hidden` of the note.
pub(super) fn without_ranges<'a>(
    text: &'a str,
    start: usize,
    hidden: &[Range<usize>],
) -> Cow<'a, str> {
    let end = start + text.len();
    let first = hidden.partition_point(|range| range.end <= start);
    let last = hidden.partition_point(|range| range.start < end);
    if first >= last {
        return Cow::Borrowed(text);
    }
    let mut visible = String::with_capacity(text.len());
    let mut shown_until = start;
    for range in &hidden[first..last] {
        if shown_until < range.start {
            visible.push_str(&text[shown_until - start..range.start - start]);
        }
        shown_until = range.end.min(end);
    }
    visible.push_str(&text[shown_until - start..]);
    Cow::Owned(visible)
}

/// `text` with [`BLANKED`] in place of what is in the sorted ranges `hidden`,
/// so that every other character stays at its offset. Line breaks stay, and so
/// do the marks that keep a line in its quote.
pub(super) fn blank_ranges<'a>(text: &'a str, hidden: &[Range<usize>]) -> Cow<'a, str> {
    if hidden.is_empty() {
        return Cow::Borrowed(text);
    }
    let mut blanked = String::with_capacity(text.len());
    for range in hidden {
        let shown = text.get(blanked.len()..range.start).unwrap_or_default();
        blanked.push_str(shown);
        let hidden = text.get(blanked.len()..range.end).unwrap_or_default();
        let mut opens_line = blanked.is_empty() || blanked.ends_with('\n');
        for character in hidden.chars() {
            opens_line = character == '\n' || (opens_line && matches!(character, ' ' | '\t' | '>'));
            if opens_line {
                blanked.push(character);
            } else {
                blanked.extend(std::iter::repeat_n(BLANKED, character.len_utf8()));
            }
        }
    }
    blanked.push_str(text.get(blanked.len()..).unwrap_or_default());
    Cow::Owned(blanked)
}

/// Maps an index into `without_ranges(text, start, hidden)` back to the same
/// character in `text`.
pub(super) fn index_before_hiding(
    mut index: usize,
    start: usize,
    hidden: &[Range<usize>],
) -> usize {
    let first = hidden.partition_point(|range| range.end <= start);
    for range in &hidden[first..] {
        if range.start > start + index {
            break;
        }
        index += range.end - range.start.max(start);
    }
    index
}

/// Whether what stands beside a construct on its lines is nothing the reader
/// sees: blanks, comments, and the `^id` that names the construct.
pub(super) fn nothing_shown_beside(before: &str, after: &str) -> bool {
    if !without_comments(before).trim().is_empty() {
        return false;
    }
    let after = without_comments(after);
    let name = sections::trailing_block_id(&after).filter(|id| id.start > 0);
    after[..name.map_or(after.len(), |id| id.start)]
        .trim()
        .is_empty()
}

impl MarkerSet {
    pub(super) fn hidden_offsets(&self, snapshot: &MultiBufferSnapshot) -> Vec<Range<usize>> {
        self.hidden
            .iter()
            .map(|range| range.start.to_offset(snapshot).0..range.end.to_offset(snapshot).0)
            .collect()
    }
}

impl Extraction<'_> {
    /// Finds Obsidian's `%%comments%%`, which can run over several blocks, so
    /// the whole note is scanned rather than its prose regions. The scans that
    /// follow treat a comment like code: a citation in one is not cited.
    ///
    /// `starts_in_comment` is for the body of a callout, when a comment in the
    /// title goes on in it.
    pub(super) fn scan_comments(&mut self, starts_in_comment: bool) {
        let literal = [self.code_spans.as_slice(), &self.literal_regions].concat();
        let marks = comment_marks(self.text, &literal);
        if marks.len() + usize::from(starts_in_comment) < 2 {
            return;
        }
        let containers = self
            .blocks
            .iter()
            .filter_map(|block| {
                let quoted = match block.kind {
                    BlockRenderKind::Table(_) => false,
                    BlockRenderKind::Quote | BlockRenderKind::Callout { .. } => true,
                    _ => return None,
                };
                Some((self.offsets(&block.range), quoted))
            })
            .collect::<Vec<_>>();
        let marks = marks.into_iter().map(|mark| {
            let container = containers.iter().position(|(range, quoted)| {
                // An unprefixed line right under a quote belongs to it in
                // markdown, but it is where a comment around the quote ends.
                range.contains(&mark)
                    && (!quoted
                        || self.text[range.start..mark]
                            .rsplit('\n')
                            .next()
                            .is_some_and(|line| line.trim_start().starts_with('>')))
            });
            (mark, container)
        });
        let opened_above = starts_in_comment.then_some((0, None));
        let comments = pair_comment_marks(opened_above.into_iter().chain(marks));
        self.code_spans.extend(comments.iter().cloned());
        self.comments = comments;
    }

    /// Hides the comments and the `^id` that names a block. The ones that
    /// fill their lines take the lines with them.
    pub(super) fn hide_comments_and_block_ids(&mut self) {
        let comments = std::mem::take(&mut self.comments);
        let mut hidden = comments.clone();
        self.collect_block_ids(&mut hidden);
        if hidden.is_empty() {
            return;
        }
        hidden.sort_by_key(|range| range.start);
        self.restore_rules(&hidden);
        self.drop_commented_markers(&comments);

        // `%%one%% %%two%%` fills its line only when taken together.
        let mut runs: Vec<Range<usize>> = Vec::with_capacity(hidden.len());
        for range in hidden {
            match runs.last_mut() {
                Some(last)
                    if self.text[last.end..range.start]
                        .chars()
                        .all(|character| matches!(character, ' ' | '\t')) =>
                {
                    last.end = range.end;
                }
                _ => runs.push(range),
            }
        }

        let mut cuts = Vec::with_capacity(runs.len());
        let mut whole_lines: Vec<Range<usize>> = Vec::new();
        for range in runs {
            let start = self.text[..range.start]
                .rfind('\n')
                .map_or(0, |newline| newline + 1);
            let end = self.text[range.end..]
                .find('\n')
                .map_or(self.text.len(), |newline| range.end + newline);
            let is_blank = |beside: Range<usize>| self.text[beside].trim().is_empty();
            if !is_blank(start..range.start) || !is_blank(range.end..end) {
                self.hide(range.clone(), range.clone());
                cuts.push(range);
                continue;
            }
            match whole_lines.last_mut() {
                Some(last) if last.end + 1 == start => last.end = end,
                _ => whole_lines.push(start..end),
            }
        }
        let widgets = self
            .blocks
            .iter()
            .filter(|block| !matches!(block.kind, BlockRenderKind::Heading { .. }))
            .map(|block| self.offsets(&block.range))
            .collect::<Vec<_>>();
        for lines in whole_lines {
            let has_next = lines.end < self.text.len();
            let widget_below = widgets.iter().any(|widget| widget.start == lines.end + 1);
            let widget_above = widgets.iter().any(|widget| widget.end + 1 == lines.start);
            let ends_widget = widgets
                .iter()
                .any(|widget| widget.start < lines.start && widget.end == lines.end);
            // A row disappears only when one of its newlines is hidden, which
            // joins it to the line below or above. Joining it to a widget's
            // line would put the text inside what the widget replaces, and
            // joining a widget's last line to the next would do the same.
            let range = if has_next && !widget_below && !ends_widget {
                lines.start..lines.end + 1
            } else if lines.start > 0 && !widget_above {
                lines.start - 1..lines.end
            } else {
                lines.clone()
            };
            // Hidden with the line break before them, the lines are at the end
            // of the row above. The cursor shows them there, or it could go no
            // further to the right.
            let reveal_span = range.start.min(lines.start)..lines.end;
            self.hide(range.clone(), reveal_span);
            cuts.push(range);
        }
        cuts.sort_by_key(|cut| cut.start);
        self.hide_in_callout_titles(&cuts);
        self.hidden = cuts.into_iter().map(|cut| self.anchor_range(cut)).collect();
    }

    /// A callout's title is drawn from its marker, which was read before what
    /// is hidden was known.
    fn hide_in_callout_titles(&mut self, hidden: &[Range<usize>]) {
        let mut blocks = std::mem::take(&mut self.blocks);
        for block in &mut blocks {
            let range = self.offsets(&block.range);
            let BlockRenderKind::Callout { title, syntax, .. } = &mut block.kind else {
                continue;
            };
            let source = &self.text[range.clone()];
            let shown_title = match syntax {
                CalloutSyntax::Quote => {
                    let header = source.lines().next().unwrap_or_default();
                    parse_callout_header(&without_ranges(header, range.start, hidden))
                        .map(|(_, title, _)| title)
                }
                CalloutSyntax::QuartoDiv {
                    title_from_heading: true,
                } => quarto_heading_title(
                    without_ranges(source, range.start, hidden).lines().skip(1),
                ),
                CalloutSyntax::QuartoDiv { .. } => None,
            };
            if let Some(shown_title) = shown_title {
                *title = shown_title;
            }
        }
        self.blocks = blocks;
    }

    /// `---` under lines the reader does not see is a rule, but the grammar
    /// takes it for the underline of a heading and those lines for its title.
    fn restore_rules(&mut self, hidden: &[Range<usize>]) {
        let mut rules = Vec::new();
        let mut blocks = std::mem::take(&mut self.blocks);
        blocks.retain(|block| {
            if !matches!(block.kind, BlockRenderKind::Markdown) {
                return true;
            }
            let block = self.offsets(&block.range);
            let Some((title, underline)) = self.text[block.clone()].rsplit_once('\n') else {
                return true;
            };
            let underline_start = block.start + title.len() + 1;
            let is_shown =
                |text: &str, start| !without_ranges(text, start, hidden).trim().is_empty();
            if is_shown(title, block.start) || !is_shown(underline, underline_start) {
                return true;
            }
            let underline = underline.trim();
            if underline.len() >= 3 && underline.bytes().all(|byte| byte == b'-') {
                rules.push(underline_start);
            }
            false
        });
        self.blocks = blocks;
        for rule in rules {
            let row = MultiBufferOffset(rule).to_point(self.snapshot).row;
            self.push_block_rows(row, row, 1, BlockRenderKind::Rule);
        }
    }

    /// What the grammar found in a comment is neither drawn nor hidden piece
    /// by piece: a touched comment shows its source as it is written.
    fn drop_commented_markers(&mut self, comments: &[Range<usize>]) {
        if comments.is_empty() {
            return;
        }
        let snapshot = self.snapshot;
        let is_commented = |range: &Range<Anchor>| {
            let start = range.start.to_offset(snapshot).0;
            let end = range.end.to_offset(snapshot).0;
            let index = comments.partition_point(|comment| comment.end <= start);
            comments.get(index).is_some_and(|comment| {
                let holds_comment = start <= comment.start && comment.end <= end;
                comment.start < end && !holds_comment
            })
        };
        self.inline.retain(|marker| !is_commented(&marker.range));
        self.blocks.retain(|block| !is_commented(&block.range));
        self.pictures
            .retain(|picture| !is_commented(&picture.range));
        if self.references_heading.as_ref().is_some_and(is_commented) {
            self.references_heading = None;
        }
    }

    fn collect_block_ids(&self, hidden: &mut Vec<Range<usize>>) {
        let mut line_start = 0;
        for line in self.text.split_inclusive('\n') {
            if let Some(id) = sections::trailing_block_id(line) {
                let id = line_start + id.start..line_start + id.end;
                let is_literal = self
                    .code_spans
                    .iter()
                    .chain(&self.literal_regions)
                    .any(|other| other.start < id.end && id.start < other.end);
                if !is_literal {
                    hidden.push(id);
                }
            }
            line_start += line.len();
        }
    }

    pub(super) fn offsets(&self, range: &Range<Anchor>) -> Range<usize> {
        range.start.to_offset(self.snapshot).0..range.end.to_offset(self.snapshot).0
    }
}
