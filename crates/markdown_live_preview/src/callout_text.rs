//! The text of a callout: its kind, title and body, also in Quarto's way.

use crate::{
    markdown_block::indent_bytes,
    question_strip::{holds_answer, holds_hint, title_asks},
};
use gpui::{App, Hsla};
use pulldown_cmark::{Event, Parser, Tag};
use std::ops::Range;
use ui::prelude::*;

/// Obsidian's callout types, collapsed onto the handful of visual treatments
/// they actually have. Its full alias list maps many names onto one look —
/// `tip`, `hint`, and `important` are the same callout — so this models the
/// looks and resolves aliases into them.
///
/// An unrecognized type deliberately renders as `Note` rather than falling
/// back to a plain quote: a vault full of `[!recipe]` callouts should still
/// read as callouts.
/// How a callout is written, which decides how its body is cut out of its
/// source.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum CalloutSyntax {
    /// Obsidian's `> [!type] Title` block quote.
    Quote,
    /// Quarto's fenced div, `::: {.callout-type}` … `:::`. Quarto takes the
    /// title from a leading heading in the body when no `title=` is given,
    /// and that heading then leaves the body.
    QuartoDiv { title_from_heading: bool },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum CalloutKind {
    Note,
    Info,
    Abstract,
    Todo,
    Tip,
    Success,
    Question,
    Warning,
    Failure,
    Bug,
    Danger,
    Example,
    Quote,
}

impl CalloutKind {
    pub(super) fn from_name(name: &str) -> Self {
        match name.to_ascii_lowercase().as_str() {
            "abstract" | "summary" | "tldr" => Self::Abstract,
            "todo" => Self::Todo,
            "tip" | "hint" | "important" => Self::Tip,
            "success" | "check" | "done" => Self::Success,
            "question" | "help" | "faq" => Self::Question,
            "warning" | "caution" | "attention" => Self::Warning,
            "failure" | "fail" | "missing" => Self::Failure,
            "bug" => Self::Bug,
            "info" => Self::Info,
            "danger" | "error" => Self::Danger,
            "example" => Self::Example,
            "quote" | "cite" => Self::Quote,
            _ => Self::Note,
        }
    }

    /// Quarto's five callout types. They share names with Obsidian's but
    /// not looks: Quarto draws `important` red, where Obsidian treats it as
    /// a tip, and `caution` orange like a warning.
    fn from_quarto_name(name: &str) -> Self {
        match name.to_ascii_lowercase().as_str() {
            "important" => Self::Danger,
            "caution" => Self::Warning,
            other => Self::from_name(other),
        }
    }

    /// Whether the callout keeps its color and weight when folded, so that a
    /// warning is not passed over in a page of quiet titles.
    pub(super) fn is_alert(self) -> bool {
        matches!(
            self,
            Self::Warning | Self::Failure | Self::Bug | Self::Danger
        )
    }

    pub(super) fn title_color(self, collapsed: bool, cx: &App) -> Hsla {
        match self {
            Self::Warning => cx.theme().status().warning,
            Self::Failure | Self::Bug | Self::Danger => cx.theme().status().error,
            _ if collapsed => cx.theme().colors().text_muted,
            _ => cx.theme().colors().editor_foreground,
        }
    }

    /// Formula summaries are written as abstracts, and are set apart from the
    /// argument around them even at the top level.
    pub(super) fn has_side_line(self) -> bool {
        matches!(self, Self::Abstract)
    }

    /// What Obsidian titles an untitled callout: the type's own name.
    pub(super) fn default_title(self) -> &'static str {
        match self {
            Self::Note | Self::Info => "Note",
            Self::Abstract => "Abstract",
            Self::Todo => "Todo",
            Self::Tip => "Tip",
            Self::Success => "Success",
            Self::Question => "Question",
            Self::Warning => "Warning",
            Self::Failure | Self::Bug => "Failure",
            Self::Danger => "Danger",
            Self::Example => "Example",
            Self::Quote => "Quote",
        }
    }
}

/// Parses a callout's header line — `> [!type]`, `> [!type] Title`, with an
/// optional `+`/`-` collapse suffix on the type — into its kind, title, and
/// initial collapsed state. Returns `None` for an ordinary block quote, which
/// keeps rendering as one.
pub(super) fn parse_callout_header(line: &str) -> Option<(CalloutKind, String, Option<bool>)> {
    let (name, title, collapse) = callout_header(line)?;
    let kind = CalloutKind::from_name(name);
    let title = if title.is_empty() {
        kind.default_title()
    } else {
        title
    };
    Some((kind, title.to_string(), collapse))
}

