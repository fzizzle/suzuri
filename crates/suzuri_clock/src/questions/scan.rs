//! Scans note text into lines and non-heading content blocks for exam question parsing.

use std::ops::Range;

use markdown_live_preview::question_text::{
    asks, fence_marker, heading, holds_answer, is_question_heading, names_solution, unquoted,
};

use crate::sentences::{heads_givens, opens_answer, sentences};

/// A line of a note.
pub struct Line<'a> {
    pub start: usize,
    /// Without the line break.
    pub end: usize,
    /// How deep in quotes it is.
    pub depth: usize,
    /// Without its quote marks.
    pub content: &'a str,
    /// Whether it is inside code or a displayed formula, or opens or closes one.
    pub is_inside: bool,
}

impl Line<'_> {
    pub fn is_blank(&self) -> bool {
        self.content.trim().is_empty()
    }

    pub fn heading(&self) -> Option<(usize, &str)> {
        (self.depth == 0 && !self.is_inside)
            .then(|| heading(self.content))
            .flatten()
    }

    pub(super) fn indent(&self) -> usize {
        self.content.len() - self.content.trim_start().len()
    }

    /// The name of the list item that starts here, as `a`, `3` or `4b`.
    pub(super) fn label(&self) -> Option<String> {
        let text = self.content.trim_start();
        let text = text
            .strip_prefix(['-', '+'])
            .unwrap_or(text)
            .trim_start_matches([' ', '*', '_', '(']);
        let digits = text.bytes().take_while(u8::is_ascii_digit).count();
        let (number, rest) = text.split_at(digits);
        // Both `4b.` and `4.b)`.
        let letter = rest.strip_prefix('.').unwrap_or(rest);
        let letter = letter
            .split_once([')', '.'])
            .map(|(letter, _)| letter)
            .filter(|letter| {
                letter.len() == 1 && letter.bytes().all(|it| it.is_ascii_alphabetic())
            });
        let end = letter.map_or(digits, |letter| {
            digits + usize::from(rest.starts_with('.')) + letter.len()
        });
        let rest = text.get(end..)?.strip_prefix([')', '.'])?;
        let is_apart = rest.is_empty() || rest.starts_with([' ', '*', '_']);
        let is_name = digits <= 2 && end > 0;
        (!self.is_inside && is_apart && is_name)
            .then(|| format!("{number}{}", letter.unwrap_or_default()).to_ascii_lowercase())
    }

    /// The text of the bold span it opens with.
    fn bold_opening(&self) -> Option<&str> {
        if self.is_inside {
            return None;
        }
        let (bold, _) = self.content.strip_prefix("**")?.split_once("**")?;
        Some(bold)
    }

    pub(super) fn bold_question(&self) -> Option<&str> {
        let bold = self.bold_opening().filter(|_| self.depth == 0)?;
        let is_short_name = bold
            .strip_prefix('Q')
            .is_some_and(|rest| rest.starts_with(|next: char| next.is_ascii_digit()));
        (is_short_name || is_question_heading(bold)).then_some(bold)
    }

    /// A question and its answer can both be in the heading.
    pub(super) fn answer_in_title(&self) -> Option<usize> {
        let (_, title) = self.heading()?;
        if !is_question_heading(title) || !names_solution(title) {
            return None;
        }
        let answer = sentences(self.content)
            .into_iter()
            .skip(1)
            .find(|range| opens_answer(&self.content[range.clone()]))?;
        let prompt = &self.content[..answer.start];
        asks(
            prompt
                .split_once(['.', ':', '?'])
                .map_or(prompt, |(_, rest)| rest.trim()),
        )
        .then_some(self.start + answer.start)
    }

    /// Where an answer starts in this line, when the line says so.
    pub(super) fn answer_start(&self) -> Option<usize> {
        if self.is_inside {
            return None;
        }
        let content_start = self.end - self.content.len();
        let text = self.content.trim_start();
        if let Some((_, title)) = heading(self.content) {
            return names_solution(title).then_some(self.start);
        }
        if let Some((kind, title)) = text.strip_prefix("[!").and_then(|it| it.split_once(']')) {
            return holds_answer(kind, title).then_some(self.start);
        }
        if text.starts_with("<details") || opens_answer(text) {
            return Some(self.start);
        }
        // Behind the question, as in "What is the load? Answer: 4 N".
        let mut sentences = sentences(self.content).into_iter().skip(1);
        let answer = sentences.find(|range| {
            let sentence = self.content.get(range.clone()).unwrap_or_default();
            opens_answer(sentence)
        })?;
        Some(content_start + answer.start)
    }
}

