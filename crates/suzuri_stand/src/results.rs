//! What a step finds, so that nothing on the stand says it before it is asked for.

use std::ops::Range;

use pulldown_cmark::{Event, Options, Parser};

use crate::{
    before::{number_at, sign_of_cell},
    needs::unboxed,
    statements::{Left, Statement, is_a_place, is_number, is_same_value, statements, trimmed},
    steps::{Piece, PieceKind},
};

/// What a sign is found to be: `u` and `PL/EA`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Found {
    pub left: Left,
    pub value: String,
}

/// What the worked part of a step finds: of each thing it is about the last that it says, and
/// what it sets in a box.
pub(crate) fn results(worked: &[Piece]) -> Vec<Found> {
    let mut said = Vec::new();
    let mut about = String::new();
    for piece in worked {
        let PieceKind::Formula(latex) = &piece.kind else {
            about.clear();
            continue;
        };
        for mut statement in statements(latex) {
            // The next display can start with the equals sign of the preceding one.
            if let [left, _, ..] = statement.sides.as_mut_slice() {
                if left.is_empty() {
                    if !crate::fault::is(1) {
                        left.clone_from(&about);
                    }
                } else {
                    about.clone_from(left);
                }
            }
            said.push(statement);
        }
    }
    if said.is_empty() {
        said = worked
            .iter()
            .filter_map(|piece| match &piece.kind {
                PieceKind::Text(text) => Some(text),
                _ => None,
            })
            .flat_map(|text| equations(text))
            .flat_map(|(_, latex)| statements(&latex))
            .collect();
    }
    let said = said.iter().filter_map(|statement| {
        let (left, value) = statement.result()?;
        let found = Found {
            left: Left::new(left),
            value: value.to_string(),
        };
        Some((found, statement.is_boxed))
    });
    let said = said.collect::<Vec<_>>();
    let mut results = worked
        .iter()
        .filter_map(|piece| match &piece.kind {
            PieceKind::Table(rows) if !crate::fault::is(3) => Some(table_results(rows)),
            _ => None,
        })
        .flatten()
        .collect::<Vec<_>>();
    for (index, (found, is_boxed)) in said.iter().enumerate() {
        let is_last = !said[index + 1..]
            .iter()
            .any(|(other, _)| other.left.is(&found.left));
        if (*is_boxed || is_last) && !results.contains(found) {
            results.push(found.clone());
        }
    }
    results
}

/// A column can give the sign once at the top and the values in the rows below it.
pub(crate) fn table_results(rows: &[Vec<String>]) -> Vec<Found> {
    let Some((head, rows)) = rows.split_first() else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for row in rows {
        let mut sign_in_row = None;
        for (title, cell) in head.iter().zip(row) {
            if let Some(sign) = sign_of_cell(cell) {
                sign_in_row = Some(sign);
            }
            let formulas = inline_formulas(cell);
            for (_, latex) in &formulas {
                for statement in statements(latex) {
                    if let Some((left, value)) = statement.result() {
                        found.push(Found {
                            left: Left::new(left),
                            value: value.to_string(),
                        });
                    }
                }
            }
            let value = match formulas.as_slice() {
                [(_, value)] => value.as_str(),
                [] => number_at(cell),
                _ => continue,
            };
            if !is_number(value) {
                continue;
            }
            // The sign can stand over the value or to its left.
            let heading = inline_formulas(title);
            let sign = match heading.as_slice() {
                [(_, sign)] => Some(sign),
                _ => sign_in_row.as_ref(),
            };
            if let Some(sign) = sign {
                found.push(Found {
                    left: Left::new(sign),
                    value: value.to_string(),
                });
            }
        }
    }
    found
}

pub(crate) fn table_tells(rows: &[Vec<String>], results: &[Found]) -> bool {
    table_results(rows).iter().any(|cell| {
        results
            .iter()
            .any(|result| cell.left.is(&result.left) && is_same_value(&cell.value, &result.value))
    }) || rows.iter().flatten().any(|cell| tells(cell, results))
}

/// The things that a step says the value of anywhere under its first result, also in words.
pub(crate) fn finds(worked: &[Piece]) -> Vec<Left> {
    let mut finds = Vec::new();
    for piece in worked {
        match &piece.kind {
            PieceKind::Formula(latex) => finds.extend(lefts(&statements(latex))),
            PieceKind::Text(text) => finds.extend(
                inline_formulas(text)
                    .into_iter()
                    .filter(|(range, _)| !is_a_place(&text[..range.start]))
                    .flat_map(|(_, latex)| lefts(&statements(&latex))),
            ),
            PieceKind::Table(rows) => {
                // What the columns are found for, and what the cells say themselves.
                finds.extend(table_results(rows).into_iter().map(|found| found.left));
                let head = rows.first().into_iter().flatten();
                let head = head.flat_map(|cell| inline_formulas(cell));
                finds.extend(head.map(|(_, latex)| Left::new(&latex)));
                let cells = rows.iter().skip(1).flatten();
                let cells = cells.flat_map(|cell| inline_formulas(cell));
                finds.extend(cells.flat_map(|(_, latex)| lefts(&statements(&latex))));
            }
            _ => {}
        }
    }
    finds
}