/// The same as it is written.
fn callout_header(line: &str) -> Option<(&str, &str, Option<bool>)> {
    let rest = line.trim_start().strip_prefix('>')?.trim_start();
    let (name, after) = rest.strip_prefix("[!")?.split_once(']')?;
    // The fold character sits immediately after the `]`, so a title that
    // merely opens with a dash (`> [!note] - like this`) is left alone.
    let (collapse, title) = match after.strip_prefix('+') {
        Some(title) => (Some(false), title),
        None => match after.strip_prefix('-') {
            Some(title) => (Some(true), title),
            None => (None, after),
        },
    };
    let name = name.trim();
    // A type is one word. Without this, an ordinary quote that happens to
    // open with a bracketed aside would be claimed as a callout.
    if name.is_empty() || name.contains(char::is_whitespace) {
        return None;
    }
    Some((name, title.trim(), collapse))
}

/// A callout's body: the block quote's `>` prefixes stripped, and its header
/// line dropped, leaving markdown a widget can render. Lines with no `>` pass
/// through unchanged, which is what carries the reference definitions
/// `apply_decorations` appends past the quote's own text.
pub(super) fn callout_body(source: &str) -> String {
    source
        .lines()
        .skip(1)
        .map(|line| &line[callout_line_prefix_len(line)..])
        .collect::<Vec<_>>()
        .join("\n")
}

/// The rows under the titles of a text's callouts, in bytes of it, also of those inside others.
#[derive(Default)]
pub struct CalloutBodies {
    /// Of those that begin folded.
    pub folded: Vec<Range<usize>>,
    /// Of those with a hint or an answer.
    pub answers: Vec<Range<usize>>,
}

pub fn callout_bodies(text: &str) -> CalloutBodies {
    let mut bodies = CalloutBodies::default();
    for (event, range) in Parser::new(text).into_offset_iter() {
        let first = text[range.clone()].split_inclusive('\n').next();
        let first = first.unwrap_or_default();
        let body = range.start + first.len()..range.end;
        if matches!(event, Event::Start(Tag::BlockQuote(_)))
            && let Some((kind, title, collapse)) = callout_header(first)
            && !body.is_empty()
        {
            let is_folded = collapse == Some(true);
            // Who writes an open box under a question shows the answer.
            let is_asked_for = is_folded && title_asks(kind, title);
            if holds_answer(kind, title) || holds_hint(kind, title) || is_asked_for {
                bodies.answers.push(body.clone());
            }
            if is_folded {
                bodies.folded.push(body);
            }
        }
    }
    bodies
}

/// What is in one of `these` and in one of `those`.
pub fn in_both(these: &[Range<usize>], those: &[Range<usize>]) -> Vec<Range<usize>> {
    let both = these.iter().flat_map(|this| {
        those
            .iter()
            .map(|that| this.start.max(that.start)..this.end.min(that.end))
    });
    both.filter(|both| !both.is_empty()).collect()
}

/// Rows a callout showing only its title takes up.
const FOLDED_CALLOUT_ROWS: u32 = 1;

/// Rows an embed takes up besides its body: the title, and the padding, which
/// the editor rounds up to a row.
pub(super) const TITLED_BLOCK_ROWS: u32 = 2;

/// A callout of the writing view has no room beside its title and its body.
pub(super) const CALLOUT_TITLE_ROWS: u32 = 1;

/// The deepest chain of quotes, callouts and embeds drawn as boxes. Past it
/// the inner text stays as it is written.
pub(super) const MAX_BOX_DEPTH: usize = 6;

/// The rows a callout is drawn in, leaving out what is collapsed inside it
/// and counting a line that wraps once.
///
/// This errs on the low side. A block that shrinks when drawn can reveal
/// another, and the editor only allows a few such passes per frame, while one
/// that grows pushes the blocks below it away.
pub(super) fn callout_height_estimate(source: &str, syntax: CalloutSyntax, collapsed: bool) -> u32 {
    callout_height_estimate_at(source, syntax, collapsed, 0)
}

