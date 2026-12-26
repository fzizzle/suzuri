//! What the note itself says that a step goes on from: the row before it, and the values of the
//! signs that it puts in. For this no second file is needed.

use crate::{
    needs::{Need, NeedContent, NeedKey, caption_of, unboxed},
    results::{APART, Found, formula_tells, inline_formulas, results, tells},
    steps::{Exercise, Piece, PieceKind, Step},
};

/// Blocks of rows. In any other, a new line belongs to a matrix or a case.
const ROWS: [&str; 5] = ["aligned", "align*", "align", "gathered", "split"];
pub(crate) const GREEK: [&str; 40] = [
    "alpha",
    "beta",
    "gamma",
    "delta",
    "epsilon",
    "varepsilon",
    "zeta",
    "eta",
    "theta",
    "vartheta",
    "iota",
    "kappa",
    "lambda",
    "mu",
    "nu",
    "xi",
    "pi",
    "rho",
    "varrho",
    "sigma",
    "tau",
    "upsilon",
    "phi",
    "varphi",
    "chi",
    "psi",
    "omega",
    "Gamma",
    "Delta",
    "Theta",
    "Lambda",
    "Xi",
    "Pi",
    "Sigma",
    "Upsilon",
    "Phi",
    "Psi",
    "Omega",
    "ell",
    "hbar",
];
/// Marks on a sign that make it another one.
const MARKS: [&str; 14] = [
    "bar",
    "hat",
    "tilde",
    "dot",
    "ddot",
    "vec",
    "overline",
    "underline",
    "widehat",
    "widetilde",
    "mathbf",
    "boldsymbol",
    "bm",
    "mathcal",
];
/// Before a formula, these say where something holds and not what a sign is.
const PLACES: [&str; 14] = [
    "at", "for", "when", "if", "where", "until", "from", "to", "en", "à", "pour", "si", "quand",
    "lorsque",
];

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

fn is_a_place(before: &str) -> bool {
    let word = before.split_whitespace().next_back().unwrap_or_default();
    PLACES.contains(&word.to_lowercase().as_str())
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
    let mut plain = unboxed(latex);
    for name in ROWS {
        for command in ["begin", "end"] {
            plain = plain.replace(&format!("\\{command}{{{name}}}"), "");
        }
    }
    let rows = if plain.contains(r"\begin{") {
        vec![plain.as_str()]
    } else {
        for mark in APART {
            plain = plain.replace(mark, r"\\");
        }
        plain.split(r"\\").collect()
    };
    let mut about = String::new();
    rows.into_iter()
        .filter_map(|row| {
            let mut row = row.trim();
            // The space after a row.
            if let Some((_, after)) = row.strip_prefix('[').and_then(|row| row.split_once(']')) {
                row = after;
            }
            let row = row.replace('&', "");
            let row = row.split(r"\tag").next().unwrap_or_default();
            let (left, value) = row.split_once('=')?;
            if !left.trim().is_empty() {
                about = left.trim().to_string();
            }
            let value = value.rsplit('=').next().unwrap_or(value);
            let value = value.trim().trim_end_matches(['.', ',', ';']).trim();
            (!value.is_empty() && !about.is_empty()).then(|| Statement {
                left: about.clone(),
                value: value.to_string(),
            })
        })
        .collect()
}

/// The signs of a formula in their order, each with what stands below it and with its marks.
fn signs(latex: &str) -> Vec<String> {
    let mut signs = Vec::new();
    let mut rest = latex;
    while let Some(first) = rest.chars().next() {
        let mut sign = None;
        if let Some(after) = rest.strip_prefix('\\') {
            let length = after
                .find(|character: char| !character.is_ascii_alphabetic())
                .unwrap_or(after.len());
            if length == 0 {
                rest = after
                    .get(after.chars().next().map_or(0, char::len_utf8)..)
                    .unwrap_or("");
                continue;
            }
            let name = &after[..length];
            rest = after[length..].trim_start();
            if GREEK.contains(&name) {
                sign = Some(name.to_string());
            } else if MARKS.contains(&name) {
                let (inside, after) = next_thing(rest);
                sign = Some(format!("{name} {}", signs_joined(inside)));
                rest = after;
            } else if name.starts_with("text") || matches!(name, "mathrm" | "operatorname") {
                rest = next_thing(rest).1;
            }
        } else {
            rest = &rest[first.len_utf8()..];
            if first.is_alphabetic() {
                sign = Some(first.to_string());
            }
        }
        let Some(mut sign) = sign else { continue };
        loop {
            let after = rest.trim_start();
            if let Some(after) = after.strip_prefix('\'') {
                sign.push('\'');
                rest = after;
            } else if let Some(after) = after.strip_prefix('_') {
                let (below, after) = next_thing(after);
                sign.push('_');
                sign.extend(below.chars().filter(|character| !character.is_whitespace()));
                rest = after;
            } else {
                break;
            }
        }
        signs.push(sign);
    }
    signs
}

fn signs_joined(latex: &str) -> String {
    latex.split_whitespace().collect()
}

/// What is inside the braces that come next, or the one sign there, and what follows it.
fn next_thing(latex: &str) -> (&str, &str) {
    let latex = latex.trim_start();
    if let Some(inside) = latex.strip_prefix('{') {
        let mut open = 0;
        for (at, character) in latex.char_indices() {
            match character {
                '{' => open += 1,
                '}' => open -= 1,
                _ => {}
            }
            if open == 0 {
                return (&latex[1..at], &latex[at + 1..]);
            }
        }
        return (inside, "");
    }
    let end = match latex.strip_prefix('\\') {
        Some(name) => {
            1 + name
                .find(|character: char| !character.is_ascii_alphabetic())
                .unwrap_or(name.len())
        }
        None => latex.chars().next().map_or(0, char::len_utf8),
    };
    latex.split_at(end.min(latex.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn test_signs_with_what_belongs_to_them() {
        for (latex, expected) in [
            (r"E I\,w(x)", vec!["E", "I", "w", "x"]),
            (r"\frac{q_0 L^{2}}{24 C_{1}}", vec!["q_0", "L", "C_1"]),
            (
                r"\bar{u}_{r} + \sigma' \mathrm{d}t",
                vec!["bar u_r", "sigma'", "t"],
            ),
            (r"3\,\text{kN} \cdot \sin\varphi", vec!["varphi"]),
        ] {
            assert_eq!(signs(latex), expected, "{latex}");
        }
    }
}
