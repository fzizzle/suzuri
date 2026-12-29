//! A note in its lines: each formula, paragraph and item by itself, with the exercise and the part
//! of it that they belong to.

use std::ops::Range;

use crate::words::plain_text;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A paragraph or an item of a list.
    Text,
    /// A formula in `$$`.
    Formula,
    Heading(usize),
    /// The title of a callout.
    Title,
    /// A picture, a row of a table, a rule, code.
    Other,
}

#[derive(Debug)]
pub struct Block {
    /// In the note, from its first sign to its last.
    pub range: Range<usize>,
    pub kind: Kind,
    /// Without the marks of quotes, items and headings. A text is one line, with one space where
    /// there was white space; a formula has no dollars.
    pub text: String,
    /// How deep in quotes it stands.
    pub depth: usize,
    /// The titles of the callouts that it stands in, or that it is, the outer one first.
    pub callouts: Vec<usize>,
    /// In [`Blocks::exercises`].
    pub exercise: Option<usize>,
    /// The letter of the heading that it stands under, as `b` in "b. The velocity", and which block
    /// that heading is.
    pub part: Option<(char, usize)>,
}

#[derive(Debug)]
pub struct Exercise {
    pub name: ExerciseName,
    /// The block that names it.
    first: usize,
}

/// "Exercise 6", "Problème 2.1".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExerciseName {
    /// Whether it is called a question, as the parts of an exercise are too.
    pub is_question: bool,
    pub number: String,
}

impl ExerciseName {
    /// The exercise that a heading names at its start, and what follows its number.
    pub fn at_start(text: &str) -> Option<(Self, &str)> {
        const NAMES: [(&str, bool); 9] = [
            ("exercise", false),
            ("exercice", false),
            ("problem", false),
            ("problème", false),
            ("probleme", false),
            ("aufgabe", false),
            ("ejercicio", false),
            ("question", true),
            ("ex.", false),
        ];
        let text = text.trim_start_matches(['*', '_', ' ']);
        let (rest, is_question) = NAMES.iter().find_map(|(name, is_question)| {
            let end = text.char_indices().nth(name.chars().count());
            let end = end.map_or(text.len(), |(end, _)| end);
            let (start, rest) = text.split_at(end);
            (start.to_lowercase() == *name).then_some((rest, *is_question))
        })?;
        let number = rest.trim_start_matches([' ', '\u{a0}', 'n', '°']);
        let mut end = 0;
        for (at, letter) in number.char_indices() {
            let is_dot_inside = letter == '.'
                && end > 0
                && number[at + 1..].starts_with(|next: char| next.is_ascii_digit());
            let is_letter_of_it = letter.is_ascii_lowercase()
                && end > 0
                && !number[at + 1..].starts_with(char::is_alphanumeric);
            if !letter.is_ascii_digit() && !is_dot_inside && !is_letter_of_it {
                break;
            }
            end = at + 1;
            if is_letter_of_it {
                break;
            }
        }
        let (number, rest) = number.split_at(end);
        (!number.is_empty() && !rest.starts_with(char::is_alphanumeric)).then(|| {
            let name = Self {
                is_question,
                number: number.to_string(),
            };
            (name, rest)
        })
    }
}

pub struct Blocks {
    pub all: Vec<Block>,
    pub exercises: Vec<Exercise>,
}

impl Blocks {
    pub fn read(note: &str) -> Self {
        let mut all = cut(note);
        find_callouts(note, &mut all);
        let names = |with_questions: bool| {
            all.iter()
                .enumerate()
                .filter(|(_, block)| {
                    matches!(block.kind, Kind::Heading(_) | Kind::Title)
                        || block.kind == Kind::Text && block.text.starts_with("**")
                })
                .filter_map(|(first, block)| {
                    let text = match block.kind {
                        Kind::Title => block.text.split_once(']')?.1.trim_start_matches(['+', '-']),
                        _ => &block.text,
                    };
                    let (name, _) = ExerciseName::at_start(text)?;
                    (with_questions || !name.is_question).then_some(Exercise { name, first })
                })
                .collect::<Vec<_>>()
        };
        // Inside an exercise a question is a part of it.
        let mut exercises = names(false);
        if exercises.is_empty() {
            exercises = names(true);
        }
        let mut part = None;
        for index in 0..all.len() {
            let exercise = exercises
                .partition_point(|exercise| exercise.first <= index)
                .checked_sub(1);
            if exercise.is_some_and(|exercise| exercises[exercise].first == index) {
                part = None;
            } else if let Kind::Heading(level) = all[index].kind {
                match letter(&all[index].text) {
                    Some((letter, _)) => part = Some((letter, index)),
                    // The steps of a part are smaller headings.
                    None if level <= 2 => part = None,
                    None => {}
                }
            }
            all[index].exercise = exercise;
            all[index].part = part;
        }
        Self { all, exercises }
    }