fn callout_height_estimate_at(
    source: &str,
    syntax: CalloutSyntax,
    collapsed: bool,
    depth: usize,
) -> u32 {
    if collapsed {
        return FOLDED_CALLOUT_ROWS;
    }
    let (body, quarto) = match syntax {
        CalloutSyntax::Quote => {
            // Every line of a quote has text, so a blank one ends it. What follows is
            // the note's link definitions, which draw nothing.
            let quote = source.split("\n\n").next().unwrap_or(source);
            (callout_body(quote), false)
        }
        CalloutSyntax::QuartoDiv { title_from_heading } => {
            (quarto_callout_body(source, title_from_heading).1, true)
        }
    };
    CALLOUT_TITLE_ROWS + body_height_estimate_at(&body, quarto, depth)
}

/// Count display math as one paragraph even when its terms start with
/// digits or operators that would otherwise each look like a list item.
/// This is only an estimate. A blank line ends an unmatched opener.
fn body_lines_for_height(body: &str) -> impl Iterator<Item = &str> {
    let mut closing = None;
    body.lines().filter(move |line| {
        let line = line.trim();
        if line.is_empty() {
            closing = None;
        } else if let Some(end) = closing {
            if line.ends_with(end) {
                closing = None;
            }
            return false;
        } else if line
            .strip_prefix("$$")
            .is_some_and(|rest| !rest.ends_with("$$"))
        {
            closing = Some("$$");
        } else if line.starts_with(r"\[") && !line.ends_with(r"\]") {
            closing = Some(r"\]");
        }
        true
    })
}

/// Whether `line` gives a paragraph another row. The end of a code block and
/// a link definition are not drawn.
fn adds_row(line: &str) -> bool {
    let is_definition = line.starts_with('[') && !line.starts_with("[^") && line.contains("]:");
    !is_definition && !line.starts_with("```") && !line.starts_with("~~~")
}

pub(super) fn body_height_estimate(body: &str, quarto: bool) -> u32 {
    body_height_estimate_at(body, quarto, 0)
}

fn body_height_estimate_at(body: &str, quarto: bool, depth: usize) -> u32 {
    let mut rows = 0u32;
    let mut in_paragraph = false;
    let mut lines = body_lines_for_height(body).peekable();
    let deeper = depth + 1 < MAX_BOX_DEPTH;
    while let Some(line) = lines.next() {
        if deeper && let Some((_, _, collapse)) = parse_callout_header(line) {
            let mut nested = line.to_string();
            while let Some(line) = lines.next_if(|line| !line.trim().is_empty()) {
                nested.push('\n');
                nested.push_str(line);
            }
            rows += callout_height_estimate_at(
                &nested,
                CalloutSyntax::Quote,
                collapse.unwrap_or(false),
                depth + 1,
            );
            in_paragraph = false;
            continue;
        }
        if deeper
            && quarto
            && let Some(Some(callout)) = parse_quarto_div_opener(line)
        {
            let mut open = 1usize;
            let mut nested = vec![line];
            for inner in lines.by_ref() {
                nested.push(inner);
                if is_quarto_div_closer(inner) {
                    open -= 1;
                    if open == 0 {
                        break;
                    }
                } else if parse_quarto_div_opener(inner).is_some() {
                    open += 1;
                }
            }
            let title_from_heading = callout.title.is_none()
                && nested
                    .get(1..nested.len().saturating_sub(1))
                    .is_some_and(|inner| quarto_heading_title(inner.iter().copied()).is_some());
            rows += callout_height_estimate_at(
                &nested.join("\n"),
                CalloutSyntax::QuartoDiv { title_from_heading },
                callout.collapse.unwrap_or(false),
                depth + 1,
            );
            in_paragraph = false;
            continue;
        }
        let line = line.trim_start();
        if !in_paragraph || adds_row(line) {
            rows += 1;
        }
        in_paragraph = !line.is_empty();
    }
    rows
}

/// The length of the quote marker that puts `line` in a callout: its
/// indentation, the `>`, and one space. Zero for a lazy continuation line.
fn callout_line_prefix_len(line: &str) -> usize {
    quote_line_prefix_len(line, 0)
}

/// Like [`callout_line_prefix_len`], also stripping up to `indent_columns` of
/// leading whitespace on a lazy continuation line inside a nested block quote.
pub(super) fn quote_line_prefix_len(line: &str, indent_columns: u32) -> usize {
    match line.trim_start().strip_prefix('>') {
        Some(rest) => line.len() - rest.strip_prefix(' ').unwrap_or(rest).len(),
        None => indent_bytes(line, indent_columns),
    }
}

