//! Writes an exercise again with the working of its covered steps left out, and with it what those
//! steps find wherever it stands further down.
//!
//! What a step finds is known in two ways, and nothing is guessed: the second file of the note
//! lists the words that give it away, and a formula can be the same word for word.

use std::{collections::HashSet, ops::Range};

use math_render::{MathStyle, MathTheme, render_to_svg};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use serde::Deserialize;
use suzuri_clock::questions::lines;
use suzuri_study::entries_of;

use crate::steps::{Exercise, Step};

/// A pen needs more room than print does, and this is how much.
const HAND_TO_PRINT: f32 = 1.35;
const PRINT_POINTS: f32 = 11.;
/// 8 mm in points.
pub const LINE_POINTS: f32 = 22.68;
const LETTERS_IN_LINE: f32 = 58.;
const FEWEST_LINES: usize = 3;
/// The lines that stand on one page with the name of their step. More of them can go to the next.
const LINES_TOGETHER: usize = 20;
const LINES_OF_PICTURE: usize = 6;
/// A result shorter than this, as "2k" or "0", stands in too many formulas that it has nothing to
/// do with.
const SHORTEST_RESULT: usize = 4;

/// Words that give away what a step finds, from the second file of a note.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Answer {
    pub text: String,
    pub step: Option<String>,
    pub nth: Option<(usize, usize)>,
    #[serde(default)]
    pub bare: bool,
}

/// The answers that the second file of a note lists, and whether each of them could be read. An
/// error when the file itself cannot be.
pub fn answers_in(second_file: &str) -> serde_json::Result<(Vec<Answer>, bool)> {
    let second_file = second_file.strip_prefix('\u{feff}').unwrap_or(second_file);
    let mut second_file = serde_json::from_str::<serde_json::Map<_, _>>(second_file)?;
    let is_list = second_file
        .get("answers")
        .is_none_or(|list| list.is_array());
    let answers = entries_of::<Answer>(&mut second_file, "answers");
    let is_read = is_list && answers.iter().all(Option::is_some);
    Ok((answers.into_iter().flatten().collect(), is_read))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sheet {
    /// Markdown, with what is empty in it as Typst: `#rules(…)` and `#gap(…)`.
    pub markdown: String,
    /// Words of the second file are not where they were, so that a result can still show.
    pub may_show_a_result: bool,
}

/// A formula of the note, with its dollars.
#[derive(Clone, Debug)]
pub(crate) struct Formula {
    pub range: Range<usize>,
    pub source: String,
    pub is_display: bool,
}

pub(crate) fn formulas(text: &str) -> Vec<Formula> {
    let options = Options::ENABLE_MATH | Options::ENABLE_TABLES;
    Parser::new_ext(text, options)
        .into_offset_iter()
        .filter_map(|(event, range)| {
            let (source, is_display) = match event {
                Event::InlineMath(source) => (source, false),
                Event::DisplayMath(source) => (source, true),
                _ => return None,
            };
            // In a quote, each line of it starts with the mark of that.
            let is_quoted = text
                .get(range.clone())
                .is_some_and(|text| text.lines().skip(1).any(|line| line.starts_with('>')));
            let source = source
                .lines()
                .map(|line| match is_quoted {
                    true => line.trim_start_matches(['>', ' ']),
                    false => line,
                })
                .collect::<Vec<_>>()
                .join(" ");
            Some(Formula {
                range,
                source,
                is_display,
            })
        })
        .collect()
}

pub(crate) struct Replacement {
    pub range: Range<usize>,
    pub text: String,
}

/// `text` with each of the replacements made. Of two that overlap the first one counts.
pub(crate) fn replace(text: &str, mut replacements: Vec<Replacement>) -> String {
    replacements.sort_by_key(|it| (it.range.start, usize::MAX - it.range.end));
    let mut written = String::with_capacity(text.len());
    let mut from = 0;
    for replacement in replacements {
        if replacement.range.start < from {
            continue;
        }
        written.push_str(text.get(from..replacement.range.start).unwrap_or_default());
        written.push_str(&replacement.text);
        from = replacement.range.end;
    }
    written.push_str(text.get(from..).unwrap_or_default());
    written
}

/// The sheet of `exercise`, on which the steps are empty that `is_covered` says so of.
pub fn sheet(text: &str, exercise: &Exercise, is_covered: &[bool], answers: &[Answer]) -> Sheet {
    let covered: Vec<&Step> = exercise
        .steps
        .iter()
        .zip(is_covered)
        .filter(|(_, is_covered)| **is_covered)
        .map(|(step, _)| step)
        .collect();
    let mut note = Note {
        text,
        exercise,
        covered: &covered,
        formulas: formulas(text)
            .into_iter()
            .filter(|formula| {
                exercise.range.start <= formula.range.start
                    && formula.range.end <= exercise.range.end
            })
            .collect(),
        replacements: Vec::new(),
        may_show_a_result: false,
    };
    // In this order: of two that start in the same place, the first one counts.
    for step in &covered {
        note.leave_working_empty(step);
    }
    note.blank_answers(answers);
    note.blank_repeats();
    let offset = exercise.range.start;
    let replacements = note
        .replacements
        .into_iter()
        .filter(|it| it.range.start >= offset && it.range.end <= exercise.range.end)
        .map(|it| Replacement {
            range: it.range.start - offset..it.range.end - offset,
            text: it.text,
        })
        .collect();
    let exercise_text = text.get(exercise.range.clone()).unwrap_or_default();
    Sheet {
        markdown: replace(exercise_text, replacements),
        may_show_a_result: note.may_show_a_result,
    }
}

struct Note<'a> {
    text: &'a str,
    exercise: &'a Exercise,
    covered: &'a [&'a Step],
    formulas: Vec<Formula>,
    replacements: Vec<Replacement>,
    may_show_a_result: bool,
}