pub fn lines(text: &str) -> Vec<Line<'_>> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut fence: Option<&str> = None;
    let mut is_formula = false;
    for line in text.split_inclusive('\n') {
        let end = start + line.trim_end_matches(['\n', '\r']).len();
        let (depth, content) = unquoted(line.trim_end_matches(['\n', '\r']), usize::MAX);
        let trimmed = content.trim();
        let mut is_inside = fence.is_some() || is_formula;
        if let Some(open) = fence {
            if fence_marker(content).is_some_and(|close| close.starts_with(open)) {
                fence = None;
            }
        } else if is_formula {
            is_formula = !trimmed.ends_with("$$");
        } else if let Some(open) = fence_marker(content) {
            fence = Some(open);
            is_inside = true;
        } else if let Some(formula) = trimmed.strip_prefix("$$") {
            is_formula = !formula.contains("$$");
            is_inside = true;
        }
        lines.push(Line {
            start,
            end,
            depth,
            content,
            is_inside,
        });
        start += line.len();
    }
    lines
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum BlockKind {
    Text,
    Formula,
    Picture,
    Table,
    Code,
    Callout,
}

pub(crate) struct Block {
    pub kind: BlockKind,
    pub range: Range<usize>,
    pub is_item: bool,
    /// A heading over what is given.
    pub is_heading: bool,
    /// How far it is moved in.
    pub indent: usize,
    /// Whether a letter names the item, and how far that is moved in.
    pub label: Option<(bool, usize)>,
}

/// The paragraphs, list items, formulas and figures of these lines, without headings.
pub(super) fn blocks(lines: &[Line]) -> Vec<Block> {
    let mut blocks: Vec<Block> = Vec::new();
    let mut is_open = false;
    // How deep the callout is that the lines are in.
    let mut callout = None;
    for line in lines {
        if let Some(depth) = callout {
            if line.depth >= depth {
                if let Some(last) = blocks.last_mut().filter(|_| !line.is_blank()) {
                    last.range.end = line.end;
                }
                continue;
            }
            callout = None;
            is_open = false;
        }
        if line.is_blank() && !line.is_inside {
            is_open = false;
            continue;
        }
        if let Some((_, title)) = line.heading() {
            is_open = false;
            if heads_givens(title) {
                blocks.push(Block {
                    kind: BlockKind::Text,
                    range: line.start..line.end,
                    is_item: false,
                    is_heading: true,
                    indent: 0,
                    label: None,
                });
            }
            continue;
        }
        let text = line.content.trim();
        let is_fence = fence_marker(text).is_some();
        let kind = if line.is_inside && !text.starts_with("$$") && !is_fence {
            // It goes on with what the line above opened.
            blocks.last().map_or(BlockKind::Formula, |block| block.kind)
        } else if text.starts_with("$$") {
            BlockKind::Formula
        } else if line.is_inside {
            BlockKind::Code
        } else if line.depth > 0 && text.starts_with("[!") {
            callout = Some(line.depth);
            BlockKind::Callout
        } else if text.starts_with("![") {
            BlockKind::Picture
        } else if text.len() > 1 && text.starts_with('|') && text.ends_with('|') {
            BlockKind::Table
        } else {
            BlockKind::Text
        };
        let is_item = kind == BlockKind::Text
            && (line.label().is_some() || ["- ", "* ", "+ "].iter().any(|it| text.starts_with(it)));
        match blocks.last_mut() {
            Some(last) if is_open && last.kind == kind && !is_item => last.range.end = line.end,
            _ => blocks.push(Block {
                kind,
                range: line.start..line.end,
                is_item,
                is_heading: false,
                indent: line.indent(),
                label: line.label().filter(|_| is_item).map(|label| {
                    let is_letter = label.starts_with(|first: char| first.is_alphabetic());
                    (is_letter, line.indent())
                }),
            }),
        }
        is_open = true;
    }
    blocks
}
