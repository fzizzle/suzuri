//! What the note itself says that a step goes on from: the row before it, and the values of the
//! signs that it puts in. For this no second file is needed.

use crate::{
    needs::{Need, NeedContent, NeedKey, caption_of},
    results::{Found, formula_tells, inline_formulas, results, tells},
    statements::{self, is_a_place, signs},
    steps::{Exercise, Piece, PieceKind, Step},
};

/// `EI w` and `q x / 24`, as they are written, of one row.
#[derive(Clone, Debug, PartialEq)]
struct Statement {
    left: String,
    value: String,
}

/// What this step goes on from, each with its place in the note: first the row, and then what it
/// puts into that row.
pub(crate) fn goes_on_from(exercise: &Exercise, step: usize) -> Vec<(Need, usize)> {
    let this = &exercise.steps[step];
    let found = results(&this.worked);
    let mut needs = Vec::new();
    let row = row_before(exercise, step);
    if let Some((earlier, piece, statement)) = &row {
        needs.push(need_of(exercise, *earlier, *piece, statement, &found));
    } else {
        needs.extend(table_before(exercise, step, &found));
    }
    let mut lines: Vec<(usize, usize, String)> = Vec::new();
    for sign in signs_put_in(this, row.as_ref().map(|(_, _, statement)| statement)) {
        let Some((earlier, piece, statement)) = value_before(exercise, step, &sign) else {
            continue;
        };
        match &exercise.steps[earlier].worked.get(piece) {
            Some(Piece {
                kind: PieceKind::Formula(_),
                ..
            }) => needs.push(need_of(exercise, earlier, piece, &statement, &found)),
            _ => {
                let place = pieces(&exercise.steps[earlier])
                    .nth(piece)
                    .map_or(0, |piece| piece.range.start);
                let line = format!("${} = {}$", statement.left, statement.value);
                lines.push((earlier, place, line));
            }
        }
    }
    // Values that one step says in words are one thing to read.
    lines.sort();
    for same in lines.chunk_by(|a, b| a.0 == b.0) {
        let (earlier, place, _) = &same[0];
        let lines = same.iter().map(|(_, _, line)| line.clone());
        let lines = lines.collect::<Vec<_>>();
        needs.push((
            Need {
                key: NeedKey::Taken(*place),
                with_result: lines
                    .iter()
                    .any(|line| formula_tells(line.trim_matches('$'), &found)),
                content: NeedContent::Lines(lines),
                caption: caption_of(&exercise.steps[*earlier]),
            },
            *place,
        ));
    }
    needs
}

/// The table that the step right before this one ends with, as far as this step uses it: the
/// columns with one of its signs, and the first one, which says what the rows are.
fn table_before(exercise: &Exercise, step: usize, found: &[Found]) -> Option<(Need, usize)> {
    let from = &exercise.steps[step.checked_sub(1)?];
    let mut worked = from.worked.iter();
    let table = worked.rfind(|piece| !matches!(piece.kind, PieceKind::Text(_)))?;
    let PieceKind::Table(rows) = &table.kind else {
        return None;
    };
    let this = &exercise.steps[step];
    let words = words_of(this).flat_map(inline_formulas);
    let mut used = words
        .flat_map(|(_, latex)| signs(&latex))
        .collect::<Vec<_>>();
    used.extend(this.worked.iter().filter_map(formula).flat_map(signs));
    let is_used = |column: &usize| {
        rows.iter()
            .filter_map(|row| row.get(*column))
            .flat_map(|cell| inline_formulas(cell))
            .any(|(_, latex)| signs(&latex).iter().any(|sign| used.contains(sign)))
    };
    let widest = rows.iter().map(Vec::len).max()?;
    let columns = (1..widest).filter(is_used).collect::<Vec<_>>();
    if columns.is_empty() {
        return None;
    }
    let cells = |row: &Vec<String>| {
        let columns = std::iter::once(&0).chain(&columns);
        columns
            .map(|column| row.get(*column).cloned().unwrap_or_default())
            .collect::<Vec<_>>()
    };
    let rows = rows.iter().map(cells).collect::<Vec<_>>();
    let place = table.range.start;
    let need = Need {
        key: NeedKey::Taken(place),
        with_result: rows.iter().flatten().any(|cell| tells(cell, found)),
        content: NeedContent::Table(rows),
        caption: caption_of(from),
    };
    Some((need, place))
}

/// What a step says before its result, with its title at the end.
fn words_of(step: &Step) -> impl Iterator<Item = &str> {
    let said = step.say.iter().filter_map(|piece| match &piece.kind {
        PieceKind::Text(text) => Some(text.as_str()),
        _ => None,
    });
    said.chain([step.title.as_str()])
}