/// Typst in the middle of a line, or as a block of its own where a line holds nothing else.
fn typst(code: &str) -> String {
    format!("`{code}`{{=typst}}")
}

fn gap(letters: f32) -> String {
    typst(&format!("#gap({:.1})", (letters * 0.55).clamp(2., 14.)))
}

impl Note<'_> {
    fn text_in(&self, range: &Range<usize>) -> &str {
        self.text.get(range.clone()).unwrap_or_default()
    }

    fn is_in_working(&self, range: &Range<usize>) -> bool {
        self.covered
            .iter()
            .any(|step| step.working.start <= range.start && range.end <= step.working.end)
    }

    /// The step and its lines are kept on one page, but not in a list, where Typst could not be
    /// opened around an item.
    fn leave_working_empty(&mut self, step: &Step) {
        let quote = "> ".repeat(step.depth);
        let indent = " ".repeat(step.indent);
        let block = |code: &str| {
            format!("{quote}{indent}```{{=typst}}\n{quote}{indent}{code}\n{quote}{indent}```\n")
        };
        let rules = |rows: &[usize]| {
            let rows: Vec<String> = rows.iter().map(usize::to_string).collect();
            // The comma keeps a single number a list of them.
            format!("#rules(({},))", rows.join(", "))
        };
        let rows = rows_for_pen(self.text_in(&step.working));
        let mut count = 0;
        let together = rows
            .iter()
            .take_while(|lines| {
                count += **lines;
                count <= LINES_TOGETHER
            })
            .count();
        let (first, others) = rows.split_at(together.max(1).min(rows.len()));
        let mut text = format!("\n{quote}\n{}", block(&rules(first)));
        if step.indent == 0 {
            self.replacements.push(Replacement {
                range: step.named_at..step.named_at,
                text: format!("{quote}\n{}{quote}\n", block("#block(breakable: false)[")),
            });
            text.push_str(&format!("{quote}\n{}", block("]")));
        }
        if !others.is_empty() {
            text.push_str(&format!("{quote}\n{}", block(&rules(others))));
        }
        // The line break after it is that of the note, if there is one.
        if step.working.end < self.text.len() {
            text.truncate(text.trim_end().len());
        }
        self.replacements.push(Replacement {
            range: step.working.clone(),
            text,
        });
    }

    // --- What the second file says ---

    fn blank_answers(&mut self, answers: &[Answer]) {
        let blocks = blocks(self.text, &self.exercise.range);
        for answer in answers.iter().filter(|answer| !answer.bare) {
            if answer.text.trim().is_empty() {
                self.may_show_a_result = true;
                continue;
            }
            let places: Vec<Range<usize>> = self
                .text
                .match_indices(&answer.text)
                .map(|(start, found)| start..start + found.len())
                .collect();
            let meant: Vec<Range<usize>> = match answer.nth {
                Some((place, count)) if places.len() == count => places
                    .get(place.wrapping_sub(1))
                    .cloned()
                    .into_iter()
                    .collect(),
                Some(_) => Vec::new(),
                None => places.clone(),
            };
            if meant.is_empty() {
                self.cover_block_of(answer, &places, &blocks);
                continue;
            }
            for place in meant {
                if self.is_of_covered_step(answer, place.start) {
                    self.blank(place, &blocks);
                }
            }
        }
    }

    /// Whether words at `offset` give away a step that is covered, or one that the note no longer
    /// has.
    fn is_of_covered_step(&self, answer: &Answer, offset: usize) -> bool {
        let Some(name) = answer.step.as_deref() else {
            return true;
        };
        let number = name
            .split_whitespace()
            .nth(1)
            .and_then(|number| number.parse::<u32>().ok());
        let mut named = self
            .exercise
            .steps
            .iter()
            .filter(|step| step.number.is_some() && step.number == number)
            .peekable();
        if named.peek().is_none() {
            return true;
        }
        let first = named.peek().copied();
        let step = named.take_while(|step| step.named_at <= offset).last();
        step.or(first)
            .is_some_and(|step| self.covered.contains(&step))
    }

    /// The words are not there as often as the file says. The whole paragraph goes when it is clear
    /// which one is meant.
    fn cover_block_of(
        &mut self,
        answer: &Answer,
        places: &[Range<usize>],
        blocks: &[Range<usize>],
    ) {
        let words: Vec<&str> = answer
            .text
            .split(|character: char| !character.is_alphanumeric())
            .filter(|word| word.chars().count() >= 3)
            .collect();
        let candidates: Vec<Range<usize>> = blocks
            .iter()
            .filter(|block| {
                if places.is_empty() {
                    let text = self.text_in(block);
                    words.len() > 1 && words.iter().all(|word| text.contains(word))
                } else {
                    places.iter().any(|place| overlaps(place, block))
                }
            })
            .cloned()
            .collect();
        let [block] = candidates.as_slice() else {
            self.may_show_a_result = true;
            return;
        };
        if self.is_of_covered_step(answer, block.start) {
            self.blank_block(block.clone());
        }
    }

    fn blank(&mut self, mut place: Range<usize>, blocks: &[Range<usize>]) {
        if self.is_in_working(&place) || !overlaps(&place, &self.exercise.range) {
            return;
        }
        for formula in &self.formulas {
            if overlaps(&formula.range, &place) {
                place.start = place.start.min(formula.range.start);
                place.end = place.end.max(formula.range.end);
            }
        }
        let is_whole = self.text_in(&place).matches("**").count().is_multiple_of(2);
        let inside = blocks
            .iter()
            .any(|block| block.start <= place.start && place.end <= block.end);
        if is_whole && inside {
            let letters = letters_of(self.text_in(&place));
            self.replacements.push(Replacement {
                range: place,
                text: gap(letters),
            });
            return;
        }
        let touched: Vec<_> = blocks
            .iter()
            .filter(|block| overlaps(block, &place))
            .cloned()
            .collect();
        for block in touched {
            self.blank_block(block);
        }
    }

    fn blank_block(&mut self, block: Range<usize>) {
        if !self.is_in_working(&block) {
            // Before what is blank inside of it, which would count otherwise.
            self.replacements.insert(
                0,
                Replacement {
                    range: block,
                    text: gap(f32::MAX),
                },
            );
        }
    }

    // --- The same formula again ---

    fn blank_repeats(&mut self) {
        let first_step = self.exercise.steps.first().map_or(0, |step| step.named_at);
        let given: Vec<String> = self
            .formulas
            .iter()
            .filter(|formula| formula.range.end <= first_step)
            .map(|formula| plain(&formula.source))
            .collect();
        let mut found = Found::default();
        let mut repeats = Vec::new();
        // The words that ask for a working stand above it, and can hold its result too.
        let mut covered = self.covered.iter().peekable();
        for formula in &self.formulas {
            while let Some(step) = covered.next_if(|step| step.named_at <= formula.range.start) {
                for own in &self.formulas {
                    if step.working.start <= own.range.start && own.range.end <= step.working.end {
                        found.add(&own.source, &given);
                    }
                }
            }
            if !self.is_in_working(&formula.range) {
                repeats.extend(found.blank_in(formula));
            }
        }
        self.replacements.extend(repeats);
    }
}

