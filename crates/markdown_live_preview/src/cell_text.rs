//! The text of a table cell, cut around its formulas. The `markdown` crate draws the text and does
//! not know formulas, so each piece of text has to stand by itself: where a formula is in a link,
//! in emphasis or in what is marked, the text on both sides of it carries that on.

use std::{borrow::Cow, ops::Range};

use gpui::{AnyElement, App, Hsla, SharedString, WeakEntity};
use pulldown_cmark::{Event, Options, Parser, Tag};
use theme::ActiveTheme as _;
use ui::prelude::*;

use crate::{
    callout_title::as_paragraph, formulas::at_editor_font_size, line_break,
    links::open_rendered_link, on_a_click, tables::cell_math_ranges,
};
use editor::Editor;

const OPEN_MARK: &str = "<mark>";
const CLOSE_MARK: &str = "</mark>";
/// What stays with the formula behind it, and with the one before it.
const OPENING: &str = "([{«“‘";
const CLOSING: &str = ")]},.;:!?»”’";

/// A run of a cell's text: Markdown, or a formula.
pub(crate) enum CellSegment<'a> {
    Text {
        text: Cow<'a, str>,
        space_before: bool,
        space_after: bool,
    },
    Math {
        source: &'a str,
        link: Option<SharedString>,
        marked: bool,
    },
    /// A `<br>`, where the cell has formulas: its pieces stand side by side.
    Break,
}

/// Behind what is marked with a highlighter.
pub(crate) fn mark_background(cx: &App) -> Hsla {
    cx.theme().status().warning.opacity(0.28)
}

/// Writes `==…==` as the HTML for the same, which the `markdown` crate knows. By the rules of
/// `scan_highlights`: the signs bind tightly, and those in code and in formulas are text.
pub(crate) fn marks_as_html(text: &str) -> Cow<'_, str> {
    if !text.contains("==") {
        return Cow::Borrowed(text);
    }
    let formulas = cell_math_ranges(text);
    // Only what is drawn as text counts, and not where a link leads.
    let signs = Parser::new(text)
        .into_offset_iter()
        .filter(|(event, _)| matches!(event, Event::Text(_)))
        .flat_map(|(_, range)| {
            let run = text.get(range.clone()).unwrap_or_default();
            run.match_indices("==")
                .map(|(at, _)| range.start + at)
                .collect::<Vec<_>>()
        })
        .filter(|at| !formulas.iter().any(|(construct, _)| construct.contains(at)))
        .filter(|at| {
            let word = text[..*at].rsplit(char::is_whitespace).next();
            !word.is_some_and(|word| word.contains("://"))
        })
        .collect::<Vec<_>>();

    let mut html = String::new();
    let mut copied = 0;
    let mut signs = signs.into_iter().peekable();
    while let Some(open) = signs.next() {
        let Some(&close) = signs.peek() else {
            break;
        };
        if open < copied {
            continue;
        }
        let inner = text.get(open + 2..close).unwrap_or_default();
        if inner.is_empty()
            || inner.starts_with(char::is_whitespace)
            || inner.ends_with(char::is_whitespace)
        {
            continue;
        }
        html.push_str(&text[copied..open]);
        html.extend([OPEN_MARK, inner, CLOSE_MARK]);
        copied = close + 2;
        signs.next();
    }
    if copied == 0 {
        return Cow::Borrowed(text);
    }
    html.push_str(&text[copied..]);
    Cow::Owned(html)
}

/// Splits a cell's text around its `$...$` and `\(...\)` formulas, with the
/// same delimiter rules as the editor's inline math. pulldown-cmark finds the
/// dollar ones, so a `$` inside a code span or escaped as `\$` stays text. A
/// cell is one line, so `\[...\]` there is never display math.
pub(crate) fn split_cell_math(text: &str) -> Vec<CellSegment<'_>> {
    let formulas = cell_math_ranges(text);
    if formulas.is_empty() {
        return vec![CellSegment::Text {
            text: Cow::Borrowed(text),
            space_before: false,
            space_after: false,
        }];
    }

    let spans = spans_around(text, formulas.iter().map(|(construct, _)| construct));
    let mut segments = Vec::new();
    let mut cursor = 0;
    for (construct, source) in formulas {
        push_text(&mut segments, text, cursor..construct.start, &spans);
        let around = || {
            spans.iter().filter(|span| {
                span.range.start <= construct.start && construct.end <= span.range.end
            })
        };
        if let Some(source) = text.get(source) {
            segments.push(CellSegment::Math {
                source,
                link: around().rev().find_map(|span| span.link.clone()),
                marked: around().any(|span| span.marked),
            });
        }
        cursor = construct.end;
    }
    push_text(&mut segments, text, cursor..text.len(), &spans);
    segments
}