fn need_of(
    exercise: &Exercise,
    earlier: usize,
    piece: usize,
    statement: &Statement,
    found: &[Found],
) -> (Need, usize) {
    let from = &exercise.steps[earlier];
    let place = from.worked[piece].range.start;
    let shown = format!("{} = {}", statement.left, statement.value);
    // A formula of one row goes over as it is.
    let whole = match &from.worked[piece].kind {
        PieceKind::Formula(latex) if statements(latex).len() == 1 => Some(latex),
        _ => None,
    };
    let need = Need {
        key: match whole {
            Some(_) => NeedKey::Found(earlier, piece),
            None => NeedKey::Taken(place),
        },
        with_result: formula_tells(&shown, found),
        content: NeedContent::Formula(whole.cloned().unwrap_or(shown)),
        caption: caption_of(from),
    };
    (need, place)
}

/// The last row before this step that is about what the first row of the step is about: `w` in
/// `EI w = …` and in `w = …`.
fn row_before(exercise: &Exercise, step: usize) -> Option<(usize, usize, Statement)> {
    let first = exercise.steps[step].worked.iter().find_map(formula)?;
    let about = signs(without_arguments(&statements(first).first()?.left));
    if about.is_empty() {
        return None;
    }
    let steps = exercise.steps[..step].iter().enumerate().rev();
    steps
        .flat_map(|(earlier, from)| {
            let pieces = from.worked.iter().enumerate().rev();
            pieces.map(move |(piece, from)| (earlier, piece, from))
        })
        .find_map(|(earlier, piece, from)| {
            let rows = statements(formula(from)?);
            let row = rows.into_iter().rfind(|row| {
                let other = signs(without_arguments(&row.left));
                !other.is_empty() && (other.ends_with(&about) || about.ends_with(&other))
            })?;
            Some((earlier, piece, row))
        })
}

/// The signs of the row before that are gone at the end of the step, and those its words name.
fn signs_put_in(step: &Step, row: Option<&Statement>) -> Vec<String> {
    let rows = step
        .worked
        .iter()
        .filter_map(formula)
        .flat_map(statements)
        .collect::<Vec<_>>();
    let Some(last) = rows.last() else {
        return Vec::new();
    };
    let end = signs(&last.value);
    let mut put_in = row.map_or(Vec::new(), |row| signs(&row.value));
    put_in.retain(|sign| !end.contains(sign));
    for words in words_of(step) {
        for (_, latex) in inline_formulas(words) {
            if let [sign] = signs(&latex).as_slice()
                && rows.iter().any(|row| signs(&row.value).contains(sign))
            {
                put_in.push(sign.clone());
            }
        }
    }
    // What the row is a function of, or about, has no value there.
    let about = rows.iter().chain(row).flat_map(|row| signs(&row.left));
    let about = about.collect::<Vec<_>>();
    put_in.retain(|sign| !about.contains(sign));
    let mut seen = Vec::new();
    for sign in put_in {
        if !seen.contains(&sign) {
            seen.push(sign);
        }
    }
    seen
}

/// Where an earlier step says what this sign is, if it says only one thing: the step and the
/// piece, counted through [`pieces`].
fn value_before(exercise: &Exercise, step: usize, sign: &str) -> Option<(usize, usize, Statement)> {
    let mut found: Option<(usize, usize, Statement)> = None;
    for (earlier, from) in exercise.steps[..step].iter().enumerate() {
        for (index, piece) in pieces(from).enumerate() {
            let said = match &piece.kind {
                PieceKind::Formula(latex) => statements(latex),
                PieceKind::Text(text) => inline_formulas(text)
                    .into_iter()
                    .filter(|(range, _)| !is_a_place(&text[..range.start]))
                    .flat_map(|(_, latex)| statements(&latex))
                    .collect(),
                _ => continue,
            };
            // A formula says it in its last row.
            let Some(said) = said.into_iter().rfind(|row| is_only(&row.left, sign)) else {
                continue;
            };
            let is_text = matches!(piece.kind, PieceKind::Text(_));
            let is_other = found
                .as_ref()
                .is_some_and(|(_, _, other)| is_text && other.value != said.value);
            if is_other {
                return None;
            }
            found = Some((earlier, index, said));
        }
    }
    found
}

/// The worked pieces first, so that their numbers are the same as in [`Step::worked`].
fn pieces(step: &Step) -> impl Iterator<Item = &Piece> {
    step.worked.iter().chain(&step.say)
}

fn formula(piece: &Piece) -> Option<&str> {
    match &piece.kind {
        PieceKind::Formula(latex) => Some(latex),
        _ => None,
    }
}

/// Whether this is the sign alone, or as a function of something.
fn is_only(left: &str, sign: &str) -> bool {
    signs(without_arguments(left)) == [sign]
}

/// `EI w` of `EI w(x)`.
fn without_arguments(left: &str) -> &str {
    let left = left.trim();
    match left.split_once('(') {
        Some((before, _)) if left.ends_with(')') => before,
        _ => left,
    }
}

fn statements(latex: &str) -> Vec<Statement> {
    let statements = statements::statements(latex);
    let said = statements.iter().filter_map(|statement| {
        let (left, value) = statement.result()?;
        Some(Statement {
            left: left.to_string(),
            value: value.to_string(),
        })
    });
    said.collect()
}
