//! Reads a note and says what is drawn in it, and where.

use crate::{
    LivePreviewAddon, MARKDOWN, MARKDOWN_INLINE, aim,
    callout_text::{
        CalloutSyntax, QuartoCallout, is_quarto_div_closer, parse_callout_header,
        parse_quarto_div_opener, plain_heading_text, quarto_attribute_spans, quarto_heading_title,
    },
    comments,
    display_lines::{DisplayLine, display_line, pair_signs},
    empty_rows, frames_page, line_break, line_pictures,
    links::wikilink_words,
    markers::{BlockMarker, BlockRenderKind, InlineKind, InlineMarker, LinkDestination, MarkerSet},
    reading,
    references::{citation_keys, is_quarto_cross_reference, is_references_heading},
    sections,
    sections::OwnSection,
    still_page::LastDrawing,
    tables::{
        TableStructure, cell_math_ranges, continues_table, loose_dollars, parse_table_at,
        parse_table_rows, split_table_row_text, table_alignments,
    },
};
use editor::Editor;
use gpui::{App, SharedString};
use language::LanguageName;
use math_render::MathStyle;
use multi_buffer::{
    Anchor, MultiBufferOffset, MultiBufferRow, MultiBufferSnapshot, ToOffset as _, ToPoint as _,
};
use std::{borrow::Cow, ops::Range, path::Path};
use text::Point;

pub(super) fn is_quarto_path(path: &Path) -> bool {
    path.extension().and_then(|extension| extension.to_str()) == Some(QUARTO_EXTENSION)
}

pub(super) fn is_quarto_editor(editor: &Editor, cx: &App) -> bool {
    if let Some(parent) = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.callout.as_ref())
    {
        return parent.quarto;
    }
    editor
        .buffer()
        .read(cx)
        .as_singleton()
        .and_then(|buffer| buffer.read(cx).file().cloned())
        // By its name: the path in the project of a note opened by itself is empty.
        .is_some_and(|file| {
            Path::new(file.file_name(cx))
                .extension()
                .is_some_and(|extension| extension == QUARTO_EXTENSION)
        })
}

pub(super) const QUARTO_EXTENSION: &str = "qmd";

// --- Marker extraction ---

pub(super) fn extract_markers(editor: &Editor, cx: &App) -> Option<MarkerSet> {
    let multibuffer = editor.buffer().read(cx);
    let buffer = multibuffer.as_singleton()?;
    // Extraction reads tree-sitter's byte offsets, which are buffer-relative,
    // and anchors them as multibuffer offsets. An expanded diff hunk splices
    // the deleted rows into the multibuffer's coordinate space, so the two
    // stop agreeing and every decoration below the hunk lands shifted by the
    // deleted text's length — replacing the wrong rows and concealing the
    // wrong spans, which reads as missing text. Reviewing a diff wants
    // unconcealed source anyway; the preview returns when the hunks collapse
    // (`DiffHunksToggled` drives that recompute, since collapsing edits no
    // buffer text and so reparses nothing).
    if multibuffer.has_expanded_diff_hunks_in_ranges(&[Anchor::Min..Anchor::Max], cx) {
        return None;
    }
    let buffer = buffer.read(cx);
    let language = buffer.language()?;
    if language.name() != LanguageName::new(MARKDOWN) {
        return None;
    }
    let buffer_snapshot = buffer.snapshot();
    let multibuffer_snapshot = editor.buffer().read(cx).snapshot(cx);
    let text = buffer_snapshot.text();

    let mut extraction = Extraction {
        text: &text,
        snapshot: &multibuffer_snapshot,
        prose_regions: Vec::new(),
        code_spans: Vec::new(),
        literal_regions: Vec::new(),
        quotes: Vec::new(),
        comments: Vec::new(),
        hidden: Vec::new(),
        heading_regions: Vec::new(),
        last_table_end_row: None,
        references_heading: None,
        inline: Vec::new(),
        blocks: Vec::new(),
        pictures: Vec::new(),
        strikethrough: Vec::new(),
        italic: Vec::new(),
        bold: Vec::new(),
        false_emphasis: Vec::new(),
        link_text: Vec::new(),
        definitions: Vec::new(),
        definition_ranges: Vec::new(),
        ordered_markers: Vec::new(),
        list_items: Vec::new(),
        indented_code: Vec::new(),
        citations: Vec::new(),
        citation_groups: Vec::new(),
        bare_citations: Vec::new(),
        highlights: Vec::new(),
        tags: Vec::new(),
        code: Vec::new(),
        bracket_math: Vec::new(),
        quarto: is_quarto_editor(editor, cx),
    };

    let mut block_roots = Vec::new();
    let mut inline_roots = Vec::new();
    for layer in buffer_snapshot.syntax_layers() {
        match layer.language.name().as_ref() {
            MARKDOWN => block_roots.push(layer.node()),
            MARKDOWN_INLINE => inline_roots.push(layer.node()),
            _ => {}
        }
    }
    let read_again = empty_rows::read_again(
        &text,
        &block_roots,
        &inline_roots,
        editor
            .addon::<LivePreviewAddon>()
            .and_then(|addon| addon.markers.as_ref()?.read_again.as_ref()),
    );
    if let Some(read_again) = &read_again {
        read_again.replace(&mut block_roots, &mut inline_roots);
    }
    let mut retry_dollars = Vec::new();
    let mut delimiters = Vec::new();
    for root in &inline_roots {
        collect_math_delimiters(*root, &text, &mut delimiters, &mut retry_dollars);
    }
    delimiters.sort_by_key(|(range, _)| range.start);
    let (displays, unclosed) = extraction.claim_display_lines(&block_roots, &inline_roots);
    let in_display = |offset| {
        let index = displays.partition_point(|math| math.end <= offset);
        displays
            .get(index)
            .is_some_and(|math| math.contains(&offset))
    };
    delimiters.retain(|(range, _)| !in_display(range.start));
    for root in block_roots {
        extraction.walk_block_layer(root, &delimiters, in_display);
    }
    extraction.recover_tables_below(&displays, unclosed);
    extraction.claim_bracket_math(delimiters);
    extraction.bracket_math.sort_by_key(|range| range.start);
    extraction.retry_dollars(retry_dollars);
    for root in inline_roots {
        extraction.walk_inline_layer(root);
    }

    let starts_in_comment = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.callout.as_ref())
        .is_some_and(|callout| callout.starts_in_comment);
    extraction.scan_comments(starts_in_comment);
    extraction.scan_drawings();
    order_spans(&mut extraction.code_spans);
    // Heading text can carry links, notes and marks too. Keep it separate
    // for paragraph breaks and tags, where a leading # means something else.
    let paragraphs = extraction.prose_regions.len();
    extraction
        .prose_regions
        .extend_from_slice(&extraction.heading_regions);
    extraction.scan_wikilinks();
    extraction.scan_citations();
    extraction.scan_footnotes();
    extraction.scan_highlights();
    extraction.prose_regions.truncate(paragraphs);
    extraction.scan_tags();
    // Pandoc syntax that plain notes never meant: a `:::` or `{#id}` in a
    // `.md` note stays text, as it always has.
    if extraction.quarto {
        extraction.scan_quarto_callouts();
        extraction.scan_quarto_attributes();
    }
    extraction.hide_comments_and_block_ids();
    extraction.hide_signs_without_width();
    extraction.drop_pictures_in_blocks();
    let soft_breaks = extraction.soft_breaks();

    let Extraction {
        inline,
        mut blocks,
        pictures,
        references_heading,
        strikethrough,
        italic,
        bold,
        false_emphasis,
        link_text,
        definitions,
        definition_ranges,
        ordered_markers,
        list_items,
        indented_code,
        citations,
        citation_groups,
        bare_citations,
        highlights,
        tags,
        code,
        hidden,
        ..
    } = extraction;

    // Blocks from different layers can overlap (e.g. an image inside a table
    // row); keep the outermost region and drop any block nested in or
    // overlapping a previous one.
    blocks.sort_by(|a, b| {
        let a_start = a.range.start.to_offset(&multibuffer_snapshot);
        let b_start = b.range.start.to_offset(&multibuffer_snapshot);
        a_start.cmp(&b_start).then_with(|| {
            let a_end = a.range.end.to_offset(&multibuffer_snapshot);
            let b_end = b.range.end.to_offset(&multibuffer_snapshot);
            b_end.cmp(&a_end)
        })
    });
    let mut last_end = 0;
    blocks.retain(|block| {
        let start = block.range.start.to_offset(&multibuffer_snapshot).0;
        let end = block.range.end.to_offset(&multibuffer_snapshot).0;
        if start < last_end {
            false
        } else {
            last_end = end;
            true
        }
    });

    let note_text = match editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.callout.as_ref())
    {
        Some(parent) => parent.note_text.clone(),
        None if sections::embeds_own_section(&text) => SharedString::from(text.clone()),
        None => SharedString::default(),
    };
    let own_sections = OwnSection::find_all(
        &note_text,
        blocks.iter().filter_map(|block| match &block.kind {
            BlockRenderKind::Embed {
                target,
                section: Some(section),
            } if target.is_empty() => Some(section.as_str()),
            _ => None,
        }),
    );

    Some(MarkerSet {
        read_again,
        inline,
        blocks,
        pictures,
        references_heading,
        strikethrough,
        italic,
        bold,
        false_emphasis,
        link_text,
        definitions: definitions.join("\n"),
        definition_ranges,
        ordered_markers,
        list_items,
        indented_code,
        citations,
        citation_groups,
        bare_citations,
        highlights,
        tags,
        code,
        soft_breaks,
        note_text,
        own_sections,
        hidden,
    })
}

