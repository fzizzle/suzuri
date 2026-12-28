//! What emphasis can go around in a note, and what already has it.

use std::ops::Range;

use pulldown_cmark::{CodeBlockKind, Event, LinkType, Options, Parser, Tag, TagEnd};

use super::Emphasis;

const OPTIONS: Options = Options::ENABLE_MATH
    .union(Options::ENABLE_TABLES)
    .union(Options::ENABLE_FOOTNOTES)
    .union(Options::ENABLE_STRIKETHROUGH)
    .union(Options::ENABLE_TASKLISTS);

/// Something in a paragraph that marks can stand around.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Solid {
    Text(Range<usize>),
    /// Inline code or a link without a text of its own: whole or not at all.
    Piece(Range<usize>),
    /// A formula, an HTML tag or a footnote mark. Emphasis runs over these,
    /// but does nothing for one on its own.
    Plain(Range<usize>),
}

impl Solid {
    pub(super) fn range(&self) -> &Range<usize> {
        match self {
            Solid::Text(range) | Solid::Piece(range) | Solid::Plain(range) => range,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SpanKind {
    Emphasis(Emphasis),
    Strikethrough,
    Link,
}

/// Emphasis or a link: `outer` with its marks, `inner` without.
#[derive(Clone, Debug)]
struct Span {
    kind: SpanKind,
    outer: Range<usize>,
    inner: Range<usize>,
}

#[derive(Debug, Default)]
pub(super) struct Page {
    /// The content of each paragraph, heading, list item or table cell, split
    /// where something stands that has to keep its line to itself.
    runs: Vec<Vec<Solid>>,
    spans: Vec<Span>,
    /// Code blocks, properties, HTML and what else is not prose.
    literal: Vec<Literal>,
    tables: Vec<Range<usize>>,
    cells: Vec<Range<usize>>,
}

#[derive(Clone, Debug)]
struct Literal {
    range: Range<usize>,
    /// Text typed at its end still belongs to it.
    is_open: bool,
}

/// What only this editor and Obsidian read, so the parser must not look in.
#[derive(Clone, Debug)]
struct Construct {
    range: Range<usize>,
    kind: ConstructKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConstructKind {
    /// A formula or embed that is drawn only while alone on its lines, or the
    /// `[!note]` of a callout.
    Alone,
    Formula,
    Wikilink,
}

impl Page {
    pub(super) fn read(text: &str) -> Self {
        let properties = suzuri_note_text::properties(text);
        let blanked = suzuri_note_text::blank_properties(text);
        let mut code: Vec<Range<usize>> = Parser::new_ext(&blanked, OPTIONS)
            .into_offset_iter()
            .filter(|(event, _)| {
                matches!(
                    event,
                    Event::Code(_) | Event::Start(Tag::CodeBlock(_) | Tag::HtmlBlock)
                )
            })
            .map(|(_, range)| range)
            .collect();
        if let Some(range) = &properties {
            code.insert(0, 0..range.end);
        }
        let (constructs, callout_titles) = constructs(&blanked, &code);
        let mut source = blanked.into_owned();
        for construct in &constructs {
            mask(&mut source, &construct.range);
        }
        // A price is no formula, but the parser takes `$1 or $2` for one, and
        // with it any emphasis in between.
        loop {
            let prices: Vec<usize> = Parser::new_ext(&source, OPTIONS)
                .into_offset_iter()
                .filter(|(event, range)| {
                    matches!(event, Event::InlineMath(_))
                        && source[range.end..].starts_with(|next: char| next.is_ascii_digit())
                })
                .map(|(_, range)| range.start)
                .collect();
            if prices.is_empty() {
                break;
            }
            for price in prices {
                source.replace_range(price..price + 1, ",");
            }
        }
        Self::from_events(&source, &constructs, &callout_titles, properties)
    }

    fn from_events(
        source: &str,
        constructs: &[Construct],
        callout_titles: &[usize],
        properties: Option<Range<usize>>,
    ) -> Self {
        let mut literal: Vec<Literal> = constructs
            .iter()
            .filter(|construct| construct.kind == ConstructKind::Alone)
            .map(|construct| Literal {
                range: construct.range.clone(),
                is_open: true,
            })
            .collect();
        if let Some(range) = properties {
            literal.push(Literal {
                range: 0..range.end,
                is_open: false,
            });
        }
        let mut page = Page {
            literal,
            ..Page::default()
        };
        let mut in_literal_block = false;
        let mut skipped_until = 0;
        let mut links: Vec<usize> = Vec::new();
        for (event, range) in Parser::new_ext(source, OPTIONS).into_offset_iter() {
            if matches!(event, Event::End(TagEnd::CodeBlock | TagEnd::HtmlBlock)) {
                in_literal_block = false;
                continue;
            }
            if in_literal_block || range.end <= skipped_until {
                continue;
            }
            match event {
                Event::Start(Tag::Strong) => {
                    page.push_span(SpanKind::Emphasis(Emphasis::Bold), range, 2)
                }
                Event::Start(Tag::Emphasis) => {
                    page.push_span(SpanKind::Emphasis(Emphasis::Italic), range, 1)
                }
                Event::Start(Tag::Strikethrough) => {
                    let marks = if source[range.clone()].starts_with("~~") {
                        2
                    } else {
                        1
                    };
                    page.push_span(SpanKind::Strikethrough, range, marks)
                }
                Event::Start(Tag::Link {
                    link_type: LinkType::Inline | LinkType::Reference,
                    ..
                }) => {
                    links.push(page.spans.len());
                    let end = range.end;
                    page.spans.push(Span {
                        kind: SpanKind::Link,
                        outer: range,
                        inner: end..end,
                    });
                }
                Event::Start(Tag::Link { .. }) => {
                    skipped_until = range.end;
                    page.push_solid(Solid::Piece(range));
                }
                Event::End(TagEnd::Link) => {
                    links.pop();
                }
                Event::Start(Tag::Image { .. }) => {
                    skipped_until = range.end;
                    page.end_run();
                    page.literal.push(Literal {
                        range,
                        is_open: true,
                    });
                }
                Event::End(TagEnd::Strong | TagEnd::Emphasis | TagEnd::Strikethrough) => {}
                Event::Text(text) => {
                    page.push_text(source, &text, range, constructs);
                }
                Event::Code(_) => page.push_solid(Solid::Piece(range)),
                Event::InlineMath(_) | Event::InlineHtml(_) | Event::FootnoteReference(_) => {
                    page.push_solid(Solid::Plain(range))
                }
                Event::DisplayMath(_) => {
                    page.end_run();
                    page.literal.push(Literal {
                        range,
                        is_open: true,
                    });
                }
                Event::SoftBreak | Event::HardBreak => {
                    if callout_titles
                        .iter()
                        .any(|end| range.start <= *end && *end <= range.end)
                    {
                        page.end_run();
                    }
                }
                Event::TaskListMarker(_) => {}
                Event::Start(tag) => {
                    page.end_run();
                    match tag {
                        Tag::CodeBlock(kind) => {
                            in_literal_block = true;
                            page.literal.push(Literal {
                                is_open: matches!(kind, CodeBlockKind::Fenced(_))
                                    && !ends_with_fence(&source[range.clone()]),
                                range,
                            });
                        }
                        Tag::HtmlBlock => {
                            in_literal_block = true;
                            page.literal.push(Literal {
                                range,
                                is_open: false,
                            });
                        }
                        Tag::Table(_) => page.tables.push(range),
                        Tag::TableCell => page.cells.push(range),
                        _ => {}
                    }
                }
                Event::Rule | Event::End(_) => page.end_run(),
                Event::Html(_) => {}
            }
            // The label of a link is what its events cover.
            if let Some(solid) = page.runs.last().and_then(|run| run.last()) {
                let solid = solid.range().clone();
                for index in &links {
                    if let Some(link) = page.spans.get_mut(*index)
                        && link.outer.start <= solid.start
                        && solid.end <= link.outer.end
                    {
                        if link.inner.is_empty() {
                            link.inner = label_start(source, &link.outer, solid.start)..solid.end;
                        }
                        link.inner.end = label_end(source, &link.outer, solid.end);
                    }
                }
            }
        }
        page.end_run();
        page.runs.retain(|run| !run.is_empty());
        page
    }

    fn push_span(&mut self, kind: SpanKind, outer: Range<usize>, marks: usize) {
        let inner = outer.start + marks..outer.end.saturating_sub(marks);
        self.spans.push(Span { kind, outer, inner });
    }

    fn push_solid(&mut self, solid: Solid) {
        if let Some(run) = self.runs.last_mut() {
            run.push(solid);
        } else {
            self.runs.push(vec![solid]);
        }
    }

    fn end_run(&mut self) {
        if self.runs.last().is_none_or(|run| !run.is_empty()) {
            self.runs.push(Vec::new());
        }
    }

    fn push_text(
        &mut self,
        source: &str,
        text: &str,
        range: Range<usize>,
        constructs: &[Construct],
    ) {
        let mut start = range.start;
        // `\*` is the text `*`, whose backslash has to stay with it.
        if source[..start].ends_with('\\') {
            start -= 1;
        }
        let first = constructs.partition_point(|construct| construct.range.end <= start);
        for construct in constructs[first..]
            .iter()
            .take_while(|construct| construct.range.start < range.end)
        {
            self.push_plain_text(start..construct.range.start);
            let solid = match construct.kind {
                ConstructKind::Alone => None,
                ConstructKind::Formula => Some(Solid::Plain(construct.range.clone())),
                ConstructKind::Wikilink => Some(Solid::Piece(construct.range.clone())),
            };
            match solid {
                None => self.end_run(),
                Some(solid) => {
                    if self.runs.last().and_then(|run| run.last()) != Some(&solid) {
                        self.push_solid(solid);
                    }
                }
            }
            start = construct.range.end;
        }
        if start < range.end && source.get(range.clone()) != Some(text) {
            // `&amp;` is one character of text.
            self.push_solid(Solid::Piece(start..range.end));
        } else {
            self.push_plain_text(start..range.end);
        }
    }

    fn push_plain_text(&mut self, range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        if let Some(Solid::Text(last)) = self.runs.last_mut().and_then(|run| run.last_mut())
            && last.end == range.start
        {
            last.end = range.end;
            return;
        }
        self.push_solid(Solid::Text(range));
    }

    pub(super) fn solids(&self) -> impl Iterator<Item = &Solid> {
        self.runs.iter().flatten()
    }

    /// The text a selection covers, without the marks and spaces at its ends,
    /// in one range for each run it reaches.
    pub(super) fn text_in(&self, text: &str, selection: &Range<usize>) -> Vec<Range<usize>> {
        self.runs
            .iter()
            .filter_map(|run| {
                let mut covered: Option<Range<usize>> = None;
                let mut has_text = false;
                for solid in run {
                    let range = solid.range();
                    if range.end <= selection.start || selection.end <= range.start {
                        continue;
                    }
                    let range = if let Solid::Text(range) = solid {
                        let range = range.start.max(selection.start)..range.end.min(selection.end);
                        let shown = &text[range.clone()];
                        let shown_start = range.end - shown.trim_start().len();
                        let shown_end = range.start + shown.trim_end().len();
                        if shown_start >= shown_end {
                            continue;
                        }
                        shown_start..shown_end
                    } else {
                        range.clone()
                    };
                    has_text |= !matches!(solid, Solid::Plain(_));
                    covered = Some(match covered {
                        Some(covered) => covered.start..range.end,
                        None => range,
                    });
                }
                covered.filter(|_| has_text)
            })
            .collect()
    }

    pub(super) fn plain_text_at(&self, offset: usize) -> Option<Range<usize>> {
        self.solids().find_map(|solid| match solid {
            Solid::Text(range) if range.start <= offset && offset <= range.end => {
                Some(range.clone())
            }
            _ => None,
        })
    }

    pub(super) fn is_plain_text(&self, offset: usize) -> bool {
        self.plain_text_at(offset)
            .is_some_and(|range| offset < range.end)
    }

    pub(super) fn is_inside_solid(&self, offset: usize) -> bool {
        let is_inside = |range: &Range<usize>| range.start < offset && offset < range.end;
        self.solids()
            .any(|solid| !matches!(solid, Solid::Text(_)) && is_inside(solid.range()))
            || self.spans.iter().any(|span| {
                span.kind == SpanKind::Link
                    && is_inside(&span.outer)
                    && !(span.inner.start <= offset && offset <= span.inner.end)
            })
    }

    /// Whether `offset` is in or beside the marks of emphasis.
    pub(super) fn is_at_marks(&self, offset: usize) -> bool {
        self.spans.iter().any(|span| {
            span.kind != SpanKind::Link
                && ((span.outer.start..=span.inner.start).contains(&offset)
                    || (span.inner.end..=span.outer.end).contains(&offset))
        })
    }

    pub(super) fn cell_end(&self, offset: usize) -> Option<usize> {
        self.cells
            .iter()
            .find(|cell| cell.start <= offset && offset <= cell.end)
            .map(|cell| cell.end)
    }

    /// Whether what is typed at `offset` would not be read as Markdown.
    pub(super) fn is_literal(&self, text: &str, offset: usize) -> bool {
        self.literal.iter().any(|literal| {
            literal.range.start <= offset
                && (offset < literal.range.end
                    || offset == literal.range.end
                        && (literal.is_open || !text[..offset].ends_with('\n')))
        }) || self
            .tables
            .iter()
            .any(|table| table.start <= offset && offset < table.end)
            && self.cell_end(offset).is_none()
    }

    /// Where the next text, emphasis, link or literal starts from `offset` on.
    pub(super) fn next_content(&self, offset: usize) -> Option<usize> {
        self.solids()
            .map(|solid| solid.range().start)
            .chain(self.spans.iter().map(|span| span.outer.start))
            .chain(self.literal.iter().map(|literal| literal.range.start))
            .filter(|start| *start >= offset)
            .min()
    }

    /// The whole passage with this emphasis that `range` is in or, for a
    /// cursor, at the edge of.
    pub(super) fn passage_around(
        &self,
        range: &Range<usize>,
        emphasis: Emphasis,
    ) -> Option<Range<usize>> {
        self.passages(emphasis)
            .filter(|passage| passage.start <= range.start && range.end <= passage.end)
            .cloned()
            .min_by_key(|passage| (passage.start, usize::MAX - passage.end))
    }

    pub(super) fn is_passage(&self, range: &Range<usize>, emphasis: Emphasis) -> bool {
        self.passages(emphasis).any(|passage| passage == range)
    }

    fn passages(&self, emphasis: Emphasis) -> impl Iterator<Item = &Range<usize>> {
        self.spans
            .iter()
            .filter(move |span| span.kind == SpanKind::Emphasis(emphasis))
            .map(|span| &span.outer)
    }

    /// The marks of every passage within `range`, sorted.
    pub(super) fn marks_within(
        &self,
        range: &Range<usize>,
        emphasis: Emphasis,
    ) -> Vec<Range<usize>> {
        let mut marks: Vec<Range<usize>> = self
            .spans
            .iter()
            .filter(|span| {
                span.kind == SpanKind::Emphasis(emphasis)
                    && range.start <= span.outer.start
                    && span.outer.end <= range.end
            })
            .flat_map(|span| {
                [
                    span.outer.start..span.inner.start,
                    span.inner.end..span.outer.end,
                ]
            })
            .collect();
        marks.sort_by_key(|mark| mark.start);
        marks
    }

    /// Takes `offset` from the outer edge of emphasis to the text in it.
    pub(super) fn inside_marks(&self, mut offset: usize) -> usize {
        // Spans come outermost first, so one pass goes through all of them.
        for span in &self.spans {
            if span.kind == SpanKind::Link {
                continue;
            }
            if span.outer.start <= offset && offset < span.inner.start {
                offset = span.inner.start;
            } else if span.inner.end < offset && offset <= span.outer.end {
                offset = span.inner.end;
            }
        }
        offset
    }

    /// Extends `range` over every passage of the same emphasis it reaches or
    /// touches, and over anything it would otherwise cut in two.
    pub(super) fn grow(
        &self,
        text: &str,
        mut range: Range<usize>,
        emphasis: Emphasis,
    ) -> Range<usize> {
        let only_marks = |between: Range<usize>| {
            text.get(between)
                .is_some_and(|between| between.chars().all(|c| matches!(c, '*' | '_' | '~')))
        };
        loop {
            let before = range.clone();
            for span in &self.spans {
                let is_same = span.kind == SpanKind::Emphasis(emphasis);
                let is_apart = span.outer.end <= range.start || range.end <= span.outer.start;
                let is_inside = span.inner.start <= range.start && range.end <= span.inner.end;
                let joins = if is_apart {
                    is_same
                        && (only_marks(span.outer.end..range.start)
                            || only_marks(range.end..span.outer.start))
                } else {
                    is_same || !is_inside
                };
                if joins {
                    range = range.start.min(span.outer.start)..range.end.max(span.outer.end);
                }
            }
            if range == before {
                return range;
            }
        }
    }

    /// How many links and passages of other kinds there are.
    pub(super) fn others(&self, emphasis: Emphasis) -> usize {
        self.spans
            .iter()
            .filter(|span| span.kind != SpanKind::Emphasis(emphasis))
            .count()
    }
}

/// Where the label of the link starts: right after its `[`, so that marks at
/// the start of the label count as inside.
fn label_start(source: &str, link: &Range<usize>, content: usize) -> usize {
    source[link.start..content]
        .find('[')
        .map_or(content, |index| link.start + index + 1)
}

/// The same for the end, where marks can stand before the `]`.
fn label_end(source: &str, link: &Range<usize>, content: usize) -> usize {
    source[content..link.end]
        .find(']')
        .map_or(content, |index| content + index)
}

fn ends_with_fence(block: &str) -> bool {
    let block = block.trim_end();
    let last_line = block.rsplit('\n').next().unwrap_or_default();
    let last_line = last_line.trim_start_matches([' ', '\t', '>']);
    block.contains('\n') && (last_line.starts_with("```") || last_line.starts_with("~~~"))
}

/// Overwrites a construct with letters, so that nothing in it is read as a
/// mark, between two commas, which stand for its punctuation.
fn mask(source: &mut String, range: &Range<usize>) {
    let last = range.end - 1;
    let mut masked = String::with_capacity(range.len());
    let mut in_line_prefix = false;
    for (index, character) in source[range.clone()].char_indices() {
        let offset = range.start + index;
        if character == '\n' {
            in_line_prefix = true;
            masked.push(character);
            continue;
        }
        in_line_prefix &= matches!(character, ' ' | '\t' | '>');
        if in_line_prefix {
            masked.push(character);
        } else if offset == range.start || offset == last {
            masked.push(',');
        } else {
            masked.extend(std::iter::repeat_n('x', character.len_utf8()));
        }
    }
    source.replace_range(range.clone(), &masked);
}

/// Finds what the parser does not know, outside of `code`, and the ends of the
/// title lines of callouts.
fn constructs(text: &str, code: &[Range<usize>]) -> (Vec<Construct>, Vec<usize>) {
    let mut constructs = Vec::new();
    let mut callout_titles = Vec::new();
    let mut paragraph = 0..0;
    let mut line_end = 0;
    for line in text.split_inclusive('\n') {
        line_end += line.len();
        if line.trim_matches([' ', '\t', '>', '\r', '\n']).is_empty() {
            constructs_in(text, paragraph, code, &mut constructs, &mut callout_titles);
            paragraph = line_end..line_end;
        } else {
            paragraph.end = line_end;
        }
    }
    constructs_in(text, paragraph, code, &mut constructs, &mut callout_titles);
    (constructs, callout_titles)
}

fn constructs_in(
    text: &str,
    paragraph: Range<usize>,
    code: &[Range<usize>],
    constructs: &mut Vec<Construct>,
    callout_titles: &mut Vec<usize>,
) {
    let mut at = paragraph.start;
    while let Some(offset) = text[at..paragraph.end].find(['\\', '$', '[', '!']) {
        at += offset;
        let next_code = code.partition_point(|range| range.end <= at);
        if let Some(range) = code.get(next_code)
            && range.start <= at
        {
            at = range.end;
            if at >= paragraph.end {
                return;
            }
            continue;
        }
        let rest = &text[at..paragraph.end];
        let line_prefix = text[paragraph.start..at]
            .rsplit('\n')
            .next()
            .unwrap_or_default();
        let prefix = line_prefix.trim_start_matches([' ', '\t', '>']);
        let starts_formula = || {
            prefix.is_empty()
                || crate::list_item(prefix).is_some_and(|(len, _)| prefix[len..].trim().is_empty())
        };
        let line = rest.split('\n').next().unwrap_or_default();
        let found = if rest.starts_with("$$") && starts_formula() {
            closing(rest, "$$", None).map(|end| (end, ConstructKind::Alone))
        } else if rest.starts_with(r"\[") && starts_formula() {
            closing(rest, r"\]", Some(r"\[")).map(|end| (end, ConstructKind::Alone))
        } else if rest.starts_with(r"\(") {
            closing(rest, r"\)", Some(r"\(")).map(|end| (end, ConstructKind::Formula))
        } else if line.starts_with("![[") {
            line.find("]]").map(|end| (end + 2, ConstructKind::Alone))
        } else if line.starts_with("[[") {
            line.find("]]")
                .map(|end| (end + 2, ConstructKind::Wikilink))
        } else if prefix.is_empty() && line_prefix.contains('>') && line.starts_with("[!") {
            line.find(']').map(|end| {
                callout_titles.push(at + line.len());
                let folded = line[end + 1..].starts_with(['+', '-']);
                (end + 1 + usize::from(folded), ConstructKind::Alone)
            })
        } else {
            None
        };
        if let Some((length, kind)) = found {
            constructs.push(Construct {
                range: at..at + length,
                kind,
            });
            at += length;
        } else {
            let mut characters = rest.chars();
            let skipped = match characters.next() {
                Some('\\') => 1 + characters.next().map_or(0, char::len_utf8),
                Some('$') => rest.len() - rest.trim_start_matches('$').len(),
                _ => 1,
            };
            at += skipped;
        }
    }
}

/// Where the formula that `text` begins with ends. None when `opening` comes
/// again before that, as the first one was a stray escape then.
fn closing(text: &str, closing: &str, opening: Option<&str>) -> Option<usize> {
    let mut at = 2;
    loop {
        let rest = text.get(at..)?;
        let next = rest.find(['\\', '$'])?;
        let rest = &rest[next..];
        if rest.starts_with(closing) {
            let is_empty = text[2..at + next].trim().is_empty();
            return (!is_empty).then_some(at + next + closing.len());
        }
        if opening.is_some_and(|opening| rest.starts_with(opening)) {
            return None;
        }
        at += next
            + rest
                .chars()
                .take(if rest.starts_with('\\') { 2 } else { 1 })
                .map(char::len_utf8)
                .sum::<usize>();
    }
}