/// A link, emphasis or a mark, and what is within its signs.
struct Span {
    range: Range<usize>,
    content: Range<usize>,
    link: Option<SharedString>,
    marked: bool,
}

/// What opens and closes in the text, the outer ones first.
fn spans_around<'a>(text: &str, formulas: impl Iterator<Item = &'a Range<usize>>) -> Vec<Span> {
    // A star or a line in a formula is not emphasis. Of the same length, so that places stay.
    let mut plain = text.to_string();
    for formula in formulas {
        plain.replace_range(formula.clone(), &"x".repeat(formula.len()));
    }
    let mut spans = Vec::new();
    let mut open: Vec<(Range<usize>, Option<Range<usize>>, Option<SharedString>)> = Vec::new();
    let mut open_mark: Option<(Range<usize>, usize)> = None;
    for (event, range) in Parser::new_ext(&plain, Options::ENABLE_STRIKETHROUGH).into_offset_iter()
    {
        if let Event::End(_) = event {
            if let Some((range, Some(content), link)) = open.pop() {
                spans.push(Span {
                    range,
                    content,
                    link,
                    marked: false,
                });
            }
            continue;
        }
        if let Some((_, content, _)) = open.last_mut() {
            let start = content
                .as_ref()
                .map_or(range.start, |content| content.start);
            *content = Some(start..range.end);
        }
        match event {
            Event::Start(tag) => {
                let link = match tag {
                    Tag::Link { dest_url, .. } => Some(SharedString::from(dest_url.to_string())),
                    _ => None,
                };
                open.push((range, None, link));
            }
            Event::InlineHtml(tag) if tag.as_ref() == OPEN_MARK => {
                open_mark = Some((range, open.len()));
            }
            Event::InlineHtml(tag) if tag.as_ref() == CLOSE_MARK => {
                if let Some((start, depth)) = open_mark.take()
                    && depth == open.len()
                {
                    spans.push(Span {
                        range: start.start..range.end,
                        content: start.end..range.start,
                        link: None,
                        marked: true,
                    });
                }
            }
            _ => {}
        }
    }
    // The paragraph itself has no signs.
    spans.retain(|span| span.range != span.content);
    spans.sort_by_key(|span| (span.range.start, std::cmp::Reverse(span.range.end)));
    spans
}

/// The text between two formulas, cut at its breaks.
fn push_text<'a>(
    segments: &mut Vec<CellSegment<'a>>,
    text: &'a str,
    range: Range<usize>,
    spans: &[Span],
) {
    let mut from = range.start;
    let between = text.get(range.clone()).unwrap_or_default();
    for mark in line_break::marks_in(between) {
        push_run(segments, text, from..range.start + mark.start, spans);
        // A break takes the space beside it.
        if let Some(CellSegment::Text { space_after, .. }) = segments.last_mut() {
            *space_after = false;
        }
        segments.push(CellSegment::Break);
        from = range.start + mark.end;
    }
    push_run(segments, text, from..range.end, spans);
}

/// The text of a cell as one line of words, except a tag of HTML that stands alone, such as a
/// `<br>` or a picture, which is drawn as what it is.
pub(crate) fn as_cell_text(text: &str) -> Cow<'_, str> {
    match Parser::new(text).next() {
        None | Some(Event::Start(Tag::HtmlBlock)) if !text.trim_start().starts_with('[') => {
            Cow::Borrowed(text)
        }
        _ => as_paragraph(text),
    }
}

/// Whether nothing but brackets and signs is in `text`, which stay with the formula they touch.
pub(crate) fn is_only_signs(text: &str) -> bool {
    text.chars()
        .all(|sign| OPENING.contains(sign) || CLOSING.contains(sign))
}