/// What the steps so far have found.
#[derive(Default)]
struct Found {
    /// Without the space in them.
    equations: HashSet<String>,
    /// The sides of equations, as they are written.
    results: Vec<String>,
}

impl Found {
    fn add(&mut self, formula: &str, given: &[String]) {
        for row in rows(formula).into_iter().flat_map(clauses) {
            let sides = sides(row);
            if sides.len() < 2 {
                continue;
            }
            self.equations.insert(plain(row));
            for side in sides.into_iter().skip(1) {
                let side = side.trim().trim_end_matches(['.', ',', ';']).trim_end();
                let written = plain(side);
                if written.chars().count() >= SHORTEST_RESULT
                    && !is_bare_sign(&written)
                    && !given.iter().any(|given| given.contains(&written))
                    && !self.results.iter().any(|known| known == side)
                {
                    self.results.push(side.to_string());
                }
            }
        }
        // The longest first, so that a piece of it is not all that goes.
        self.results.sort_by_key(|result| usize::MAX - result.len());
    }

    fn blank_in(&self, formula: &Formula) -> Option<Replacement> {
        let whole = plain(&formula.source);
        let is_known = self.equations.contains(&whole)
            || self.results.iter().any(|result| plain(result) == whole);
        let blank_formula = || Replacement {
            range: formula.range.clone(),
            text: gap(letters_of(&formula.source)),
        };
        if is_known {
            return Some(blank_formula());
        }
        let mut source = formula.source.clone();
        for row in rows(&formula.source).into_iter().flat_map(clauses) {
            if self.equations.contains(&plain(row)) {
                source = source.replacen(row, &blank_piece(row), 1);
            }
        }
        for result in &self.results {
            let mut from = 0;
            while let Some(start) = source
                .get(from..)
                .and_then(|rest| rest.find(result.as_str()))
                .map(|start| start + from)
            {
                let end = start + result.len();
                if !stands_alone(&source, &(start..end)) {
                    from = end;
                    continue;
                }
                let blank = blank_piece(result);
                source.replace_range(start..end, &blank);
                from = start + blank.len();
            }
        }
        if source == formula.source {
            return None;
        }
        // What cannot be drawn would show its source.
        if render_to_svg(&source, MathStyle::Display, &MathTheme::default()).is_err() {
            return Some(blank_formula());
        }
        let dollars = if formula.is_display { "$$" } else { "$" };
        Some(Replacement {
            range: formula.range.clone(),
            text: format!("{dollars}{source}{dollars}"),
        })
    }
}