/// The signs that stand between two equals signs of a step: `F` in `N = F = 12`. That says their
/// value too, if the step does not only put it in.
pub(crate) fn passes(worked: &[Piece]) -> Vec<String> {
    let formulas = worked.iter().filter_map(|piece| match &piece.kind {
        PieceKind::Formula(latex) => Some(statements(latex)),
        _ => None,
    });
    let sides = formulas.flatten().filter_map(|statement| {
        let (_, sides) = statement.sides.split_last()?;
        Some(sides.get(1..)?.to_vec())
    });
    let lefts = sides.flatten().map(|side| Left::new(&side));
    lefts
        .filter(|left| left.signs.len() == 1)
        .flat_map(|left| left.signs)
        .collect()
}

type InlineFormula = (Range<usize>, String);

/// Read the formulas of a sentence together. A stop inside a formula belongs
/// to the text on either side, but cannot cut that formula in two.
pub(crate) fn by_sentence<'a>(
    text: &'a str,
    mut formulas: &'a [InlineFormula],
) -> impl Iterator<Item = (&'a str, &'a [InlineFormula])> {
    let mut stops = text
        .match_indices(['.', '?'])
        .map(|(at, _)| at)
        .filter(|at| matches!(text.as_bytes().get(at + 1), Some(b' ' | b'\n')))
        .peekable();
    let mut start = 0;
    std::iter::from_fn(move || {
        let (first, _) = formulas.first()?;
        while let Some(at) = stops.next_if(|at| *at < first.start) {
            start = at + 2;
        }
        let from = start;
        while let Some(at) = stops.next_if(|at| *at < first.end) {
            start = at + 2;
        }
        let end = stops.peek().map_or(text.len(), |at| at + 1);
        let count = if from == start {
            formulas
                .iter()
                .take_while(|(range, _)| range.end <= end)
                .count()
        } else {
            1
        };
        let (here, rest) = formulas.split_at(count);
        formulas = rest;
        Some((&text[from..end], here))
    })
}

fn lefts(statements: &[Statement]) -> Vec<Left> {
    let said = statements.iter().filter_map(Statement::result);
    said.map(|(left, _)| Left::new(left)).collect()
}

/// A sign may stand alone between dollars, followed by its value in words
/// or in another formula. Read both parts together when checking answers.
fn equations(markdown: &str) -> Vec<(Range<usize>, String)> {
    let mut formulas = inline_formulas(markdown).into_iter().peekable();
    let mut equations = Vec::new();
    let mut start = 0;
    while let Some((mut range, mut latex)) = formulas.next() {
        equations.extend(in_words(markdown, start..range.start));
        if let Some(after) = markdown[range.end..].trim_start().strip_prefix('=') {
            let after = after.trim_start();
            let at = markdown.len() - after.len();
            if let Some((value, right)) = formulas.next_if(|(next, _)| next.start == at) {
                range.end = value.end;
                latex = format!("{latex} = {right}");
            } else {
                let number = number_at(after).trim_end_matches([',', '.']);
                if !number.is_empty() && after.starts_with(number) {
                    range.end = at + number.len();
                    latex = format!("{latex} = {number}");
                }
            }
        }
        start = range.end;
        equations.push((range, latex));
    }
    equations.extend(in_words(markdown, start..markdown.len()));
    equations
}

/// A single sign and a number can both be plain text, as in "Find D. (D = 385 mm)".
fn in_words(markdown: &str, gap: Range<usize>) -> impl Iterator<Item = (Range<usize>, String)> {
    let words = &markdown[gap.clone()];
    words.match_indices('=').filter_map(move |(at, _)| {
        if crate::fault::is(14) {
            return None;
        }
        let before = words[..at].trim_end();
        let sign = before
            .rsplit(|c: char| !c.is_alphanumeric() && c != '_')
            .next()?;
        if sign.chars().count() != 1 || !sign.starts_with(char::is_alphabetic) {
            return None;
        }
        let after = words[at + 1..].trim_start();
        let number = number_at(after).trim_end_matches([',', '.']);
        if number.is_empty() || !after.starts_with(number) {
            return None;
        }
        let range = gap.start + before.len() - sign.len()..gap.end - after.len() + number.len();
        Some((range.clone(), markdown[range].to_string()))
    })
}

/// Whether a formula in this text says one of the results.
pub(crate) fn tells(markdown: &str, results: &[Found]) -> bool {
    let mut formulas = equations(markdown).into_iter();
    formulas.any(|(_, latex)| formula_tells(&latex, results))
}

pub(crate) fn formula_tells(latex: &str, results: &[Found]) -> bool {
    if results.is_empty() {
        return false;
    }
    // Parse the formula just once, however many steps follow it.
    statements(latex)
        .iter()
        .any(|statement| matching(statement, results).is_some())
}