/// A run of text, with the signs that touch a formula at either end apart from the words, so that
/// a line can break between the two.
fn push_run<'a>(
    segments: &mut Vec<CellSegment<'a>>,
    text: &'a str,
    range: Range<usize>,
    spans: &[Span],
) {
    let (mut start, end) = (range.start, range.end);
    let run = text.get(range).unwrap_or_default();
    // Words that begin with a sign could begin a list.
    if matches!(segments.last(), Some(CellSegment::Math { .. }))
        && let Some((signs, words)) = run.split_once(char::is_whitespace)
        && !signs.is_empty()
        && signs.chars().all(|sign| CLOSING.contains(sign))
        && words.starts_with(char::is_alphabetic)
    {
        let cut = start + run.len() - words.len();
        push_piece(segments, text, start..cut, spans);
        start = cut;
    }
    let run = text.get(start..end).unwrap_or_default();
    if end < text.len()
        && let Some((words, signs)) = run.rsplit_once(char::is_whitespace)
        && !signs.is_empty()
        && signs.chars().all(|sign| OPENING.contains(sign))
        && !words.trim().is_empty()
    {
        let cut = end - signs.len();
        push_piece(segments, text, start..cut, spans);
        start = cut;
    }
    push_piece(segments, text, start..end, spans);
}

fn push_piece<'a>(
    segments: &mut Vec<CellSegment<'a>>,
    text: &'a str,
    range: Range<usize>,
    spans: &[Span],
) {
    let Range { mut start, mut end } = range;
    let is_blank = |range: Range<usize>| {
        text.get(range)
            .is_some_and(|between| between.trim().is_empty())
    };
    // Signs with nothing left between them and the formula say nothing.
    for span in spans.iter().rev() {
        if span.content.start <= start && start <= span.content.end {
            if is_blank(start..span.content.end) && span.range.end <= end {
                start = span.range.end;
            }
        }
        if span.content.start <= end
            && end <= span.content.end
            && start <= span.range.start
            && is_blank(span.content.start..end)
        {
            end = span.range.start;
        }
    }
    let run = text.get(start..end).unwrap_or_default();
    let trimmed = run.trim();
    if trimmed.is_empty() {
        return;
    }
    let first = start + run.len() - run.trim_start().len();
    let last = first + trimmed.len();
    let is_cut_at = |span: &&Span, at: usize| span.range.start < at && at < span.range.end;
    let before = spans
        .iter()
        .filter(|span| is_cut_at(span, first))
        .filter_map(|span| text.get(span.range.start..span.content.start));
    let after = spans
        .iter()
        .rev()
        .filter(|span| is_cut_at(span, last))
        .filter_map(|span| text.get(span.content.end..span.range.end));
    let whole = before.chain([trimmed]).chain(after).collect::<Vec<_>>();
    let is_after_break = matches!(segments.last(), Some(CellSegment::Break));
    segments.push(CellSegment::Text {
        text: match whole.as_slice() {
            [_] => Cow::Borrowed(trimmed),
            _ => Cow::Owned(whole.concat()),
        },
        space_before: !is_after_break && run.starts_with(char::is_whitespace),
        space_after: run.ends_with(char::is_whitespace),
    });
}

/// A drawn formula with what the text around it is: a link, or marked.
pub(crate) fn formula_in_text(
    formula: AnyElement,
    id: SharedString,
    link: Option<SharedString>,
    marked: bool,
    editor: &WeakEntity<Editor>,
) -> AnyElement {
    if link.is_none() && !marked {
        return formula;
    }
    let editor = editor.clone();
    at_editor_font_size(move |_, cx| {
        div()
            .id(SharedString::from(format!("{id}-around")))
            .flex_none()
            .when(marked, |this| this.bg(mark_background(cx)))
            .when_some(link, |this, url| {
                this.debug_selector(move || format!("{id}-link"))
                    .cursor_pointer()
                    .border_b_1()
                    .border_color(cx.theme().colors().text_accent.opacity(0.5))
                    // The cell would open for writing.
                    .on_mouse_down(gpui::MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_click(on_a_click(move |_, window, cx| {
                        open_rendered_link(&editor, &url, None, window, cx);
                        cx.stop_propagation();
                    }))
            })
            .child(formula)
            .into_any_element()
    })
    .into_any_element()
}