/// A rule as wide as the piece, and nothing of the piece.
fn blank_piece(piece: &str) -> String {
    let width = render_to_svg(piece, MathStyle::Display, &MathTheme::default())
        .map_or(4., |drawn| drawn.width_em)
        .clamp(1.5, 12.);
    format!("\\rule{{{width:.1}em}}{{0.04em}}")
}

/// Whether nothing next to the piece belongs to it, as the "1" before "2.5".
fn stands_alone(source: &str, piece: &Range<usize>) -> bool {
    let first = source.get(piece.clone()).and_then(|it| it.chars().next());
    let last = source.get(piece.clone()).and_then(|it| it.chars().last());
    let before = source.get(..piece.start).and_then(|it| it.chars().last());
    let after = source.get(piece.end..).and_then(|it| it.chars().next());
    let goes_on = |side: Option<char>, next: Option<char>| {
        side.zip(next).is_some_and(|(side, next)| {
            (side.is_ascii_digit() && (next.is_ascii_digit() || next == '.'))
                || (side.is_alphabetic() && next.is_alphabetic())
        })
    };
    let is_raised_or_lowered = matches!(before, Some('^' | '_' | '\\'));
    let is_base = matches!(after, Some('^' | '_' | '\''));
    !goes_on(first, before) && !goes_on(last, after) && !is_raised_or_lowered && !is_base
}