/// The first relation followed by an answer, e.g. the second in D = 5 * 77 = 385.
fn matching(statement: &Statement, results: &[Found]) -> Option<usize> {
    let (left, values) = statement.sides.split_first()?;
    let left = Left::new(left);
    values.iter().position(|value| {
        results.iter().any(|result| {
            left.is(&result.left) && is_same_value(nominal(value), nominal(&result.value))
        })
    })
}

fn nominal(value: &str) -> &str {
    value
        .split_once(r"\pm")
        .or_else(|| value.split_once('±'))
        .filter(|(before, _)| is_number(before))
        .map_or(value, |(before, _)| before)
}

#[derive(Clone, Copy)]
pub(crate) enum Wording {
    Title,
    QuietLine,
    Statement,
}

/// A proof names its target in the statement. This applies only to the
/// formula introduced by these words, not to the rest of the paragraph.
pub(crate) fn asks_to_show(before: &str) -> bool {
    let before =
        before.trim_end_matches(|c: char| c.is_whitespace() || matches!(c, ':' | '*' | '_'));
    let mut words = before
        .split_whitespace()
        .rev()
        .take(2)
        .map(|word| word.trim_matches(['*', '_']).to_lowercase());
    match words.next().as_deref() {
        Some("prove" | "verify" | "vérifier" | "verifier") => true,
        Some("that") => matches!(
            words.next().as_deref(),
            Some("show" | "prove" | "verify" | "check")
        ),
        Some("que") => matches!(
            words.next().as_deref(),
            Some("montrer" | "vérifier" | "verifier")
        ),
        _ => false,
    }
}

pub(crate) fn without_results(markdown: &str, results: &[Found], wording: Wording) -> String {
    let mut text = markdown.to_string();
    for (range, mut latex) in equations(markdown).into_iter().rev() {
        if !crate::fault::is(12)
            && matches!(wording, Wording::Statement)
            && asks_to_show(&markdown[..range.start])
        {
            continue;
        }
        let question = !matches!(wording, Wording::Title);
        if hide_formula(&mut latex, results, question) {
            let dollars = if markdown[range.clone()].starts_with("$$") {
                "$$"
            } else if markdown[range.clone()].starts_with('$') {
                "$"
            } else {
                ""
            };
            text.replace_range(range, &format!("{dollars}{latex}{dollars}"));
        }
    }
    text
}

/// Work backwards in the original source so the other statements, spacing and
/// alignment marks stay as written. Removing boxes leaves byte offsets intact.
pub(crate) fn hide_formula(latex: &mut String, results: &[Found], question: bool) -> bool {
    if results.is_empty() {
        return false;
    }
    let mut changed = false;
    let mut plain = None;
    for statement in statements(latex).iter().rev() {
        let Some(first) = matching(statement, results) else {
            continue;
        };
        let source = plain.get_or_insert_with(|| unboxed(latex));
        if !question && !statement.is_boxed {
            if crate::fault::is(19)
                && statement
                    .relations
                    .first()
                    .is_some_and(|r| r.start > 0 && latex[..r.start].contains(','))
            {
                continue;
            }
            let from = source[..statement.relations[0].start].trim_end().len();
            latex.replace_range(from..statement.end, "");
        } else {
            // A chain can repeat the answer in another unit. Blank each value
            // separately so its box and unit are left in place.
            let mut end = statement.end;
            let relations = if crate::fault::is(11) {
                &statement.relations[first..first + 1]
            } else {
                &statement.relations[first..]
            };
            for relation in relations.iter().rev() {
                if let Some(right) = source.get(relation.end..end) {
                    if crate::fault::is(10) {
                        latex.replace_range(relation.end..end, "?");
                    } else {
                        let value = without_unit(right);
                        let start = relation.end + right.find(value).unwrap_or_default();
                        latex.replace_range(start..start + value.len(), "?");
                    }
                }
                end = relation.start;
            }
        }
        changed = true;
    }
    changed
}

/// Leave the unit and tolerance alone when the part before them is the value.
fn without_unit(right: &str) -> &str {
    let value = trimmed(right);
    if crate::fault::is(8) {
        return value;
    }
    for (at, _) in value.match_indices(['\\', '±']) {
        let suffix = &value[at..];
        if [r"\text", r"\mathrm", r"\pm", "±"]
            .iter()
            .any(|mark| suffix.starts_with(mark))
            && is_same_value(&value[..at], nominal(value))
        {
            return trimmed(&value[..at]);
        }
    }
    value
}

pub(crate) fn inline_formulas(markdown: &str) -> Vec<InlineFormula> {
    Parser::new_ext(markdown, Options::ENABLE_MATH)
        .into_offset_iter()
        .filter_map(|(event, range)| match event {
            Event::InlineMath(latex) | Event::DisplayMath(latex) => {
                Some((range, latex.to_string()))
            }
            _ => None,
        })
        .collect()
}