/// A plain block quote's body and the row offset of its first non-blank line.
pub(super) fn plain_quote_body(source: &str, indent_columns: u32) -> (u32, String) {
    let lines: Vec<&str> = source
        .lines()
        .map(|line| {
            let prefix = quote_line_prefix_len(line, indent_columns);
            line.get(prefix..).unwrap_or_default()
        })
        .collect();
    let Some(start) = lines.iter().position(|line| !line.trim().is_empty()) else {
        return (0, String::new());
    };
    let end = lines
        .iter()
        .rposition(|line| !line.trim().is_empty())
        .map_or(start, |index| index + 1);
    (
        start as u32,
        lines.get(start..end).unwrap_or_default().join("\n"),
    )
}

/// Low-side row estimate for a plain block quote, collapsing blank runs and
/// nested collapsed callouts so a sequence of quotes settles within the
/// editor's prepaint budget.
pub(super) fn quote_height_estimate(source: &str, indent_columns: u32) -> u32 {
    quote_height_estimate_at(source, indent_columns, 0)
}

fn quote_height_estimate_at(source: &str, indent_columns: u32, depth: usize) -> u32 {
    let (_, body) = plain_quote_body(source, indent_columns);
    if body.trim().is_empty() {
        return 1;
    }
    let mut rows = 0u32;
    let mut in_paragraph = false;
    let mut in_blank_run = false;
    let mut lines = body_lines_for_height(&body).peekable();
    let deeper = depth + 1 < MAX_BOX_DEPTH;
    while let Some(line) = lines.next() {
        if deeper && let Some((_, _, collapse)) = parse_callout_header(line) {
            let mut nested = line.to_string();
            while let Some(line) = lines.next_if(|line| !line.trim().is_empty()) {
                nested.push('\n');
                nested.push_str(line);
            }
            rows += callout_height_estimate_at(
                &nested,
                CalloutSyntax::Quote,
                collapse.unwrap_or(false),
                depth + 1,
            );
            in_paragraph = false;
            in_blank_run = false;
            continue;
        }
        let line = line.trim_start();
        if line.is_empty() {
            if !in_blank_run {
                rows += 1;
                in_blank_run = true;
            }
            in_paragraph = false;
            continue;
        }
        in_blank_run = false;
        if !in_paragraph || adds_row(line) {
            rows += 1;
        }
        in_paragraph = true;
    }
    rows.max(1)
}

/// A Quarto callout's opening fence, read from its attributes.
#[derive(Debug, PartialEq)]
pub(super) struct QuartoCallout {
    pub(super) kind: CalloutKind,
    /// The `callout-` type as written, which is also its default title.
    pub(super) name: String,
    pub(super) title: Option<String>,
    pub(super) collapse: Option<bool>,
}

/// Reads a Pandoc fenced div's opening line: `::: {.callout-note
/// title="…"}`, or the bare-class shorthand `::: callout-note`. `None` when
/// the line opens no div; `Some(None)` for a div that is not a callout,
/// which still has to be tracked so its closing fence pairs correctly.
pub(super) fn parse_quarto_div_opener(line: &str) -> Option<Option<QuartoCallout>> {
    let line = line.trim_end();
    let colons = line.len() - line.trim_start_matches(':').len();
    if colons < 3 {
        return None;
    }
    let rest = line[colons..].trim().trim_end_matches(':').trim_end();
    if rest.is_empty() {
        return None;
    }
    let attributes = match rest
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
    {
        Some(inner) => quarto_attribute_tokens(inner),
        None if !rest.contains(char::is_whitespace) => vec![format!(".{rest}")],
        None => return None,
    };
    let mut name = None;
    let mut title = None;
    let mut collapse = None;
    for token in &attributes {
        if let Some(class) = token.strip_prefix('.') {
            if let Some(kind) = class.strip_prefix("callout-")
                && !kind.is_empty()
            {
                name = Some(kind.to_string());
            }
        } else if let Some((key, value)) = token.split_once('=') {
            let value = value.trim_matches(['"', '\'']);
            match key {
                "title" => title = Some(value.to_string()),
                "collapse" => collapse = Some(value == "true"),
                _ => {}
            }
        }
    }
    Some(name.map(|name| QuartoCallout {
        kind: CalloutKind::from_quarto_name(&name),
        name,
        title,
        collapse,
    }))
}