const ALIGNMENTS: &[&str] = &["aligned", "align", "align*", "gathered", "split"];

/// The rows of a formula, each without the box around it and the number beside it.
fn rows(source: &str) -> Vec<&str> {
    let mut rows = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    let mut offset = 0;
    let mut environments: Vec<&str> = Vec::new();
    while let Some(rest) = source.get(offset..).filter(|rest| !rest.is_empty()) {
        let is_in_rows = environments.iter().all(|name| ALIGNMENTS.contains(name));
        let opened = rest.strip_prefix("\\begin{");
        let named = opened.or_else(|| rest.strip_prefix("\\end{"));
        if let Some((name, after)) = named.and_then(|named| named.split_once('}')) {
            let end = source.len() - after.len();
            if opened.is_none() {
                environments.pop();
            }
            if environments.is_empty() && ALIGNMENTS.contains(&name) {
                rows.extend(source.get(start..offset));
                start = end;
            }
            if opened.is_some() {
                environments.push(name);
            }
            offset = end;
        } else if rest.starts_with("\\\\") {
            offset += 2;
            if depth == 0 && is_in_rows {
                rows.extend(source.get(start..offset - 2));
                start = offset;
            }
        } else {
            let mut characters = rest.chars();
            let first = characters.next().unwrap_or_default();
            match first {
                '{' => depth += 1,
                '}' => depth = depth.saturating_sub(1),
                _ => {}
            }
            offset += first.len_utf8();
            // An escaped brace opens nothing.
            if first == '\\' {
                offset += characters.next().map_or(0, char::len_utf8);
            }
        }
    }
    rows.extend(source.get(start..));
    rows.into_iter()
        .map(bare)
        .filter(|row| !row.is_empty())
        .collect()
}

/// Out of its box, and without its number.
fn bare(row: &str) -> &str {
    let row = row.split_once("\\tag{").map_or(row, |(row, _)| row).trim();
    in_box(row).unwrap_or(row).trim()
}

/// What is in the box that holds all of `row`. One around a part of it does not.
fn in_box(row: &str) -> Option<&str> {
    let inside = row.strip_prefix("\\boxed{")?;
    let mut depth = 0usize;
    let mut characters = inside.char_indices();
    while let Some((offset, character)) = characters.next() {
        match character {
            // An escaped brace closes nothing.
            '\\' => {
                characters.next();
            }
            '{' => depth += 1,
            '}' if depth > 0 => depth -= 1,
            '}' => {
                let is_all = inside[offset + 1..]
                    .chars()
                    .all(|after| after.is_whitespace() || ".,;".contains(after));
                return is_all.then(|| &inside[..offset]);
            }
            _ => {}
        }
    }
    None
}

