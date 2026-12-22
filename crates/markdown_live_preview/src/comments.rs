use super::*;

const COMMENT_MARK: &str = "%%";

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

/// The text of a table cell without its comments. A cell is drawn from its
/// text rather than by the editor, so nothing else can hide them there.
pub(super) fn without_comments(text: &str) -> Cow<'_, str> {
    if !text.contains(COMMENT_MARK) {
        return Cow::Borrowed(text);
    }
    let mut literal = code_span_ranges(text);
    literal.extend(cell_math_ranges(text).into_iter().map(|(math, _)| math));
    let marks = comment_marks(text, &literal);
    let mut visible = String::with_capacity(text.len());
    let mut shown_until = 0;
    for pair in marks.chunks_exact(2) {
        visible.push_str(&text[shown_until..pair[0]]);
        shown_until = pair[1] + COMMENT_MARK.len();
    }
    visible.push_str(&text[shown_until..]);
    Cow::Owned(visible)
}

impl Extraction<'_> {
    /// Finds Obsidian's `%%comments%%`, which can run over several blocks, so
    /// the whole note is scanned rather than its prose regions. The scans that
    /// follow treat a comment like code: a citation in one is not cited.
    pub(super) fn scan_comments(&mut self) {
        let literal = [self.code_spans.as_slice(), &self.literal_regions].concat();
        let marks = comment_marks(self.text, &literal);
        if marks.len() < 2 {
            return;
        }
        // Two values like `50%%` can stand in a table or a quote and in the
        // text around it. Pairing those would hide everything in between.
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
        let mut open_marks: HashMap<Option<usize>, usize> = HashMap::default();
        let mut comments = Vec::new();
        for mark in marks {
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
        self.code_spans.extend(comments.iter().cloned());
        self.comments = comments;
    }

    /// Hides the comments and the `^id` that names a block. The ones that
    /// fill their lines take the lines with them.
    pub(super) fn hide_comments_and_block_ids(&mut self) {
        let mut hidden = std::mem::take(&mut self.comments);
        self.drop_commented_markers(&hidden);
        self.collect_block_ids(&mut hidden);
        hidden.sort_by_key(|range| range.start);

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

        let mut whole_lines: Vec<Range<usize>> = Vec::new();
        for range in runs {
            if !self.range_is_alone_on_its_lines(range.clone()) {
                self.hide(range.clone(), range);
                continue;
            }
            let start = self.text[..range.start]
                .rfind('\n')
                .map_or(0, |newline| newline + 1);
            let end = self.text[range.end..]
                .find('\n')
                .map_or(self.text.len(), |newline| range.end + newline);
            match whole_lines.last_mut() {
                Some(last) if last.end + 1 == start => last.end = end,
                _ => whole_lines.push(start..end),
            }
        }
        if whole_lines.is_empty() {
            return;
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
            // A row disappears only when one of its newlines is hidden, which
            // joins it to the line below or above. Joining it to a widget's
            // line would put the text inside what the widget replaces.
            let range = if has_next && !widget_below {
                lines.start..lines.end + 1
            } else if lines.start > 0 && !widget_above {
                lines.start - 1..lines.end
            } else {
                lines.clone()
            };
            self.hide(range, lines);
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

    fn offsets(&self, range: &Range<Anchor>) -> Range<usize> {
        range.start.to_offset(self.snapshot).0..range.end.to_offset(self.snapshot).0
    }
}