/// Splits a Pandoc attribute block's inside on whitespace, keeping quoted
/// values (`title="Two words"`) whole.
fn quarto_attribute_tokens(inner: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    for character in inner.chars() {
        match quote {
            Some(open) if character == open => {
                quote = None;
                current.push(character);
            }
            Some(_) => current.push(character),
            None if character == '"' || character == '\'' => {
                quote = Some(character);
                current.push(character);
            }
            None if character.is_whitespace() => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            None => current.push(character),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

pub(super) fn is_quarto_div_closer(line: &str) -> bool {
    let line = line.trim();
    line.len() >= 3 && line.chars().all(|character| character == ':')
}

/// The title Quarto would show for a callout with no `title=`: the text of a
/// heading that opens its body.
pub(super) fn quarto_heading_title<'a>(
    body_lines: impl IntoIterator<Item = &'a str>,
) -> Option<String> {
    let first = body_lines
        .into_iter()
        .find(|line| !line.trim().is_empty())?
        .trim_start();
    first
        .starts_with('#')
        .then(|| plain_heading_text(first))
        .filter(|title| !title.is_empty())
}

/// A Quarto callout's body and the row offset of its first line from the
/// opening fence: the lines between its fences, without the heading Quarto
/// lifted into the title or leading and trailing blank lines (which an editor
/// would draw as blank rows around the body).
pub(super) fn quarto_callout_body(source: &str, title_from_heading: bool) -> (u32, String) {
    let lines: Vec<&str> = source.lines().skip(1).collect();
    let end = lines
        .iter()
        .rposition(|line| is_quarto_div_closer(line))
        .unwrap_or(lines.len());
    let inner = lines.get(..end).unwrap_or_default();
    let after_heading = if title_from_heading {
        inner
            .iter()
            .position(|line| !line.trim().is_empty())
            .map_or(inner.len(), |heading| heading + 1)
    } else {
        0
    };
    let start = inner
        .get(after_heading..)
        .unwrap_or_default()
        .iter()
        .position(|line| !line.trim().is_empty())
        .map_or(inner.len(), |offset| after_heading + offset);
    let body_end = inner
        .get(start..)
        .unwrap_or_default()
        .iter()
        .rposition(|line| !line.trim().is_empty())
        .map_or(start, |offset| start + offset + 1);
    (
        1 + start as u32,
        inner.get(start..body_end).unwrap_or_default().join("\n"),
    )
}

/// Pandoc attribute blocks a Quarto document attaches to what precedes them
/// — `{#sec-intro}` after a heading, `{#tbl-ratios}` after a table caption,
/// `{width=50%}` after an image, `{.smallcaps}` after a bracketed span — as
/// byte ranges in `text`, including any spaces that set a trailing one off.
/// An attribute block either sits right after a `)` or `]`, or ends its
/// line; braces anywhere else (LaTeX, prose) are left alone.
pub(super) fn quarto_attribute_spans(text: &str) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    for (open, _) in text.match_indices('{') {
        let after = &text[open + 1..];
        let opens_attributes = match after.chars().next() {
            Some('#') | Some('.') => after
                .chars()
                .nth(1)
                .is_some_and(|character| character.is_alphabetic() || character == '_'),
            Some(character) if character.is_alphabetic() => {
                let key_length = after
                    .find(|character: char| {
                        !(character.is_alphanumeric() || character == '-' || character == '_')
                    })
                    .unwrap_or(after.len());
                after[key_length..].starts_with('=')
            }
            _ => false,
        };
        if !opens_attributes {
            continue;
        }
        let Some(close_offset) = after.find(['}', '{', '\n']) else {
            continue;
        };
        if !after[close_offset..].starts_with('}') {
            continue;
        }
        let close = open + 1 + close_offset;
        // A div fence's attributes are the fence itself; hidden, a
        // `::: {.column-margin}` would read as a closing `:::`.
        let line_start = text[..open].rfind('\n').map_or(0, |newline| newline + 1);
        if text[line_start..].trim_start().starts_with(":::") {
            continue;
        }
        let before = text[..open].chars().last();
        match before {
            Some(')') | Some(']') => spans.push(open..close + 1),
            None | Some(' ') | Some('\t') => {
                let rest_of_line = text[close + 1..].split('\n').next().unwrap_or("");
                if !rest_of_line.trim().is_empty() {
                    continue;
                }
                let start = text[..open].trim_end_matches([' ', '\t']).len();
                spans.push(start..close + 1);
            }
            _ => {}
        }
    }
    spans
}

/// A heading line's plain title: `## References ##` → `References`.
pub(super) fn plain_heading_text(line: &str) -> String {
    line.trim()
        .trim_start_matches('#')
        .trim_end_matches('#')
        .trim()
        .to_string()
}