    /// The block that a place of the note is in.
    pub fn at(&self, offset: usize) -> Option<usize> {
        let index = self.all.partition_point(|block| block.range.end < offset);
        self.all
            .get(index)
            .is_some_and(|block| block.range.start <= offset)
            .then_some(index)
    }

    /// The blocks of the exercise that a block belongs to, or all of the note if it names none.
    /// None before the first exercise, which says nothing of where it belongs.
    pub fn exercise_around(&self, block: usize) -> Option<Range<usize>> {
        if self.exercises.is_empty() {
            return Some(0..self.all.len());
        }
        let exercise = self.all.get(block)?.exercise?;
        let end = self
            .exercises
            .get(exercise + 1)
            .map_or(self.all.len(), |next| next.first);
        Some(self.exercises[exercise].first..end)
    }

    /// The heading over a block, and those over that one, the nearest first.
    pub fn headings_over(&self, block: usize) -> impl Iterator<Item = usize> {
        let mut level = usize::MAX;
        (0..=block.min(self.all.len().saturating_sub(1)))
            .rev()
            .filter(
                move |index| match self.all.get(*index).map(|block| block.kind) {
                    Some(Kind::Heading(other)) if other < level => {
                        level = other;
                        true
                    }
                    _ => false,
                },
            )
    }

    /// The blocks under a heading, up to the next one that is not smaller.
    pub fn under(&self, heading: usize) -> Range<usize> {
        let Some(Kind::Heading(level)) = self.all.get(heading).map(|block| block.kind) else {
            return heading..heading;
        };
        let end = self.all[heading + 1..]
            .iter()
            .position(|block| matches!(block.kind, Kind::Heading(other) if other <= level))
            .map_or(self.all.len(), |count| heading + 1 + count);
        heading + 1..end
    }
}

/// `b` and "The velocity" of "b. The velocity", "**b)** The velocity" or "Part b: the velocity".
pub fn letter(text: &str) -> Option<(char, &str)> {
    let text = text.trim_start_matches(['*', '_', ' ']);
    let text = ["Part ", "part ", "Partie ", "partie "]
        .iter()
        .find_map(|word| text.strip_prefix(word))
        .unwrap_or(text);
    let letter = text.chars().next().filter(char::is_ascii_alphabetic)?;
    let rest = text[1..].strip_prefix(['.', ')', ':'])?;
    let rest = rest.trim_start_matches(['*', '_']);
    (rest.is_empty() || rest.starts_with(' ')).then(|| (letter.to_ascii_lowercase(), rest.trim()))
}

/// The same for two headings that are written alike but for spaces and signs, some of which a
/// link leaves out.
pub fn heading_key(text: &str) -> String {
    plain_text(text).replace(' ', "")
}

/// The tokens of LaTeX, by which the second file says that two formulas are the same.
pub fn tokens(latex: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut rest = latex;
    while let Some(first) = rest.chars().next() {
        let length = if first == '\\' {
            let letters = rest[1..]
                .bytes()
                .take_while(u8::is_ascii_alphabetic)
                .count();
            let next = rest[1..].chars().next().map_or(0, char::len_utf8);
            1 + letters.max(next)
        } else {
            first.len_utf8()
        };
        let (token, after) = rest.split_at(length);
        if !token.trim().is_empty() {
            tokens.push(token);
        }
        rest = after;
    }
    tokens
}