// A drawing or comment may enclose other spans. Keep both ends in order
// so later scans can find the first possible overlap by halves.
pub(super) fn order_spans(spans: &mut Vec<Range<usize>>) {
    spans.sort_by_key(|range| range.start);
    spans.dedup_by(|next, previous| {
        if next.start >= previous.end {
            return false;
        }
        previous.end = previous.end.max(next.end);
        true
    });
}

pub(super) struct Extraction<'a> {
    pub(super) text: &'a str,
    pub(super) snapshot: &'a MultiBufferSnapshot,
    /// Prose regions (the block grammar's `inline` nodes), and the code spans
    /// and `\(...\)`/`\[...\]` formulas within them, used to scan for
    /// wikilinks and the like only where they can occur.
    pub(super) prose_regions: Vec<Range<usize>>,
    pub(super) code_spans: Vec<Range<usize>>,
    /// Code blocks, `$` formulas and properties, where `%%` and `^id` are text.
    pub(super) literal_regions: Vec<Range<usize>>,
    /// Quotes and callouts, one in another as well.
    pub(super) quotes: Vec<Range<usize>>,
    /// `%%comments%%`, sorted and disjoint. They are in `code_spans` as well.
    pub(super) comments: Vec<Range<usize>>,
    /// See [`MarkerSet::hidden`].
    pub(super) hidden: Vec<Range<Anchor>>,
    /// The text of ATX headings, where formulas pair as in a paragraph.
    pub(super) heading_regions: Vec<Range<usize>>,
    /// End row of the last table block pushed, for deduplicating table nodes
    /// that fall inside an already-claimed textual table.
    pub(super) last_table_end_row: Option<u32>,
    pub(super) inline: Vec<InlineMarker>,
    pub(super) blocks: Vec<BlockMarker>,
    /// See [`MarkerSet::pictures`].
    pub(super) pictures: Vec<BlockMarker>,
    pub(super) references_heading: Option<Range<Anchor>>,
    pub(super) strikethrough: Vec<Range<Anchor>>,
    pub(super) italic: Vec<Range<Anchor>>,
    pub(super) bold: Vec<Range<Anchor>>,
    pub(super) false_emphasis: Vec<Range<Anchor>>,
    pub(super) link_text: Vec<Range<Anchor>>,
    pub(super) definitions: Vec<String>,
    pub(super) definition_ranges: Vec<Range<Anchor>>,
    pub(super) ordered_markers: Vec<Range<Anchor>>,
    pub(super) list_items: Vec<reading::page::ListItem>,
    pub(super) indented_code: Vec<Range<Anchor>>,
    pub(super) citations: Vec<Range<Anchor>>,
    pub(super) citation_groups: Vec<Range<Anchor>>,
    pub(super) bare_citations: Vec<Range<Anchor>>,
    pub(super) highlights: Vec<Range<Anchor>>,
    pub(super) tags: Vec<Range<Anchor>>,
    /// Inline code content (between the backticks), styled like the
    /// preview's pill: plain text color on a faint background.
    pub(super) code: Vec<Range<Anchor>>,
    /// Claimed `\(...\)` and `\[...\]` constructs, delimiters included,
    /// sorted and disjoint.
    pub(super) bracket_math: Vec<Range<usize>>,
    /// A Quarto document, whose `@fig-…`-style keys are cross-references
    /// that Quarto resolves, not citations.
    pub(super) quarto: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum BracketMathDelimiter {
    OpenInline,
    CloseInline,
    OpenDisplay,
    CloseDisplay,
}

/// Where a syntax node sits relative to the claimed bracket formulas.
pub(super) enum BracketMathOverlap {
    Clear,
    Inside,
    Straddles,
}

/// Collects the `\(`, `\)`, `\[`, and `\]` escapes of an inline tree, in no
/// particular order. Working from the tree rather than the text means a
/// formula's `\\[2pt]` line break is the escape `\\` followed by `[`, not an
/// opening `\[`, and code spans and `$` math are skipped for free.
pub(super) fn collect_math_delimiters(
    root: tree_sitter::Node,
    text: &str,
    delimiters: &mut Vec<(Range<usize>, BracketMathDelimiter)>,
    retry_dollars: &mut Vec<usize>,
) {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        match node.kind() {
            // `Foo_\(bar\)` in a destination escapes a URL's parentheses.
            "code_span" | "html_tag" | "uri_autolink" | "email_autolink" | "link_destination"
            | "link_title" => {}
            "latex_block" if holds_other_formulas(&text[node.byte_range()]) => {
                let source = &text[node.byte_range()];
                let lines = source.match_indices('\n').map(|(end, _)| end + 1);
                retry_dollars.extend(
                    std::iter::once(0)
                        .chain(lines)
                        .map(|line| node.start_byte() + line),
                );
            }
            "latex_block" => {
                if let Some(body) = text[node.byte_range()]
                    .strip_prefix('$')
                    .and_then(|s| s.strip_suffix('$'))
                    && !body.starts_with('$')
                    && !body.ends_with('$')
                    && loose_dollars(text, body, node.end_byte())
                {
                    retry_dollars.push(node.end_byte() - 1);
                }
            }
            "backslash_escape" => {
                let delimiter = match text.get(node.byte_range()) {
                    Some(r"\(") => BracketMathDelimiter::OpenInline,
                    Some(r"\)") => BracketMathDelimiter::CloseInline,
                    Some(r"\[") => BracketMathDelimiter::OpenDisplay,
                    Some(r"\]") => BracketMathDelimiter::CloseDisplay,
                    _ => continue,
                };
                delimiters.push((node.byte_range(), delimiter));
            }
            _ => push_children(node, &mut stack),
        }
    }
}

/// Whether a `$$…$$` holds more dollars: then its first pair is one that somebody has just begun in
/// front of other formulas. Those in the braces of `\text{}` are part of the formula.
pub(super) fn holds_other_formulas(formula: &str) -> bool {
    let Some(body) = formula
        .strip_prefix("$$")
        .and_then(|formula| formula.strip_suffix("$$"))
    else {
        return false;
    };
    let mut depth = 0usize;
    let mut is_escaped = false;
    for byte in body.bytes() {
        if is_escaped {
            is_escaped = false;
            continue;
        }
        match byte {
            b'\\' => is_escaped = true,
            b'{' => depth += 1,
            b'}' => depth = depth.saturating_sub(1),
            b'$' if depth == 0 => return true,
            _ => {}
        }
    }
    false
}

impl<'a> Extraction<'a> {
    /// The LaTeX between two delimiters, without the marks of the quote it is
    /// written in. The text of a drawn callout has none of them either.
    pub(super) fn formula_source(&self, range: Range<usize>) -> Option<Cow<'a, str>> {
        let source = self.text.get(range.clone())?;
        if !source.contains('\n') {
            return Some(Cow::Borrowed(source));
        }
        let depth = self
            .quotes
            .iter()
            .filter(|quote| quote.contains(&range.start))
            .count();
        Some(aim::without_quote_marks(source, depth))
    }
}