/// The equations that stand after each other in a row, each out of its box.
fn clauses(row: &str) -> Vec<&str> {
    const BETWEEN: &[&str] = &[
        "\\Rightarrow",
        "\\Longrightarrow",
        "\\implies",
        "\\iff",
        "\\quad",
        "\\qquad",
    ];
    let mut clauses: Vec<&str> = split_at(row, BETWEEN).into_iter().map(bare).collect();
    clauses.retain(|clause| !clause.is_empty());
    clauses
}

/// What stands on the sides of the relations of an equation.
fn sides(equation: &str) -> Vec<&str> {
    split_at(equation, &["\\approx", "\\simeq", "="])
}

/// Splits a formula where one of `marks` stands outside of all braces.
fn split_at<'a>(source: &'a str, marks: &[&str]) -> Vec<&'a str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    let mut offset = 0;
    while let Some(rest) = source.get(offset..).filter(|rest| !rest.is_empty()) {
        let mark = marks.iter().find(|mark| {
            rest.strip_prefix(**mark).is_some_and(|after| {
                **mark == "=" || !after.starts_with(|next: char| next.is_ascii_alphabetic())
            })
        });
        if let Some(mark) = mark.filter(|_| depth == 0) {
            parts.extend(source.get(start..offset));
            offset += mark.len();
            start = offset;
            continue;
        }
        if rest.starts_with("\\begin{") {
            depth += 1;
        } else if rest.starts_with("\\end{") {
            depth -= 1;
        }
        let mut characters = rest.chars();
        let first = characters.next().unwrap_or_default();
        match first {
            '{' => depth += 1,
            '}' => depth -= 1,
            _ => {}
        }
        offset += first.len_utf8();
        if first == '\\' {
            offset += characters.next().map_or(0, char::len_utf8);
        }
    }
    parts.extend(source.get(start..));
    parts
}

/// The formula without space and what aligns, boxes and numbers it.
fn plain(source: &str) -> String {
    let written: String = bare(source)
        .replace("\\,", "")
        .replace("\\;", "")
        .chars()
        .filter(|character| !character.is_whitespace() && *character != '&')
        .collect();
    written.trim_end_matches(['.', ',', ';']).to_string()
}

/// `u_2` or `\sigma_{max}`, which names a thing and says nothing about it.
fn is_bare_sign(plain: &str) -> bool {
    let name = plain.strip_prefix('\\').unwrap_or(plain);
    let base_end = name
        .find(|character: char| !character.is_ascii_alphabetic())
        .unwrap_or(name.len());
    let (base, rest) = name.split_at(base_end);
    let is_one_sign = base.len() == 1 || plain.starts_with('\\');
    let rest = rest.trim_start_matches('\'').trim_end_matches('\'');
    let is_index = rest.is_empty()
        || rest.strip_prefix('_').is_some_and(|index| {
            index
                .chars()
                .all(|character| character.is_alphanumeric() || "{}\\".contains(character))
        });
    is_one_sign && is_index
}