/// Each run of white space as one space.
pub fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A line without the marks of quotes at its start, and how many there are.
fn unquoted(line: &str) -> (usize, &str) {
    let (mut depth, mut rest) = (0, line);
    while let Some(inner) = rest.trim_start().strip_prefix('>') {
        depth += 1;
        rest = inner;
    }
    (depth, rest)
}

fn heading(text: &str) -> Option<(usize, &str)> {
    let title = text.trim_start_matches('#');
    let level = text.len() - title.len();
    ((1..=6).contains(&level) && (title.is_empty() || title.starts_with([' ', '\t'])))
        .then(|| (level, title.trim().trim_end_matches('#').trim_end()))
}

fn without_item_mark(text: &str) -> Option<&str> {
    let rest = text.strip_prefix(['-', '*', '+']).or_else(|| {
        let rest = text.trim_start_matches(|letter: char| letter.is_ascii_digit());
        (rest.len() < text.len())
            .then(|| rest.strip_prefix(['.', ')']))
            .flatten()
    })?;
    rest.starts_with([' ', '\t']).then(|| rest.trim_start())
}

fn find_callouts(note: &str, blocks: &mut [Block]) {
    let mut around: Vec<usize> = Vec::new();
    for index in 0..blocks.len() {
        let before = index
            .checked_sub(1)
            .map_or(0, |before| blocks[before].range.end);
        let block = &blocks[index];
        // A line that is no quote, or is quoted less, ends a callout.
        let between = note.get(before..block.range.start).unwrap_or_default();
        let lines = between.split('\n').collect::<Vec<_>>();
        let depth = lines
            .get(1..lines.len().saturating_sub(1))
            .unwrap_or_default()
            .iter()
            .fold(block.depth, |depth, line| depth.min(unquoted(line).0));
        around.retain(|&title| blocks[title].depth <= depth);
        // Only the first line of a quote can be the title of a callout.
        let over = index.checked_sub(1).map_or(0, |over| blocks[over].depth);
        if depth.min(over) < block.depth && block.kind == Kind::Title {
            around.push(index);
        }
        blocks[index].callouts = around.clone();
    }
}

fn stands_alone(text: &str) -> bool {
    let is_rule = text.len() > 2 && text.chars().all(|sign| matches!(sign, '-' | '*' | '_'));
    let is_picture = text.starts_with("![") && text.ends_with([')', ']']);
    text.starts_with('|') || is_rule || is_picture
}

struct Line<'a> {
    start: usize,
    end: usize,
    depth: usize,
    text: &'a str,
}

fn cut(note: &str) -> Vec<Block> {
    let body_start = suzuri_note_text::properties(note).map_or(0, |range| range.end);
    let mut lines = Vec::new();
    let mut start = body_start;
    for line in note[body_start..].split_inclusive('\n') {
        let text = line.trim_end();
        let (depth, inner) = unquoted(text);
        let inner = inner.trim();
        lines.push(Line {
            start: start + line.len() - line.trim_start().len().min(line.len()),
            end: start + text.len(),
            depth,
            text: inner,
        });
        start += line.len();
    }
    let mut blocks: Vec<Block> = Vec::new();
    let mut lines = lines.as_slice();
    while let Some(first) = lines.first() {
        let mut count = 1;
        let mut push = |kind, lines: &[Line], text: String| {
            if let Some(last) = lines.last() {
                blocks.push(Block {
                    range: first.start..last.end,
                    kind,
                    text,
                    depth: first.depth,
                    callouts: Vec::new(),
                    exercise: None,
                    part: None,
                });
            }
        };
        let until = |end: &str| {
            lines
                .iter()
                .skip(1)
                .position(|line| line.text.contains(end))
                .map_or(lines.len(), |position| position + 2)
        };
        if first.text.is_empty() {
        } else if let Some(fence) = ["```", "~~~"]
            .iter()
            .find(|fence| first.text.starts_with(**fence))
        {
            count = until(fence);
            push(Kind::Other, &lines[..count], String::new());
        } else if first.text.starts_with("<!--") && !first.text.contains("-->") {
            count = until("-->");
        } else if first.text.starts_with("%%") && !first.text[2..].contains("%%") {
            count = until("%%");
        } else if let Some(inner) = first.text.strip_prefix("$$") {
            let latex = if let Some((latex, _)) = inner.split_once("$$") {
                latex.to_string()
            } else {
                count = until("$$");
                let mut latex = inner.to_string();
                for line in &lines[1..count] {
                    latex.push('\n');
                    latex.push_str(line.text.split("$$").next().unwrap_or_default());
                }
                latex
            };
            push(Kind::Formula, &lines[..count], latex.trim().to_string());
        } else if let Some((level, title)) = heading(first.text) {
            push(Kind::Heading(level), &lines[..1], one_line(title));
        } else if first.depth > 0 && first.text.starts_with("[!") {
            push(Kind::Title, &lines[..1], one_line(first.text));
        } else if stands_alone(first.text) {
            push(Kind::Other, &lines[..1], one_line(first.text));
        } else {
            count += lines[1..]
                .iter()
                .take_while(|line| {
                    let text = line.text;
                    !text.is_empty()
                        && line.depth == first.depth
                        && heading(text).is_none()
                        && without_item_mark(text).is_none()
                        && !stands_alone(text)
                        && !["$$", "```", "~~~", "[!"]
                            .iter()
                            .any(|start| text.starts_with(start))
                })
                .count();
            let text = lines[..count]
                .iter()
                .map(|line| line.text)
                .collect::<Vec<_>>()
                .join(" ");
            let text = one_line(without_item_mark(&text).unwrap_or(&text));
            push(Kind::Text, &lines[..count], text);
        }
        lines = lines.get(count..).unwrap_or_default();
    }
    blocks
}

