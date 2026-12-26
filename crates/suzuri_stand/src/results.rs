//! What a step finds, so that nothing on the stand says it before it is asked for.

use std::ops::Range;

use pulldown_cmark::{Event, Options, Parser};

use crate::{
    needs::{is_boxed, rows_of},
    steps::{Piece, PieceKind},
};

/// Between two statements of one row.
pub(crate) const APART: [&str; 7] = [
    r"\Rightarrow",
    r"\Longrightarrow",
    r"\Leftrightarrow",
    r"\implies",
    r"\iff",
    r"\qquad",
    r"\quad",
];

/// What a sign is found to be: `u` and `PL/EA`, without spaces and boxes.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Found {
    sign: String,
    value: String,
}

/// What the worked part of a step ends with, and what it sets in a box.
pub(crate) fn results(worked: &[Piece]) -> Vec<Found> {
    let formulas = worked.iter().filter_map(|piece| match &piece.kind {
        PieceKind::Formula(latex) => Some(statements(latex)),
        _ => None,
    });
    let mut formulas = formulas.collect::<Vec<_>>();
    if formulas.is_empty() {
        formulas = worked
            .iter()
            .filter_map(|piece| match &piece.kind {
                PieceKind::Text(text) => Some(text),
                _ => None,
            })
            .flat_map(|text| inline_formulas(text))
            .map(|(_, latex)| statements(&latex))
            .collect();
    }
    let last = formulas.last().and_then(|rows| rows.last()).cloned();
    let boxed = formulas.into_iter().flatten().filter(|(_, boxed)| *boxed);
    let mut found = Vec::new();
    for (parts, _) in boxed.chain(last) {
        if let [sign, .., value] = parts.as_slice() {
            let result = Found {
                sign: sign.clone(),
                value: value.clone(),
            };
            if !found.contains(&result) {
                found.push(result);
            }
        }
    }
    found
}

/// Whether a formula in this text says one of the results.
pub(crate) fn tells(markdown: &str, results: &[Found]) -> bool {
    let mut formulas = inline_formulas(markdown).into_iter();
    formulas.any(|(_, latex)| formula_tells(&latex, results))
}

pub(crate) fn formula_tells(latex: &str, results: &[Found]) -> bool {
    statements(latex).iter().any(|(parts, _)| {
        parts.split_first().is_some_and(|(sign, values)| {
            results
                .iter()
                .any(|result| result.sign == *sign && values.contains(&result.value))
        })
    })
}

/// The text with only the sign left of a formula that says one of the results.
pub(crate) fn without_results(markdown: &str, results: &[Found]) -> String {
    let mut text = markdown.to_string();
    for (range, latex) in inline_formulas(markdown).into_iter().rev() {
        if formula_tells(&latex, results)
            && let Some((sign, _)) = latex.split_once('=')
        {
            text.replace_range(range, &format!("${}$", sign.trim()));
        }
    }
    text
}

pub(crate) fn inline_formulas(markdown: &str) -> Vec<(Range<usize>, String)> {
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

/// What stands between the equals signs of each statement, and whether it is in a box. A row that
/// begins with the sign goes on with what the row above is about.
fn statements(latex: &str) -> Vec<(Vec<String>, bool)> {
    let mut latex = latex.to_string();
    for mark in APART {
        latex = latex.replace(mark, r"\\");
    }
    let mut about = String::new();
    rows_of(&latex)
        .into_iter()
        .zip(latex.split(r"\\"))
        .filter(|(row, _)| !row.is_empty())
        .map(|(row, written)| {
            let mut parts = row.split('=').map(str::to_string).collect::<Vec<_>>();
            if parts.len() > 1 {
                if parts[0].is_empty() {
                    parts[0] = about.clone();
                } else {
                    about = parts[0].clone();
                }
            }
            (parts, is_boxed(written))
        })
        .collect()
}