fn overlaps(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

/// How many letters of print it is about as wide as.
fn letters_of(markdown: &str) -> f32 {
    let mut letters = 0.;
    let mut from = 0;
    for formula in formulas(markdown) {
        letters += markdown
            .get(from..formula.range.start)
            .map_or(0, |text| text.chars().count()) as f32;
        let drawn = render_to_svg(&formula.source, MathStyle::Inline, &MathTheme::default());
        letters += drawn.map_or(formula.source.len() as f32 / 2., |it| it.width_em * 2.);
        from = formula.range.end;
    }
    letters + markdown.get(from..).map_or(0, |text| text.chars().count()) as f32
}

/// The paragraphs, items, cells and headings in `range`, without the marks of quotes and lists
/// before them.
fn blocks(text: &str, range: &Range<usize>) -> Vec<Range<usize>> {
    let Some(body) = text.get(range.clone()) else {
        return Vec::new();
    };
    let options = Options::ENABLE_MATH | Options::ENABLE_TABLES;
    let mut blocks: Vec<Range<usize>> = Vec::new();
    let mut open: Option<Range<usize>> = None;
    for (event, place) in Parser::new_ext(body, options).into_offset_iter() {
        match event {
            Event::Start(Tag::Paragraph | Tag::Item | Tag::TableCell | Tag::Heading { .. })
            | Event::End(
                TagEnd::Paragraph | TagEnd::Item | TagEnd::TableCell | TagEnd::Heading(_),
            ) => {
                blocks.extend(open.take());
            }
            Event::Text(_)
            | Event::Code(_)
            | Event::InlineMath(_)
            | Event::DisplayMath(_)
            | Event::Html(_)
            | Event::InlineHtml(_)
            | Event::Start(Tag::Strong | Tag::Emphasis | Tag::Link { .. } | Tag::Image { .. }) => {
                let place = place.start + range.start..place.end + range.start;
                match &mut open {
                    Some(open) => open.end = open.end.max(place.end),
                    None => open = Some(place),
                }
            }
            _ => {}
        }
    }
    blocks.extend(open);
    blocks
}

/// How many lines of 8 mm each part of the working takes when it is written by hand.
fn rows_for_pen(working: &str) -> Vec<usize> {
    let lines = lines(working);
    let theme = MathTheme::default();
    let displayed = || formulas(working).into_iter().filter(|it| it.is_display);
    let mut rows: Vec<usize> = displayed()
        .map(|formula| {
            let height = render_to_svg(&formula.source, MathStyle::Display, &theme)
                .map_or(2., |drawn| drawn.height_em + drawn.depth_em);
            (height * PRINT_POINTS * HAND_TO_PRINT / LINE_POINTS)
                .ceil()
                .max(1.) as usize
        })
        .collect();
    let displayed: Vec<Range<usize>> = displayed().map(|formula| formula.range).collect();
    let mut paragraph = String::new();
    for line in &lines {
        let content = line.content.trim();
        let is_own = content.starts_with(['-', '|', '!', '#'])
            || content.starts_with(|first: char| first.is_ascii_digit());
        if (line.is_blank() || line.is_inside || is_own) && !paragraph.is_empty() {
            rows.push(lines_of_text(&std::mem::take(&mut paragraph)));
        }
        if line.is_blank() || is_table_rule(content) {
            continue;
        }
        if content.starts_with("![") || content.starts_with("<svg") {
            rows.push(LINES_OF_PICTURE);
        } else if line.is_inside {
            // The formulas are counted already, and code goes line by line.
            let is_in_formula = displayed
                .iter()
                .any(|formula| formula.start < line.end && line.start < formula.end);
            if !is_in_formula && !content.starts_with("```") {
                rows.push(1);
            }
        } else {
            paragraph.push_str(content);
            paragraph.push(' ');
        }
    }
    if !paragraph.is_empty() {
        rows.push(lines_of_text(&paragraph));
    }
    let count: usize = rows.iter().sum();
    if count < FEWEST_LINES {
        rows.push(FEWEST_LINES - count);
    }
    rows.into_iter()
        .flat_map(|lines| {
            let whole = std::iter::repeat_n(LINES_TOGETHER, lines / LINES_TOGETHER);
            whole.chain(Some(lines % LINES_TOGETHER).filter(|rest| *rest > 0))
        })
        .collect()
}

fn is_table_rule(content: &str) -> bool {
    content.contains("--") && content.bytes().all(|byte| b"|:- ".contains(&byte))
}

fn lines_of_text(markdown: &str) -> usize {
    (letters_of(markdown) / LETTERS_IN_LINE).ceil().max(1.) as usize
}