impl Block {
    /// Whether it stands in the same quote as another, or in none like it.
    pub fn is_beside(&self, other: &Block) -> bool {
        self.depth == other.depth
    }

    /// `abstract` and `What is assumed` of the title `[!abstract]- What is assumed`.
    pub fn title(&self) -> Option<(&str, &str)> {
        if self.kind != Kind::Title {
            return None;
        }
        let (kind, title) = self.text.strip_prefix("[!")?.split_once(']')?;
        Some((kind.trim(), title.trim_start_matches(['+', '-']).trim()))
    }
}

#[cfg(test)]
mod tests {
    use suzuri_note_text::awkward::{
        AwkwardNote, ExpectKind, KnownFailure, check_table, line_number,
    };

    use super::*;

    const KNOWN_LINE_REACH: &[KnownFailure] = &[
        KnownFailure {
            note: "07-four-backticks-with-three",
            tool: "line_reach",
            failure: r#"reach headings mismatch: expected [(1, 1, "Real Start"), (12, 2, "Real End")], got [(1, 1, "Real Start"), (5, 2, "Fake Heading Inside"), (12, 2, "Real End")]; reach display formulas mismatch: expected [], got [(8, "x = 1")]"#,
            reason: "reach::blocks closes a four-backtick fence on a three-backtick line, exposing Fake Heading Inside and the fenced formula.",
        },
        KnownFailure {
            note: "08-inline-triple-backticks",
            tool: "line_reach",
            failure: r#"reach headings mismatch: expected [(1, 1, "Start"), (5, 2, "After Inline")], got [(1, 1, "Start")]"#,
            reason: "reach::blocks treats an inline triple-backtick code span as opening a fenced block and hides After Inline.",
        },
        KnownFailure {
            note: "09-code-in-quote",
            tool: "line_reach",
            failure: r#"reach headings mismatch: expected [(1, 1, "Top"), (6, 2, "Real After Quote")], got [(1, 1, "Top")]"#,
            reason: "reach::blocks does not close a code fence when the surrounding blockquote ends, hiding Real After Quote.",
        },
        KnownFailure {
            note: "11-dollars-blank-line",
            tool: "line_reach",
            failure: "reach headings mismatch: expected [(1, 1, \"Math Note\"), (6, 2, \"Real Heading After Blank\")], got [(1, 1, \"Math Note\")]; reach display formulas mismatch: expected [], got [(3, \"a = 1\\n\\n## Real Heading After Blank\\n\\nb = 2\")]",
            reason: "reach::blocks lets display math cross a blank line, hiding Real Heading After Blank and emitting a fake display formula.",
        },
        KnownFailure {
            note: "17-questions-letter-digit",
            tool: "line_reach",
            failure: "reach exercises count mismatch: expected 2, got 0 ([])",
            reason: "ExerciseName::at_start ignores letter+digit sub-questions A1./A2. (a wish of the brief/plan, not something the drawn page marks).",
        },
        KnownFailure {
            note: "18-question-repeated-in-callout",
            tool: "line_reach",
            failure: r#"reach exercises count mismatch: expected 1, got 2 ([ExerciseName { is_question: false, number: "1" }, ExerciseName { is_question: false, number: "1" }])"#,
            reason: "reach::blocks counts both the Exercise 1 heading and the repeated [!question] callout as separate exercises.",
        },
    ];