impl Extraction<'_> {
    /// A paragraph's line breaks that render as a space: not a hard break
    /// (two trailing spaces or a backslash), and not followed by a block
    /// quote marker, whose line keeps its own decoration.
    pub(super) fn soft_breaks(&self) -> Vec<Range<Anchor>> {
        let mut soft_breaks = Vec::new();
        for region in &self.prose_regions {
            let Some(prose) = self.text.get(region.clone()) else {
                continue;
            };
            for (index, _) in prose.match_indices('\n') {
                let before = &prose[..index];
                let trimmed = before.trim_end_matches([' ', '\t']);
                let trailing = before.len() - trimmed.len();
                if trailing >= 2
                    || trimmed.ends_with('\\')
                    || line_break::ends_with_line_break(trimmed)
                {
                    continue;
                }
                let after = &prose[index + 1..];
                let next = after.trim_start_matches([' ', '\t']);
                if next.is_empty() || next.starts_with(['>', '\n']) {
                    continue;
                }
                let start = region.start + trimmed.len();
                let end = region.start + index + 1 + (after.len() - next.len());
                soft_breaks.push(self.anchor_range(start..end));
            }
        }
        soft_breaks
    }

    pub(super) fn anchor_range(&self, range: Range<usize>) -> Range<Anchor> {
        // Bias the anchors inward so text inserted at the boundaries falls
        // outside the hidden range rather than growing it.
        self.snapshot.anchor_after(MultiBufferOffset(range.start))
            ..self.snapshot.anchor_before(MultiBufferOffset(range.end))
    }

    pub(super) fn hide(&mut self, range: Range<usize>, reveal_span: Range<usize>) {
        if range.start < range.end {
            self.inline.push(InlineMarker {
                range: self.anchor_range(range),
                kind: InlineKind::Hide {
                    reading_only: false,
                    reveal_span: self.anchor_range(reveal_span),
                },
            });
        }
    }

    /// In "$5 then $x$" the grammar used the opener of x to close the price.
    /// Read that line again from the disputed dollar before walking its syntax,
    /// so the next pair of misplaced delimiters cannot claim the same signs.
    pub(super) fn retry_dollars(&mut self, mut starts: Vec<usize>) {
        starts.sort_unstable();
        let mut through = 0;
        let mut found = Vec::new();
        for start in starts {
            if start < through {
                continue;
            }
            let line = self.text[start..].split('\n').next().unwrap_or_default();
            through = start + line.len();
            for (math, source) in cell_math_ranges(line) {
                if !line[math.clone()].starts_with('$') {
                    continue;
                }
                let range = start + math.start..start + math.end;
                let next = self
                    .bracket_math
                    .partition_point(|other| other.end <= range.start);
                if self
                    .bracket_math
                    .get(next)
                    .is_some_and(|other| other.start < range.end)
                {
                    continue;
                }
                found.push((
                    range.start..start + source.start,
                    start + source.end..range.end,
                ));
            }
        }
        if !found.is_empty() {
            for (open, close) in found {
                self.claim_bracket_formula(open, close, false);
            }
            self.bracket_math.sort_by_key(|range| range.start);
        }
    }

    /// Claims a `latex_block` node (`$x$` or `$$x$$`) as a math marker
    /// spanning the delimiters as well as the body, so concealing it replaces
    /// the whole construct with one typeset image.
    ///
    /// The grammar treats a run of one or more `$` as the delimiter, so the
    /// opening run's length is what separates inline from display math.
    /// Following Obsidian, `$...$` requires a non-space immediately inside
    /// each delimiter — so prose like "cost $5 and $10" stays prose — and,
    /// following Pandoc, no digit right after the closing `$`, while
    /// `$$...$$` tolerates padding. Display math that sits alone on its lines
    /// becomes a centered block; mid-line `$$...$$` renders inline (in
    /// compact text style) because a block replacement would swallow its
    /// neighbors and display-style layout cannot fit within a line.
    pub(super) fn latex(&mut self, node: tree_sitter::Node) {
        if self
            .text
            .get(node.byte_range())
            .is_some_and(holds_other_formulas)
        {
            return;
        }
        let mut delimiters = Vec::new();
        for index in 0..node.child_count() {
            let Some(child) = node.child(index) else {
                continue;
            };
            if child.kind() == "latex_span_delimiter" {
                delimiters.push(child);
            }
        }
        // An unterminated `$` parses without a closing delimiter; leave it as
        // plain text so typing a lone dollar sign does not flicker.
        let (Some(open), Some(close)) = (delimiters.first(), delimiters.last()) else {
            return;
        };
        if delimiters.len() < 2 || open.end_byte() > close.start_byte() {
            return;
        }

        let Some(source) = self.formula_source(open.end_byte()..close.start_byte()) else {
            return;
        };
        if source.trim().is_empty() {
            return;
        }

        let display = open.byte_range().len() >= 2;
        if !display && loose_dollars(self.text, &source, close.end_byte()) {
            return;
        }

        self.literal_regions.push(node.byte_range());
        if display && self.node_is_alone_on_its_lines(node) {
            let (start_row, end_row) = self.node_rows(node);
            self.push_block_rows(
                start_row,
                end_row,
                DISPLAY_MATH_ROWS,
                BlockRenderKind::Math {
                    source: source.into_owned(),
                },
            );
            return;
        }

        self.inline.push(InlineMarker {
            range: self.anchor_range(node.byte_range()),
            kind: InlineKind::Math {
                source: SharedString::from(source.into_owned()),
                // Mid-line `$$...$$` also uses inline (text) style: display
                // style stacks limits and full-size fractions, which cannot
                // fit within a fixed-height editor line.
                style: MathStyle::Inline,
            },
        });
    }

    /// Pairs the `\(...\)` and `\[...\]` delimiters within each paragraph and
    /// claims the formulas, rendering them like `$...$` and `$$...$$`.
    ///
    /// In CommonMark these are escaped punctuation, so the claim is narrower
    /// than for `$`: `\[...\]` is math only when it sits alone on its lines,
    /// the way LLMs and LaTeX write display math, which leaves the escaped
    /// brackets of `see \[1\]` (common in Pandoc and Notion output) as text.
    /// `\(...\)` may sit mid-line, since prose rarely escapes both
    /// parentheses, and tolerates padding like `$$`.
    pub(super) fn claim_bracket_math(
        &mut self,
        delimiters: Vec<(Range<usize>, BracketMathDelimiter)>,
    ) {
        if delimiters.is_empty() {
            return;
        }
        let mut regions = self.prose_regions.clone();
        regions.extend(self.heading_regions.iter().cloned());
        regions.sort_by_key(|region| region.start);
        let region_of = |offset: usize| {
            let index = regions.partition_point(|region| region.start <= offset);
            index
                .checked_sub(1)
                .filter(|&index| regions[index].end > offset)
        };

        let mut open: Option<(Range<usize>, BracketMathDelimiter, usize)> = None;
        for (range, delimiter) in delimiters {
            let Some(region) = region_of(range.start) else {
                continue;
            };
            if open
                .as_ref()
                .is_some_and(|(_, _, opener_region)| *opener_region != region)
            {
                open = None;
            }
            match delimiter {
                // A mid-line `\[` is an escaped bracket, never an opener, so
                // it cannot hold the paragraph's later formulas hostage.
                BracketMathDelimiter::OpenDisplay if !self.starts_its_line(range.start) => {}
                // A second opener means the first was a stray escape, as in
                // `\(1) see \(x\)`; no formula contains its own opener.
                BracketMathDelimiter::OpenInline | BracketMathDelimiter::OpenDisplay => {
                    open = Some((range, delimiter, region));
                }
                BracketMathDelimiter::CloseInline | BracketMathDelimiter::CloseDisplay => {
                    let closes = open.as_ref().is_some_and(|(_, opener_kind, _)| {
                        matches!(
                            (opener_kind, delimiter),
                            (
                                BracketMathDelimiter::OpenInline,
                                BracketMathDelimiter::CloseInline
                            ) | (
                                BracketMathDelimiter::OpenDisplay,
                                BracketMathDelimiter::CloseDisplay
                            )
                        )
                    });
                    if closes && let Some((opener, opener_kind, _)) = open.take() {
                        self.claim_bracket_formula(
                            opener,
                            range,
                            opener_kind == BracketMathDelimiter::OpenDisplay,
                        );
                    }
                }
            }
        }
    }

    pub(super) fn starts_its_line(&self, offset: usize) -> bool {
        self.text.get(..offset).is_some_and(|before| {
            before
                .rsplit('\n')
                .next()
                .is_none_or(|line| line.trim().is_empty())
        })
    }

    pub(super) fn claim_bracket_formula(
        &mut self,
        open: Range<usize>,
        close: Range<usize>,
        display: bool,
    ) -> bool {
        let construct = open.start..close.end;
        let Some(source) = self.formula_source(open.end..close.start) else {
            return false;
        };
        if source.trim().is_empty() {
            return false;
        }
        if display {
            if !self.range_is_alone_on_its_lines(construct.clone()) {
                return false;
            }
            let start_row = MultiBufferOffset(construct.start)
                .to_point(self.snapshot)
                .row;
            let end_row = MultiBufferOffset(construct.end).to_point(self.snapshot).row;
            self.push_block_rows(
                start_row,
                end_row,
                DISPLAY_MATH_ROWS,
                BlockRenderKind::Math {
                    source: source.into_owned(),
                },
            );
        } else {
            self.inline.push(InlineMarker {
                range: self.anchor_range(construct.clone()),
                kind: InlineKind::Math {
                    source: SharedString::from(source.into_owned()),
                    style: MathStyle::Inline,
                },
            });
        }
        self.code_spans.push(construct.clone());
        self.bracket_math.push(construct);
        true
    }

    pub(super) fn bracket_math_overlap(&self, range: Range<usize>) -> BracketMathOverlap {
        let first = self
            .bracket_math
            .partition_point(|math| math.end <= range.start);
        let last = self
            .bracket_math
            .partition_point(|math| math.start < range.end);
        if first >= last {
            return BracketMathOverlap::Clear;
        }
        let (first_math, last_math) = (&self.bracket_math[first], &self.bracket_math[last - 1]);
        if first + 1 == last && first_math.start <= range.start && range.end <= first_math.end {
            BracketMathOverlap::Inside
        } else if first_math.start < range.start || last_math.end > range.end {
            BracketMathOverlap::Straddles
        } else {
            BracketMathOverlap::Clear
        }
    }

    /// Whether the node is all the reader sees on its first and last lines.
    pub(super) fn node_is_alone_on_its_lines(&self, node: tree_sitter::Node) -> bool {
        self.range_is_alone_on_its_lines(node.byte_range())
    }

    pub(super) fn range_is_alone_on_its_lines(&self, range: Range<usize>) -> bool {
        let line_start = self.text[..range.start]
            .rfind('\n')
            .map_or(0, |index| index + 1);
        let line_end = self.text[range.end..]
            .find('\n')
            .map_or(self.text.len(), |index| range.end + index);
        let before = self.text.get(line_start..range.start);
        let after = self.text.get(range.end..line_end);
        match (before, after) {
            (Some(before), Some(after)) => comments::nothing_shown_beside(before, after),
            _ => false,
        }
    }

    /// The row extent of a node, excluding a trailing newline that tree-sitter
    /// includes in block constructs.
    pub(super) fn node_rows(&self, node: tree_sitter::Node) -> (u32, u32) {
        let start_row = node.start_position().row as u32;
        let mut end_row = node.end_position().row as u32;
        if node.end_position().column == 0 && end_row > start_row {
            end_row -= 1;
        }
        (start_row, end_row)
    }

    pub(super) fn are_rows_blank(&self, rows: Range<u32>) -> bool {
        rows.into_iter()
            .all(|row| self.snapshot.is_line_blank(MultiBufferRow(row)))
    }

    /// Pushes the pages an HTML block begins with, and returns how many rows
    /// they take. `None` where a page cannot have the whole line, as after the
    /// marker of a list: there its source shows, rather than nothing.
    pub(super) fn iframe_blocks(&mut self, node: tree_sitter::Node) -> Option<u32> {
        let line_start = node.start_byte() - node.start_position().column;
        let (Some(before), Some(html)) = (
            self.text.get(line_start..node.start_byte()),
            self.text.get(node.byte_range()),
        ) else {
            return Some(0);
        };
        let pages = frames_page::iframes(html);
        if !before.trim().is_empty() {
            let is_in_quote = before
                .chars()
                .all(|mark| mark.is_whitespace() || mark == '>');
            return (is_in_quote || pages.is_empty()).then_some(0);
        }
        let first_row = node.start_position().row as u32;
        let mut rows_taken = 0;
        for (rows, line) in pages {
            self.push_block_rows(
                first_row + rows.start,
                first_row + rows.end - 1,
                1,
                BlockRenderKind::SliderPage(line),
            );
            rows_taken = rows.end;
        }
        Some(rows_taken)
    }

    /// Remembers the heading block just pushed when it names the reference
    /// list. The last such heading wins, matching where a reference list
    /// sits in a manuscript.
    pub(super) fn note_references_heading(&mut self, node: tree_sitter::Node) {
        let title = self
            .text
            .get(node.byte_range())
            .and_then(|text| text.lines().next())
            .map(plain_heading_text)
            .unwrap_or_default();
        if is_references_heading(&title)
            && let Some(block) = self.blocks.last()
        {
            self.references_heading = Some(block.range.clone());
        }
    }

    pub(super) fn push_block_rows(
        &mut self,
        start_row: u32,
        end_row: u32,
        height_estimate: u32,
        kind: BlockRenderKind,
    ) {
        let start = Point::new(start_row, 0);
        let end = Point::new(end_row, self.snapshot.line_len(MultiBufferRow(end_row)));
        let line_start = self.snapshot.point_to_offset(start);
        let line_end = self.snapshot.point_to_offset(end);
        let first_line: String = self.snapshot.text_for_range(line_start..line_end).collect();
        let indent_columns = first_line
            .chars()
            .take_while(|character| character.is_whitespace())
            .map(|character| if character == '\t' { 4 } else { 1 })
            .sum();
        let range = self.snapshot.anchor_before(start)..self.snapshot.anchor_after(end);
        self.blocks.push(BlockMarker {
            range,
            height_estimate,
            kind,
            indent_columns,
            last_drawing: LastDrawing::default(),
            held: false,
        });
    }

    /// A run of Setext underlines can split one display formula across several inline trees.
    pub(super) fn claim_math_across_underlines(
        &mut self,
        mut heading: tree_sitter::Node,
        delimiters: &[(Range<usize>, BracketMathDelimiter)],
    ) -> bool {
        let boundary = delimiters.partition_point(|(range, _)| range.start < heading.end_byte());
        let (before, after) = delimiters.split_at(boundary);
        let (
            Some((open, BracketMathDelimiter::OpenDisplay)),
            Some((close, BracketMathDelimiter::CloseDisplay)),
        ) = (before.last(), after.first())
        else {
            return false;
        };
        if open.start < heading.start_byte() {
            return false;
        }
        while let Some(next) = heading.next_named_sibling() {
            if next.start_position().row != heading.end_position().row {
                break;
            }
            match next.kind() {
                "setext_heading" if next.end_byte() <= close.start => heading = next,
                "paragraph" if close.end <= next.end_byte() => {
                    return self.claim_bracket_formula(open.clone(), close.clone(), true);
                }
                _ => break,
            }
        }
        false
    }

    pub(super) fn push_table(&mut self, offsets: Range<MultiBufferOffset>, table: TableStructure) {
        let start = offsets.start.to_point(self.snapshot).row;
        let end = offsets.end.to_point(self.snapshot).row;
        // One textual table can contain several syntax nodes.
        if self.last_table_end_row.is_none_or(|last| start > last) {
            self.last_table_end_row = Some(end);
            self.push_block_rows(start, end, end - start + 2, BlockRenderKind::Table(table));
        }
    }

    pub(super) fn recover_paragraph_tables(&mut self, paragraph: tree_sitter::Node) {
        // The block grammar sees an over-wide header as prose, before it recognizes inline math.
        let text = &self.text[paragraph.byte_range()];
        let mut lines = text.lines().zip(paragraph.start_position().row as u32..);
        while let Some((header, row)) = lines.next() {
            if self.last_table_end_row.is_some_and(|end| row <= end)
                || !header.contains('|')
                || !(header.contains('$') || header.contains(r"\("))
            {
                continue;
            }
            let mut following = lines.clone();
            let Some(alignments) = following
                .next()
                .and_then(|(line, _)| table_alignments(line))
            else {
                continue;
            };
            let body = following
                .take_while(|(line, _)| continues_table(line))
                .map(|(_, row)| row);
            if let Some((range, table)) =
                parse_table_rows(self.snapshot, row, alignments, body, true)
            {
                self.push_table(range, table);
            }
        }
    }

    /// A sign at the left of a formula can make the grammar take the lines below the formula for the
    /// text of a list, and a table there for words. So it is while the formula is being written.
    pub(super) fn recover_tables_below(&mut self, displays: &[Range<usize>], unclosed: Vec<usize>) {
        for start in displays.iter().map(|math| math.end).chain(unclosed) {
            let next = displays.partition_point(|math| math.end <= start);
            let end = displays
                .get(next)
                .map_or(self.text.len(), |math| math.start);
            let first = MultiBufferOffset(start).to_point(self.snapshot).row + 1;
            let lines = self.text.get(start..end).unwrap_or_default();
            let lines = lines.split('\n').skip(1).take_while(|line| {
                let line = line.trim_start();
                !line.is_empty() && !line.starts_with(['<', '`', '~'])
            });
            let mut lines = lines.zip(first..).peekable();
            while let Some((header, row)) = lines.next() {
                let alignments = lines.peek().and_then(|(line, _)| table_alignments(line));
                let Some(alignments) = alignments else {
                    continue;
                };
                let cells = split_table_row_text(header, alignments.len()).0;
                let is_known = self.blocks.iter().any(|block| {
                    block.range.start.to_point(self.snapshot).row <= row
                        && row <= block.range.end.to_point(self.snapshot).row
                });
                if is_known || cells.len() != alignments.len() || !header.contains('|') {
                    continue;
                }
                let body = lines
                    .clone()
                    .skip(1)
                    .take_while(|(line, _)| continues_table(line))
                    .map(|(_, row)| row);
                if let Some((range, table)) =
                    parse_table_rows(self.snapshot, row, alignments, body, false)
                {
                    let end = range.end.to_point(self.snapshot).row;
                    self.push_block_rows(row, end, end - row + 2, BlockRenderKind::Table(table));
                    while lines.next_if(|(_, row)| *row <= end).is_some() {}
                }
            }
        }
    }

    /// Signs at the left of a sum can split it into lists, headings and quotes
    /// before the inline grammar gets to see both delimiters. Only join whole
    /// lines with a closing delimiter in the same run of nonblank text.
    pub(super) fn claim_display_lines(
        &mut self,
        blocks: &[tree_sitter::Node],
        inlines: &[tree_sitter::Node],
    ) -> (Vec<Range<usize>>, Vec<usize>) {
        if !self.text.contains("$$") && !self.text.contains(r"\[") {
            return Default::default();
        }

        let mut literal = Vec::new();
        let mut stack = blocks.iter().chain(inlines).copied().collect::<Vec<_>>();
        while let Some(node) = stack.pop() {
            match node.kind() {
                "fenced_code_block"
                | "indented_code_block"
                | "html_block"
                | "minus_metadata"
                | "plus_metadata"
                | "pipe_table"
                | "code_span"
                | "html_tag"
                | "link_destination"
                | "link_title" => literal.push(node.byte_range()),
                _ => push_children(node, &mut stack),
            }
        }
        literal.sort_by_key(|range| range.start);
        let mut literal = literal.into_iter().peekable();
        let mut runs = Vec::new();
        let mut signs = Vec::new();
        let mut offset = 0;
        for line in self.text.split_inclusive('\n') {
            let start = offset;
            offset += line.len();
            while literal.peek().is_some_and(|range| range.end <= start) {
                literal.next();
            }
            if line.trim().is_empty()
                || literal.peek().is_some_and(|range| range.start < offset)
                || line.contains("%%")
            {
                runs.push(std::mem::take(&mut signs));
                continue;
            }
            match display_line(line, start) {
                DisplayLine::Nothing => {}
                DisplayLine::Sign(sign) => signs.push(sign),
                DisplayLine::Wall => runs.push(std::mem::take(&mut signs)),
            }
        }
        runs.push(signs);
        let mut unclosed = Vec::new();
        for signs in runs {
            let pairs = pair_signs(self.text, &signs);
            unclosed.extend(signs.iter().map(|sign| sign.range.end).filter(|end| {
                !pairs
                    .iter()
                    .any(|(open, close)| *end == open.end || *end == close.end)
            }));
            for (open, close) in pairs {
                // After the mark of a list there is no room for a line of its own.
                let is_alone = self.range_is_alone_on_its_lines(open.start..close.end);
                self.claim_bracket_formula(open, close, is_alone);
            }
        }
        (self.bracket_math.clone(), unclosed)
    }

    pub(super) fn walk_block_layer(
        &mut self,
        root: tree_sitter::Node,
        delimiters: &[(Range<usize>, BracketMathDelimiter)],
        in_display: impl Fn(usize) -> bool + Copy,
    ) {
        let mut stack = vec![root];
        while let Some(node) = stack.pop() {
            // A container can continue beyond the closing line. Keep walking
            // so that a later list item or paragraph still gets its markers.
            if in_display(node.start_byte())
                || (node.kind() == "setext_heading"
                    && in_display(node.end_byte().saturating_sub(2)))
            {
                push_children(node, &mut stack);
                continue;
            }
            match node.kind() {
                "atx_heading" => {
                    self.heading_regions.extend(
                        (0..node.child_count())
                            .filter_map(|index| node.child(index))
                            .filter(|child| child.kind() == "inline")
                            .map(|child| child.byte_range()),
                    );
                    let (start_row, end_row) = self.node_rows(node);
                    let level = heading_level(node) as u8;
                    self.push_block_rows(start_row, end_row, 1, BlockRenderKind::Heading { level });
                    self.note_references_heading(node);
                }
                "setext_heading"
                    if self.bracket_math.last().is_some_and(|math| {
                        math.start <= node.start_byte() && node.end_byte() <= math.end
                    }) => {}
                "setext_heading" if self.claim_math_across_underlines(node, delimiters) => {
                    push_children(node, &mut stack);
                }
                "setext_heading" => {
                    let (start_row, end_row) = self.node_rows(node);
                    self.push_block_rows(start_row, end_row, 2, BlockRenderKind::Markdown);
                    self.note_references_heading(node);
                }
                "thematic_break" => {
                    let (start_row, end_row) = self.node_rows(node);
                    self.push_block_rows(start_row, end_row, 1, BlockRenderKind::Rule);
                }
                "paragraph" => {
                    self.recover_paragraph_tables(node);
                    push_children(node, &mut stack);
                }
                "pipe_table" => {
                    // Tree-sitter can end a table early at an all-empty row.
                    if let Some((range, table)) =
                        parse_table_at(self.snapshot, MultiBufferOffset(node.start_byte()))
                    {
                        self.push_table(range, table);
                    } else {
                        let (start, end) = self.node_rows(node);
                        self.push_block_rows(
                            start,
                            end,
                            end - start + 2,
                            BlockRenderKind::Markdown,
                        );
                    }
                }
                "indented_code_block" => {
                    self.literal_regions.push(node.byte_range());
                    let code = self.text.get(node.byte_range()).unwrap_or_default();
                    let end = node.start_byte() + code.trim_end().len();
                    self.indented_code
                        .push(self.anchor_range(node.start_byte()..end));
                }
                "fenced_code_block" => {
                    self.literal_regions.push(node.byte_range());
                    let (start_row, end_row) = self.node_rows(node);
                    self.push_block_rows(
                        start_row,
                        end_row,
                        end_row - start_row + 2,
                        BlockRenderKind::Markdown,
                    );
                }
                "minus_metadata" | "plus_metadata" => {
                    self.literal_regions.push(node.byte_range());
                    let (start_row, end_row) = self.node_rows(node);
                    // The card adds a "Properties" header and an "Add
                    // property" row beyond the property lines themselves.
                    self.push_block_rows(
                        start_row,
                        end_row,
                        end_row - start_row + 2,
                        BlockRenderKind::Frontmatter,
                    );
                }
                "html_block" => {
                    let (mut start_row, end_row) = self.node_rows(node);
                    let Some(page_rows) = self.iframe_blocks(node) else {
                        continue;
                    };
                    if page_rows > 0 && self.are_rows_blank(start_row + page_rows..end_row + 1) {
                        continue;
                    }
                    start_row += page_rows;
                    self.push_block_rows(
                        start_row,
                        end_row,
                        end_row - start_row + 1,
                        BlockRenderKind::Markdown,
                    );
                }
                "block_quote" => {
                    self.quotes.push(node.byte_range());
                    let (start_row, end_row) = self.node_rows(node);
                    let line_start = node.start_byte() - node.start_position().column;
                    // A widget takes whole lines, and without its marker a
                    // list item would be another text.
                    let follows_text =
                        self.text
                            .get(line_start..node.start_byte())
                            .is_some_and(|before| {
                                before.contains(|character: char| {
                                    !character.is_whitespace() && character != '>'
                                })
                            });
                    let header = self
                        .text
                        .get(node.byte_range())
                        .and_then(|text| text.lines().next())
                        .and_then(parse_callout_header);
                    let (kind, height) = match header {
                        Some((kind, title, collapse)) => (
                            BlockRenderKind::Callout {
                                kind,
                                title,
                                collapse,
                                syntax: CalloutSyntax::Quote,
                            },
                            // The same row count a plain block quote uses.
                            // It looks taller than its source — padding,
                            // a title row — but its body is markdown, where
                            // consecutive quoted lines collapse into one
                            // wrapped paragraph, so it usually is not.
                            // Guessing high made every callout on screen
                            // need a resize round, and enough of them at
                            // once exhausted the editor's prepaint depth.
                            end_row - start_row + 1,
                        ),
                        None if follows_text => {
                            push_children(node, &mut stack);
                            continue;
                        }
                        None => (BlockRenderKind::Quote, end_row - start_row + 1),
                    };
                    self.push_block_rows(start_row, end_row, height, kind);
                    push_children(node, &mut stack);
                }
                "link_reference_definition" => {
                    if let Some(text) = self.text.get(node.byte_range()) {
                        self.definitions.push(text.trim_end().to_string());
                    }
                    let trimmed_len = self
                        .text
                        .get(node.byte_range())
                        .map_or(0, |text| text.trim_end().len());
                    if trimmed_len > 0 {
                        let start = node.start_byte();
                        let range = self.anchor_range(start..start + trimmed_len);
                        self.definition_ranges.push(range);
                    }
                }
                "list_item" => {
                    self.list_item_markers(node);
                    self.list_item(node);
                    push_children(node, &mut stack);
                }
                "inline" => self.prose_regions.push(node.byte_range()),
                _ => push_children(node, &mut stack),
            }
        }
    }

    pub(super) fn list_item_markers(&mut self, node: tree_sitter::Node) {
        let mut list_marker = None;
        let mut task_marker = None;
        for index in 0..node.child_count() {
            let Some(child) = node.child(index) else {
                continue;
            };
            match child.kind() {
                "list_marker_minus" | "list_marker_plus" | "list_marker_star" => {
                    list_marker = Some(child);
                }
                "list_marker_dot" | "list_marker_parenthesis" => {
                    let Some(marker_text) = self.text.get(child.byte_range()) else {
                        continue;
                    };
                    let trimmed_len = marker_text.trim_end().len();
                    if trimmed_len > 0 {
                        let start = child.start_byte();
                        let range = self.anchor_range(start..start + trimmed_len);
                        self.ordered_markers.push(range);
                    }
                }
                "task_list_marker_checked" => task_marker = Some((child, true)),
                "task_list_marker_unchecked" => task_marker = Some((child, false)),
                _ => {}
            }
        }

        let Some(list_marker) = list_marker else {
            return;
        };

        if let Some((task_node, checked)) = task_marker {
            let range = list_marker.start_byte()..task_node.end_byte();
            let marker_range = self.anchor_range(task_node.byte_range());
            self.inline.push(InlineMarker {
                range: self.anchor_range(range),
                kind: InlineKind::Checkbox {
                    checked,
                    marker_range,
                },
            });
        } else {
            let Some(marker_text) = self.text.get(list_marker.byte_range()) else {
                return;
            };
            let trimmed_len = marker_text.trim_end().len();
            if trimmed_len == 0 {
                return;
            }
            let start = list_marker.start_byte();
            self.inline.push(InlineMarker {
                range: self.anchor_range(start..start + trimmed_len),
                kind: InlineKind::Bullet,
            });
        }
    }

    pub(super) fn suppress_false_emphasis(&mut self, node: tree_sitter::Node) {
        // Nested markup (for example a link) has its own syntax capture.
        // Only suppress the parts that inherit the rejected emphasis.
        let mut start = node.start_byte();
        for child in node.named_children(&mut node.walk()) {
            if matches!(
                child.kind(),
                "emphasis_delimiter"
                    | "backslash_escape"
                    | "entity_reference"
                    | "numeric_character_reference"
                    | "hard_line_break"
            ) {
                continue;
            }
            if start < child.start_byte() {
                let range = self.anchor_range(start..child.start_byte());
                self.false_emphasis.push(range);
            }
            start = child.end_byte();
        }
        if start < node.end_byte() {
            let range = self.anchor_range(start..node.end_byte());
            self.false_emphasis.push(range);
        }
    }

    pub(super) fn walk_inline_layer(&mut self, root: tree_sitter::Node) {
        let mut stack = vec![root];
        while let Some(node) = stack.pop() {
            match self.bracket_math_overlap(node.byte_range()) {
                BracketMathOverlap::Clear => {}
                BracketMathOverlap::Inside => continue,
                // Emphasis the grammar paired across a formula's edge, as in
                // `\( a*b \) and c*`, is not emphasis the reader wrote.
                BracketMathOverlap::Straddles => {
                    if matches!(
                        node.kind(),
                        "emphasis" | "strong_emphasis" | "strikethrough"
                    ) {
                        self.suppress_false_emphasis(node);
                    }
                    push_children(node, &mut stack);
                    continue;
                }
            }
            match node.kind() {
                "emphasis" | "strong_emphasis" | "strikethrough" => {
                    let range = self.anchor_range(node.byte_range());
                    match node.kind() {
                        "strikethrough" => self.strikethrough.push(range),
                        "emphasis" => self.italic.push(range),
                        _ => self.bold.push(range),
                    }
                    for index in 0..node.child_count() {
                        let Some(child) = node.child(index) else {
                            continue;
                        };
                        if child.kind() == "emphasis_delimiter" {
                            self.hide(child.byte_range(), node.byte_range());
                        }
                    }
                    push_children(node, &mut stack);
                }
                "latex_block" => {
                    self.latex(node);
                }
                // Two spaces that end a line are not seen, but a backslash is.
                "backslash_escape" | "hard_line_break"
                    if self
                        .text
                        .get(node.byte_range())
                        .is_some_and(|sign| sign.starts_with('\\')) =>
                {
                    let start = node.start_byte();
                    self.inline.push(InlineMarker {
                        range: self.anchor_range(start..start + 1),
                        kind: InlineKind::Hide {
                            reveal_span: self.anchor_range(node.byte_range()),
                            reading_only: true,
                        },
                    });
                }
                "html_tag" => self.line_break(node),
                "code_span" => {
                    self.code_spans.push(node.byte_range());
                    let mut content = node.byte_range();
                    for index in 0..node.child_count() {
                        let Some(child) = node.child(index) else {
                            continue;
                        };
                        if child.kind() == "code_span_delimiter" {
                            let delimiter = child.byte_range();
                            if delimiter.start == content.start {
                                content.start = delimiter.end;
                            } else {
                                content.end = content.end.min(delimiter.start);
                            }
                            self.hide(delimiter, node.byte_range());
                        }
                    }
                    if content.start < content.end {
                        let range = self.anchor_range(content);
                        self.code.push(range);
                    }
                }
                // Footnotes side by side, `[^1][^2]`, are a link with a name to the grammar.
                // As a link, the brackets would be hidden with all that is between them.
                "full_reference_link"
                    if self.text.get(node.byte_range()).is_some_and(|source| {
                        source.starts_with("[^") || source.contains("][^")
                    }) =>
                {
                    push_children(node, &mut stack);
                }
                "inline_link" | "full_reference_link" | "collapsed_reference_link" => {
                    let mut open_bracket = None;
                    let mut close_bracket = None;
                    for index in 0..node.child_count() {
                        let Some(child) = node.child(index) else {
                            continue;
                        };
                        match child.kind() {
                            "[" if open_bracket.is_none() => open_bracket = Some(child),
                            "]" => close_bracket = Some(child),
                            _ => {}
                        }
                    }
                    // A standalone link wrapping an image renders as an image
                    // widget built from just the inner image markdown: the
                    // markdown renderer degrades a link-wrapped image to
                    // literal text (the preview pane has the same limit). The
                    // image sits under a `link_text` node, not directly under
                    // the link.
                    let wrapped_image = (0..node.child_count())
                        .filter_map(|index| node.child(index))
                        .find_map(|child| {
                            if child.kind() == "image" {
                                Some(child)
                            } else if child.kind() == "link_text" {
                                (0..child.child_count())
                                    .filter_map(|index| child.child(index))
                                    .find(|grandchild| grandchild.kind() == "image")
                            } else {
                                None
                            }
                        });
                    if let (Some(open), Some(close)) = (open_bracket, close_bracket)
                        && open.end_byte() < close.start_byte()
                    {
                        let range = self.anchor_range(open.end_byte()..close.start_byte());
                        self.link_text.push(range);
                    }
                    // A link with a destination and plain text becomes a
                    // click target that opens it. Link text carrying its own
                    // markup (`[**bold**](x)`) keeps the bracket-only
                    // concealment below, which renders that markup, since the
                    // click target draws its label as plain text.
                    let destination = (node.kind() == "inline_link" && wrapped_image.is_none())
                        .then(|| self.link_node_destination(node))
                        .flatten();
                    let plain_label = match (open_bracket, close_bracket) {
                        (Some(open), Some(close)) => self
                            .text
                            .get(open.end_byte()..close.start_byte())
                            .map(str::trim)
                            .filter(|label| {
                                !label.is_empty()
                                    && !label
                                        .contains(['*', '_', '`', '[', ']', '!', '<', '\\', '\n'])
                                    && cell_math_ranges(label).is_empty()
                            }),
                        _ => None,
                    };
                    if let (Some(destination), Some(label)) = (destination, plain_label) {
                        self.inline.push(InlineMarker {
                            range: self.anchor_range(node.byte_range()),
                            kind: InlineKind::Link {
                                destination: LinkDestination::Markdown(SharedString::from(
                                    destination,
                                )),
                                label: SharedString::from(label.to_string()),
                            },
                        });
                        push_children(node, &mut stack);
                        continue;
                    }
                    if let Some(open) = open_bracket {
                        self.hide(open.byte_range(), node.byte_range());
                    }
                    if let Some(close) = close_bracket {
                        self.hide(close.start_byte()..node.end_byte(), node.byte_range());
                    }
                    if let Some(image_node) = wrapped_image
                        && self.is_alone_on_line(node)
                    {
                        let image_range = image_node.byte_range();
                        let range = self
                            .snapshot
                            .anchor_before(MultiBufferOffset(image_range.start))
                            ..self
                                .snapshot
                                .anchor_after(MultiBufferOffset(image_range.end));
                        let kind = self.image_kind(image_node);
                        self.blocks.push(BlockMarker {
                            range,
                            height_estimate: 8,
                            kind,
                            indent_columns: 0,
                            last_drawing: LastDrawing::default(),
                            held: false,
                        });
                    }
                    push_children(node, &mut stack);
                }
                "uri_autolink" | "email_autolink" => {
                    let range = node.byte_range();
                    if range.len() < 2 {
                        continue;
                    }
                    let inner = range.start + 1..range.end - 1;
                    match self.text.get(inner).map(str::trim) {
                        // `<https://..>` opens like any other link; the
                        // angle brackets are its only syntax.
                        Some(url) if node.kind() == "uri_autolink" && !url.is_empty() => {
                            self.inline.push(InlineMarker {
                                range: self.anchor_range(range),
                                kind: InlineKind::Link {
                                    destination: LinkDestination::Markdown(SharedString::from(
                                        url.to_string(),
                                    )),
                                    label: SharedString::from(url.to_string()),
                                },
                            });
                        }
                        _ => {
                            self.hide(range.start..range.start + 1, range.clone());
                            self.hide(range.end - 1..range.end, range);
                        }
                    }
                }
                "image" => {
                    // `![[...]]` is an Obsidian embed, not a markdown image;
                    // `embed_image_block` (via `scan_wikilinks`) renders it.
                    if self
                        .text
                        .get(node.byte_range())
                        .is_some_and(|text| text.starts_with("![["))
                    {
                        continue;
                    }
                    if self.image_block(node) {
                        continue;
                    }
                    if let Some(description) = (0..node.child_count())
                        .filter_map(|index| node.child(index))
                        .find(|child| child.kind() == "image_description")
                    {
                        // Nothing says where the picture is, but the alt
                        // text can show: conceal `![` and `](url)` like links.
                        self.hide(
                            node.start_byte()..description.start_byte(),
                            node.byte_range(),
                        );
                        self.hide(description.end_byte()..node.end_byte(), node.byte_range());
                    }
                }
                _ => push_children(node, &mut stack),
            }
        }
    }

    pub(super) fn overlaps_code(&self, range: Range<usize>) -> bool {
        let first = self
            .code_spans
            .partition_point(|span| span.end <= range.start);
        self.code_spans
            .get(first)
            .is_some_and(|span| span.start < range.end)
    }

    /// Conceal Obsidian-style wikilinks: `[[Note]]`, `[[Note|alias]]`, and
    /// `[[Note#heading]]`. Zed's markdown grammar has no wikilink nodes, so
    /// this scans the prose regions directly, skipping code spans; embeds
    /// (`![[...]]`) are left raw.
    pub(super) fn scan_wikilinks(&mut self) {
        if !self.text.contains("[[") {
            return;
        }
        let mut replaced = Vec::new();
        let mut links = std::mem::take(&mut self.link_text);
        let mut inline = std::mem::take(&mut self.inline);
        let regions = std::mem::take(&mut self.prose_regions);
        for region in &regions {
            let Some(region_text) = self.text.get(region.clone()) else {
                continue;
            };
            let mut search_from = 0;
            while let Some(open_offset) = region_text[search_from..].find("[[") {
                let open = search_from + open_offset;
                let Some(close_offset) = region_text[open + 2..].find("]]") else {
                    break;
                };
                let close = open + 2 + close_offset;
                search_from = close + 2;

                let inner = &region_text[open + 2..close];
                if inner.is_empty() || inner.contains('\n') || inner.contains("[[") {
                    continue;
                }
                let is_embed = region_text[..open].ends_with('!');
                let start = region.start + open;
                let end = region.start + close + 2;
                if self.overlaps_code(start..end) {
                    continue;
                }
                if is_embed {
                    self.embed_block(start - 1, end, inner, &mut replaced);
                    continue;
                }

                // `[[target|alias]]` shows only the alias. The link text is
                // also colored as a link for when the cursor reveals the raw
                // `[[..]]`.
                let (target, label, label_start) = match inner.find('|') {
                    Some(pipe) => (
                        &inner[..pipe],
                        Cow::Borrowed(&inner[pipe + 1..]),
                        start + 2 + pipe + 1,
                    ),
                    None => (inner, wikilink_words(inner), start + 2),
                };
                // The grammar takes the inner brackets for a link of their own.
                replaced.push(start..end);
                let range = self.anchor_range(label_start..end - 2);
                self.link_text.push(range);
                // As with a Markdown link, a formula in the label is drawn in the text.
                if !cell_math_ranges(&label).is_empty() {
                    // The words around it are those of the file, so only the heading can show.
                    let address = match inner.rfind('#') {
                        Some(sign) if !inner.contains('|') => sign + 1,
                        _ => 0,
                    };
                    self.hide(start..label_start + address, start..end);
                    self.hide(end - 2..end, start..end);
                    continue;
                }
                self.inline.push(InlineMarker {
                    range: self.anchor_range(start..end),
                    kind: InlineKind::Link {
                        destination: LinkDestination::Wikilink(SharedString::from(
                            target.trim().to_string(),
                        )),
                        label: SharedString::from(label.trim().to_string()),
                    },
                });
            }
        }
        self.prose_regions = regions;

        // Remove the inner links once, before adding the labels and markers
        // just made. Each search only has to check one wikilink.
        replaced.sort_by_key(|range| range.start);
        let snapshot = self.snapshot;
        let is_within = |inner: &Range<Anchor>| {
            let start = inner.start.to_offset(snapshot).0;
            let index = replaced.partition_point(|range| range.end <= start);
            replaced.get(index).is_some_and(|range| {
                range.start <= start && inner.end.to_offset(snapshot).0 <= range.end
            })
        };
        links.retain(|text| !is_within(text));
        inline.retain(|marker| {
            let InlineKind::Hide { reveal_span, .. } = &marker.kind else {
                return true;
            };
            let starts_with_bracket = self
                .text
                .get(reveal_span.start.to_offset(snapshot).0..)
                .is_some_and(|text| text.starts_with('['));
            !starts_with_bracket || !is_within(reveal_span)
        });
        links.append(&mut self.link_text);
        inline.append(&mut self.inline);
        self.link_text = links;
        self.inline = inline;
    }

    /// Renders an Obsidian embed as a block widget when it is the only
    /// content on its line. With text beside it a picture is drawn under the
    /// line, and a note stays raw.
    ///
    /// A target that names an image (`![[photo.png]]`, with Obsidian's
    /// `![[photo.png|640]]` width syntax) becomes an image block, resolved
    /// like a regular markdown image destination — relative to the buffer's
    /// directory. One that names a PDF (`![[sheet.pdf#page=3]]`) shows that
    /// page, and one that names a web page (`![[figure.html]]`) its diagram.
    /// Anything else is a note transclusion (`![[Some Note]]`,
    /// `![[Some Note#Part]]`), whose target is a note name resolved against
    /// the whole project rather than a path.
    pub(super) fn embed_block(
        &mut self,
        embed_start: usize,
        embed_end: usize,
        inner: &str,
        replaced: &mut Vec<Range<usize>>,
    ) {
        let row = self
            .snapshot
            .offset_to_point(MultiBufferOffset(embed_start))
            .row;
        let is_alone = self.range_is_alone_on_its_lines(embed_start..embed_end);
        let (target, words) = inner.split_once('|').unwrap_or((inner, ""));
        let target = target.trim();
        if let Some((kind, height)) = line_pictures::embedded_picture(target, words) {
            if is_alone {
                self.push_block_rows(row, row, height, kind);
            } else {
                // The grammar takes the inner brackets for a link of their own.
                replaced.push(embed_start..embed_end);
                self.picture_in_line(embed_start..embed_end, kind, height);
            }
            return;
        }
        if !is_alone {
            return;
        }

        let (target, section) = match target.split_once('#') {
            Some((target, section)) => (target.trim(), Some(section.trim().to_string())),
            None => (target, None),
        };
        // `![[#Heading]]` embeds a section of the note itself.
        let names_nothing = section.as_ref().is_none_or(String::is_empty);
        if target.is_empty() && (names_nothing || !inner.starts_with('#')) {
            return;
        }
        self.push_block_rows(
            row,
            row,
            6,
            BlockRenderKind::Embed {
                target: target.to_string(),
                section,
            },
        );
    }

    /// Conceal pandoc-style citations: `[@key]`, `[-@key]`, and citation
    /// groups like `[see @doe2020, p. 3; also @roe2021]`. The markdown
    /// grammar has no citation nodes (it parses `[@key]` as a shortcut
    /// link), so like wikilinks this scans the prose regions directly,
    /// skipping code spans. Brackets that are really links (`[@key](url)`,
    /// `[@key][label]`) are left to the link machinery, and brackets with no
    /// valid `@key` are left raw.
    pub(super) fn scan_citations(&mut self) {
        let regions = std::mem::take(&mut self.prose_regions);
        for region in &regions {
            let Some(region_text) = self.text.get(region.clone()) else {
                continue;
            };
            let mut search_from = 0;
            // Every `[...]` span seen, kept or not, so the bare pass below
            // never claims a key inside a bracket construct (a rejected
            // group, a link label, a wikilink).
            let mut bracket_spans: Vec<Range<usize>> = Vec::new();
            while let Some(open_offset) = region_text[search_from..].find('[') {
                let open = search_from + open_offset;
                search_from = open + 1;
                let Some(close_offset) = region_text[open + 1..].find(']') else {
                    break;
                };
                let close = open + 1 + close_offset;
                bracket_spans.push(open..close + 1);
                let inner = &region_text[open + 1..close];
                if inner.is_empty() || inner.contains('\n') || inner.contains('[') {
                    continue;
                }
                // A preceding `[`, `!`, or `]` makes this bracket part of a
                // wikilink, image, or reference link's label instead.
                if matches!(
                    region_text[..open].chars().last(),
                    Some('[') | Some('!') | Some(']')
                ) {
                    continue;
                }
                // `[...](url)` and `[...][label]` are links, not citations.
                if matches!(
                    region_text[close + 1..].chars().next(),
                    Some('(') | Some('[')
                ) {
                    continue;
                }
                let keys = citation_keys(inner);
                if keys.is_empty() {
                    continue;
                }
                // `[@fig-a; @fig-b]` and the rare mix with a real citation
                // are left as written rather than half-rendered.
                if self.quarto
                    && keys
                        .iter()
                        .any(|key| is_quarto_cross_reference(&inner[key.start + 1..key.end]))
                {
                    continue;
                }
                let start = region.start + open;
                let end = region.start + close + 1;
                if self.overlaps_code(start..end) {
                    continue;
                }

                let reveal = start..end;
                self.hide(start..start + 1, reveal.clone());
                self.hide(end - 1..end, reveal);
                self.citation_groups.push(self.anchor_range(start..end));
                for key in keys {
                    let range = self.anchor_range(start + 1 + key.start..start + 1 + key.end);
                    self.citations.push(range);
                }
                search_from = close + 1;
            }

            // Pandoc also allows in-text citations with no brackets
            // (`@hayashi2003 argues`), which is what accepting a bare `@`
            // completion produces. `citation_keys`'s boundary rules already
            // reject an email's or URL's infix `@`.
            for key in citation_keys(region_text) {
                if self.quarto && is_quarto_cross_reference(&region_text[key.start + 1..key.end]) {
                    continue;
                }
                if bracket_spans
                    .iter()
                    .any(|span| span.start < key.end && key.start < span.end)
                {
                    continue;
                }
                let start = region.start + key.start;
                let end = region.start + key.end;
                if self.overlaps_code(start..end) {
                    continue;
                }
                self.bare_citations.push(self.anchor_range(start..end));
            }
        }
        self.prose_regions = regions;
    }

    /// Conceal footnote references (`[^label]`), rendering each as a raised
    /// chip carrying the label. The markdown grammar has no footnote nodes, so
    /// like wikilinks this scans the prose regions directly, skipping code
    /// spans.
    ///
    /// A definition (`[^label]: text` at the start of a line) is not a
    /// reference: concealing its marker would leave a bare paragraph with no
    /// sign of which footnote it defines, so it recedes like a link reference
    /// definition instead of disappearing.
    pub(super) fn scan_footnotes(&mut self) {
        let regions = std::mem::take(&mut self.prose_regions);
        for region in &regions {
            let Some(region_text) = self.text.get(region.clone()) else {
                continue;
            };
            let mut search_from = 0;
            while let Some(open_offset) = region_text[search_from..].find("[^") {
                let open = search_from + open_offset;
                search_from = open + 2;
                let Some(close_offset) = region_text[open + 2..].find(']') else {
                    break;
                };
                let close = open + 2 + close_offset;
                let label = &region_text[open + 2..close];
                if label.is_empty() || label.contains(char::is_whitespace) || label.contains('[') {
                    continue;
                }
                let start = region.start + open;
                let end = region.start + close + 1;
                if self.overlaps_code(start..end) {
                    continue;
                }
                search_from = close + 1;

                let line_start = self.text[..start].rfind('\n').map_or(0, |index| index + 1);
                let is_definition = self.text[line_start..start]
                    .chars()
                    .all(char::is_whitespace)
                    && self.text[end..].starts_with(':');
                if is_definition {
                    // A kept answer is named for the file. A page says its short name here too.
                    if label.starts_with("sz-ask-") {
                        let range = self.anchor_range(start..end);
                        self.inline.push(InlineMarker {
                            range,
                            kind: InlineKind::Footnote {
                                label: SharedString::from(label.to_string()),
                                is_definition: true,
                            },
                        });
                    }
                    let range = self.anchor_range(start..end + 1);
                    self.definition_ranges.push(range);
                    continue;
                }

                let range = self.anchor_range(start..end);
                self.inline.push(InlineMarker {
                    range,
                    kind: InlineKind::Footnote {
                        label: SharedString::from(label.to_string()),
                        is_definition: false,
                    },
                });
            }
        }
        self.prose_regions = regions;
    }

    /// Conceal Obsidian's `==highlight==` marks, leaving the body painted with
    /// a highlighter background. The markdown grammar has no highlight node,
    /// so like wikilinks this scans the prose regions directly, skipping code
    /// spans.
    pub(super) fn scan_highlights(&mut self) {
        if !self.text.contains("==") {
            return;
        }
        // A highlight may contain a formula. Only the equal signs inside
        // it are unavailable as delimiters, not the words on either side.
        order_spans(&mut self.literal_regions);
        let regions = std::mem::take(&mut self.prose_regions);
        for region in &regions {
            let Some(region_text) = self.text.get(region.clone()) else {
                continue;
            };
            let signs: Vec<_> = region_text
                .match_indices("==")
                .filter_map(|(offset, _)| {
                    let start = region.start + offset;
                    let index = self
                        .literal_regions
                        .partition_point(|range| range.end <= start);
                    self.literal_regions
                        .get(index)
                        .is_none_or(|range| range.start >= start + 2)
                        .then_some(offset)
                        .filter(|_| {
                            matches!(
                                self.bracket_math_overlap(start..start + 2),
                                BracketMathOverlap::Clear
                            )
                        })
                })
                .collect();
            let mut signs = signs.into_iter().peekable();
            while let (Some(open), Some(&close)) = (signs.next(), signs.peek()) {
                let inner = &region_text[open + 2..close];
                // Delimiters bind tightly, as emphasis does: without this,
                // prose comparing two values ("a == b == c") reads as a mark.
                if inner.is_empty()
                    || inner.contains('\n')
                    || inner.starts_with(char::is_whitespace)
                    || inner.ends_with(char::is_whitespace)
                {
                    continue;
                }
                let start = region.start + open;
                let end = region.start + close + 2;
                // A whole formula in it is marked with the words around it.
                let first = self.code_spans.partition_point(|span| span.end <= start);
                let holds_code = self.code_spans[first..]
                    .iter()
                    .take_while(|span| span.start < end)
                    .any(|span| {
                        !self
                            .bracket_math
                            .binary_search_by_key(&span.start, |math| math.start)
                            .is_ok_and(|index| self.bracket_math[index] == *span)
                    });
                if holds_code {
                    continue;
                }
                signs.next();

                let reveal = start..end;
                self.hide(start..start + 2, reveal.clone());
                self.hide(end - 2..end, reveal);
                let range = self.anchor_range(start + 2..end - 2);
                self.highlights.push(range);
            }
        }
        self.prose_regions = regions;
    }

    /// Style Obsidian tags (`#tag`, `#area/topic`) as chips. A tag is the one
    /// inline construct with no syntax to hide — the `#` is part of its name —
    /// so it is only highlighted.
    ///
    /// A heading can never be mistaken for a tag: `walk_block_layer` claims
    /// `atx_heading` without descending into it, so a heading's text never
    /// becomes a prose region in the first place.
    /// Quarto's fenced-div callouts. The grammar has no fenced divs and reads
    /// the fences as paragraph text, so the callout's block claims their
    /// rows itself; as the outermost block it absorbs whatever the grammar
    /// found inside, the way an Obsidian callout absorbs its quote.
    pub(super) fn scan_quarto_callouts(&mut self) {
        let source = self.text;
        let lines: Vec<&str> = source.split('\n').collect();
        let mut first_row = 0;
        if lines.first().map(|line| line.trim_end()) == Some("---")
            && let Some(end) = lines
                .iter()
                .skip(1)
                .position(|line| matches!(line.trim_end(), "---" | "..."))
        {
            first_row = end + 2;
        }
        let mut code_fence: Option<(char, usize)> = None;
        let mut open_divs: Vec<(usize, Option<QuartoCallout>)> = Vec::new();
        for (row, line) in lines.iter().enumerate().skip(first_row) {
            let trimmed = line.trim_start();
            let fence_run = |fence: char| trimmed.len() - trimmed.trim_start_matches(fence).len();
            if let Some((fence, length)) = code_fence {
                let run = fence_run(fence);
                if run >= length && trimmed[run..].trim().is_empty() {
                    code_fence = None;
                }
                continue;
            }
            if let Some(fence) = trimmed
                .chars()
                .next()
                .filter(|first| matches!(first, '`' | '~'))
                && fence_run(fence) >= 3
            {
                code_fence = Some((fence, fence_run(fence)));
                continue;
            }
            if is_quarto_div_closer(line) {
                if let Some((open_row, Some(callout))) = open_divs.pop() {
                    let body = lines.get(open_row + 1..row).unwrap_or_default();
                    self.push_quarto_callout(open_row, row, callout, body);
                }
                continue;
            }
            if let Some(div) = parse_quarto_div_opener(line) {
                open_divs.push((row, div));
            }
        }
    }

    pub(super) fn push_quarto_callout(
        &mut self,
        open_row: usize,
        close_row: usize,
        callout: QuartoCallout,
        body: &[&str],
    ) {
        let (title, title_from_heading) = match callout.title {
            Some(title) => (title, false),
            None => match quarto_heading_title(body.iter().copied()) {
                Some(title) => (title, true),
                None => {
                    let mut name = callout.name.chars();
                    let title = name
                        .next()
                        .map(|first| first.to_uppercase().chain(name).collect())
                        .unwrap_or_default();
                    (title, false)
                }
            },
        };
        let (Ok(open_row), Ok(close_row)) = (u32::try_from(open_row), u32::try_from(close_row))
        else {
            return;
        };
        self.push_block_rows(
            open_row,
            close_row,
            close_row - open_row + 1,
            BlockRenderKind::Callout {
                kind: callout.kind,
                title,
                collapse: callout.collapse,
                syntax: CalloutSyntax::QuartoDiv { title_from_heading },
            },
        );
    }

    /// Hides Quarto's attribute blocks (`{#sec-intro}`), each revealed when
    /// the selection touches it, like the other syntax live preview hides.
    pub(super) fn scan_quarto_attributes(&mut self) {
        let source = self.text;
        let regions: Vec<Range<usize>> = self
            .prose_regions
            .iter()
            .chain(&self.heading_regions)
            .cloned()
            .collect();
        for region in regions {
            let Some(text) = source.get(region.clone()) else {
                continue;
            };
            for span in quarto_attribute_spans(text) {
                let range = region.start + span.start..region.start + span.end;
                if self.overlaps_code(range.clone()) {
                    continue;
                }
                self.hide(range.clone(), range);
            }
        }
    }

    pub(super) fn scan_tags(&mut self) {
        let regions = std::mem::take(&mut self.prose_regions);
        for region in &regions {
            let Some(region_text) = self.text.get(region.clone()) else {
                continue;
            };
            for (hash, _) in region_text.match_indices('#') {
                // A tag has to open a word. This is what keeps a URL fragment
                // (`example.com/#top`) and a wikilink's heading target
                // (`[[Note#section]]`) from reading as tags.
                let opens_word = match region_text[..hash].chars().last() {
                    None => true,
                    Some(character) => character.is_whitespace(),
                };
                if !opens_word {
                    continue;
                }
                let body: String = region_text[hash + 1..]
                    .chars()
                    .take_while(|character| {
                        character.is_alphanumeric() || matches!(character, '_' | '-' | '/')
                    })
                    .collect();
                // Trailing separators belong to the prose, not the tag.
                let body = body.trim_end_matches(['-', '/']);
                // `#1` is an issue reference or a heading level; Obsidian
                // likewise requires at least one non-numeric character.
                if body.is_empty() || body.chars().all(|character| character.is_numeric()) {
                    continue;
                }
                let start = region.start + hash;
                let end = start + 1 + body.len();
                if self.overlaps_code(start..end) {
                    continue;
                }
                let range = self.anchor_range(start..end);
                self.tags.push(range);
            }
        }
        self.prose_regions = regions;
    }

    /// Whether this single-line node is the only content on its line.
    pub(super) fn is_alone_on_line(&self, node: tree_sitter::Node) -> bool {
        node.start_position().row == node.end_position().row
            && self.node_is_alone_on_its_lines(node)
    }

    pub(super) fn image_alt(&self, image_node: tree_sitter::Node) -> Option<&str> {
        let description = (0..image_node.child_count())
            .filter_map(|index| image_node.child(index))
            .find(|child| child.kind() == "image_description")?;
        self.text.get(description.byte_range())
    }

    /// A link's destination as written, or `None` for a link without one
    /// (`[text]()`).
    pub(super) fn link_node_destination(&self, link_node: tree_sitter::Node) -> Option<String> {
        let destination = (0..link_node.child_count())
            .filter_map(|index| link_node.child(index))
            .find(|child| child.kind() == "link_destination")?;
        self.text
            .get(destination.byte_range())
            .map(str::trim)
            .filter(|destination| !destination.is_empty())
            .map(|destination| destination.to_string())
    }

    pub(super) fn image_destination(&self, image_node: tree_sitter::Node) -> Option<String> {
        let destination = (0..image_node.child_count())
            .filter_map(|index| image_node.child(index))
            .find(|child| child.kind() == "link_destination")?;
        self.text
            .get(destination.byte_range())
            .map(|text| text.to_string())
    }

    pub(super) fn image_kind(&self, image_node: tree_sitter::Node) -> BlockRenderKind {
        let brackets = self.image_alt(image_node).unwrap_or_default();
        let alt = brackets
            .split_once('|')
            .map_or(brackets, |(description, _)| description);
        BlockRenderKind::Image {
            wish: frames_page::PageWish::of_image(brackets),
            destination: self.image_destination(image_node),
            alt: alt.to_string(),
        }
    }

    /// Renders an image as a block widget: in place of its line when it is the
    /// only content on it, else under the line. Returns false for one that
    /// nothing gives an address for, or that goes on in the next line.
    pub(super) fn image_block(&mut self, node: tree_sitter::Node) -> bool {
        let is_alone = self.is_alone_on_line(node);
        let kind = self.image_kind(node);
        let (destination, wish) = match &kind {
            BlockRenderKind::Image {
                destination, wish, ..
            } => (destination.as_deref(), *wish),
            _ => (None, frames_page::PageWish::default()),
        };
        let row = node.start_position().row;
        if !is_alone
            && (row != node.end_position().row
                || destination.is_none() && !self.has_address(node.byte_range()))
        {
            return false;
        }
        let page = destination.and_then(|address| frames_page::PageLine::embed(address, wish));
        let (kind, height) = match page {
            Some(page) => (BlockRenderKind::SliderPage(page), 1),
            None => (kind, 8),
        };
        if is_alone {
            self.push_block_rows(row as u32, row as u32, height, kind);
        } else {
            self.picture_in_line(node.byte_range(), kind, height);
        }
        true
    }
}

/// A long LaTeX source can draw as a single short equation. Reserving all
/// its lines in a body editor can make each shrinking callout expose another
/// one and exhaust the editor's prepaint passes. Tall formulas grow on measure.
pub(super) const DISPLAY_MATH_ROWS: u32 = 2;

pub(super) fn push_children<'a>(
    node: tree_sitter::Node<'a>,
    stack: &mut Vec<tree_sitter::Node<'a>>,
) {
    for index in (0..node.child_count()).rev() {
        if let Some(child) = node.child(index) {
            stack.push(child);
        }
    }
}

pub(super) fn heading_level(node: tree_sitter::Node) -> u32 {
    for index in 0..node.child_count() {
        if let Some(child) = node.child(index) {
            match child.kind() {
                "atx_h1_marker" => return 1,
                "atx_h2_marker" => return 2,
                "atx_h3_marker" => return 3,
                "atx_h4_marker" => return 4,
                "atx_h5_marker" => return 5,
                "atx_h6_marker" => return 6,
                _ => {}
            }
        }
    }
    6
}