    fn check_line_reach(note: &AwkwardNote) -> Vec<String> {
        let mut issues = Vec::new();
        let mut expected_headings = Vec::new();
        let mut expected_formulas = Vec::new();
        let mut expected_questions = 0usize;

        for expect in &note.expected {
            match expect.kind {
                ExpectKind::Heading => expected_headings.push((
                    expect.line,
                    expect.id.parse::<usize>().unwrap_or(0),
                    expect.text.as_str(),
                )),
                ExpectKind::Formula if expect.id == "display" => {
                    expected_formulas.push((expect.line, expect.text.as_str()));
                }
                ExpectKind::Question => expected_questions += 1,
                // Checked by other tools or inline-only.
                ExpectKind::Formula
                | ExpectKind::Step
                | ExpectKind::AnswerHidden
                | ExpectKind::Link
                | ExpectKind::Words
                | ExpectKind::OutgoingAbsent
                | ExpectKind::OutgoingPresent
                | ExpectKind::LookupAbsent => {}
            }
        }

        let blocks = Blocks::read(note.text);
        let got_headings: Vec<(usize, usize, &str)> = blocks
            .all
            .iter()
            .filter_map(|block| match block.kind {
                Kind::Heading(level) => Some((
                    line_number(note.text, block.range.start),
                    level,
                    block.text.trim(),
                )),
                _ => None,
            })
            .collect();
        if got_headings != expected_headings {
            issues.push(format!(
                "reach headings mismatch: expected {expected_headings:?}, got {got_headings:?}"
            ));
        }

        let got_formulas: Vec<(usize, &str)> = blocks
            .all
            .iter()
            .filter_map(|block| match block.kind {
                Kind::Formula => {
                    Some((line_number(note.text, block.range.start), block.text.trim()))
                }
                _ => None,
            })
            .collect();
        if got_formulas != expected_formulas {
            issues.push(format!(
                "reach display formulas mismatch: expected {expected_formulas:?}, got {got_formulas:?}"
            ));
        }

        if blocks.exercises.len() != expected_questions {
            issues.push(format!(
                "reach exercises count mismatch: expected {expected_questions}, got {} ({:?})",
                blocks.exercises.len(),
                blocks
                    .exercises
                    .iter()
                    .map(|ex| &ex.name)
                    .collect::<Vec<_>>()
            ));
        }

        issues
    }

    #[test]
    fn test_blocks_know_the_callout_they_are_in() {
        let note = "One.\n\n> [!note]- A title\n> Two.\n>\n> $$x$$\n>\n> > [!tip] Inner\n> > Three.\n> Four.\n\n> [!tip]\n> Five.\n> > Quoted.\n> > [!note] Text\n\n> A quote.\n> [!note] Text\n";
        let blocks = Blocks::read(note);
        let callouts = blocks.all.iter().map(|block| block.callouts.as_slice());
        let [none, outer, inner, other]: [&[usize]; 4] = [&[], &[1], &[1, 4], &[7]];
        assert_eq!(
            callouts.collect::<Vec<_>>(),
            [
                none, outer, outer, outer, inner, inner, outer, other, other, other, other, none,
                none
            ]
        );
        assert_eq!(blocks.all[1].title(), Some(("note", "A title")));
        assert_eq!(blocks.all[7].title(), Some(("tip", "")));
        assert_eq!(blocks.all[2].title(), None);
    }

    #[test]
    fn readers_line_reach() {
        check_table("line_reach", KNOWN_LINE_REACH, check_line_reach);
    }
}
