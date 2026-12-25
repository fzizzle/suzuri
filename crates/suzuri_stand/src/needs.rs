//! What a step needs from elsewhere, as far as the second file of the note says
//! so. Without that file, and where it says nothing, there is nothing.

#[cfg(test)]
mod tests;

use std::{collections::HashSet, ops::Range};

use serde::Deserialize;
use suzuri_study::{Row, Study, read};

use crate::steps::{Block, Exercise, Piece, PieceKind, Step, blocks};

/// More than this is another page to read.
const MOST: usize = 3;

/// The commands that only set a box around what they are given, each with how
/// many arguments stand before that.
const BOXES: [(&str, usize); 5] = [
    ("boxed", 0),
    ("fbox", 0),
    ("bbox", 0),
    ("colorbox", 1),
    ("fcolorbox", 2),
];

/// Tells whether two steps need the same thing, in the order things stand in.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum NeedKey {
    /// What was found in a step: its place, and that of the piece in
    /// [`Step::worked`].
    Found(usize, usize),
    /// A formula of the formula book.
    Formula(String),
    /// Signs with their values, as places in the list of names.
    Given(Vec<usize>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Need {
    pub key: NeedKey,
    pub content: NeedContent,
    pub caption: String,
    /// It would give the result away, so it comes with it.
    pub with_result: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum NeedContent {
    /// LaTeX.
    Formula(String),
    /// Lines of Markdown.
    Lines(Vec<String>),
}

#[derive(Default, Deserialize)]
struct File {
    #[serde(default)]
    beside: Vec<Beside>,
}

/// What the second file lays beside a place of the note.
#[derive(Deserialize)]
struct Beside {
    at: String,
    nth: Option<[usize; 2]>,
    book: Option<String>,
    formula: Option<String>,
}

/// What each step of the exercise needs.
pub fn needs(note: &str, file: &str, exercise: &Exercise) -> Vec<Vec<Need>> {
    let study = read(note, file);
    // What a row says the value of is the same with a box around it.
    let out_of_boxes = read(&unboxed(note), &rows_unboxed(file));
    let file = file.strip_prefix('\u{feff}').unwrap_or(file);
    let file = serde_json::from_str::<File>(file).unwrap_or_default();
    let blocks = blocks(note);
    let signs = exercise
        .steps
        .iter()
        .map(|step| Signs::of(step, &out_of_boxes))
        .collect::<Vec<_>>();
    (0..exercise.steps.len())
        .map(|step| {
            let mut found = rows_before(exercise, step, &study);
            found.extend(from_book(&exercise.steps[step], &file.beside, &blocks));
            found.extend(signs_before(exercise, step, &signs));
            found.extend(given(step, &signs, &study));
            let mut seen = HashSet::new();
            found.retain(|need| seen.insert(need.key.clone()));
            found.truncate(MOST);
            found.sort_by(|a, b| a.key.cmp(&b.key));
            found
        })
        .collect()
}

/// The signs of the list that a step has, by their places in it.
struct Signs {
    used: Vec<usize>,
    /// What stands alone to the left of an equals sign in the result, with the
    /// piece it is in.
    found: Vec<(usize, usize)>,
}

impl Signs {
    fn of(step: &Step, study: &Study) -> Self {
        let mut signs = Self {
            used: Vec::new(),
            found: Vec::new(),
        };
        for formula in &study.formulas {
            if !step.range.contains(&formula.range.start) {
                continue;
            }
            let piece = piece_at(step, formula.range.start);
            for row in &formula.rows {
                let left = left_sign(row, &formula.source, |range| formula.in_source(range));
                signs
                    .found
                    .extend(left.filter(|_| formula.display).zip(piece));
                let used = row.marks.iter().filter_map(|mark| mark.entry);
                signs.used.extend(used.filter(|entry| Some(*entry) != left));
            }
        }
        signs
    }

    fn finds(&self, sign: usize) -> bool {
        self.found.iter().any(|(found, _)| *found == sign)
    }
}

/// The sign that a row says the value of: `N` in "N(x) = …" and not in "N + P = 0".
fn left_sign(
    row: &Row,
    source: &str,
    in_source: impl Fn(&Range<usize>) -> Range<usize>,
) -> Option<usize> {
    let equals = row.equals.as_ref()?;
    // Only the mark of a column may stand before it.
    let is_first = |start: usize| {
        let before = source.get(in_source(&(row.range.start..start)));
        before.is_some_and(|before| {
            before
                .chars()
                .all(|character| character.is_whitespace() || character == '&')
        })
    };
    let mark = row.marks.iter().find(|mark| {
        mark.entry.is_some() && mark.range.end <= equals.start && is_first(mark.range.start)
    })?;
    let between = source.get(in_source(&(mark.range.end..equals.start)))?;
    let between =
        between.trim_matches(|character: char| character.is_whitespace() || character == '&');
    let is_alone = between.is_empty() || (between.starts_with('(') && between.ends_with(')'));
    mark.entry.filter(|_| is_alone)
}

/// `latex` with its boxes blanked, and the dollars in which a box of text holds
/// its formula. Every place stays where it is.
fn unboxed(latex: &str) -> String {
    let mut plain = latex.as_bytes().to_vec();
    let mut blank = |range: Range<usize>| {
        for byte in plain.get_mut(range).into_iter().flatten() {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
    };
    for (start, _) in latex.match_indices('\\') {
        let after = &latex[start + 1..];
        let length = after
            .find(|character: char| !character.is_ascii_alphabetic())
            .unwrap_or(after.len());
        let Some((_, arguments)) = BOXES.iter().find(|(name, _)| *name == &after[..length]) else {
            continue;
        };
        let mut at = start + 1 + length;
        let options = latex[at..].trim_start().strip_prefix('[');
        if let Some((_, rest)) = options.and_then(|options| options.split_once(']')) {
            at = latex.len() - rest.len();
        }
        let Some(at) = (0..*arguments).try_fold(at, |at, _| Some(group(latex, at)?.end)) else {
            continue;
        };
        let Some(group) = group(latex, at) else {
            continue;
        };
        let inside = group.start + 1..group.end - 1;
        blank(start..inside.start);
        blank(inside.end..group.end);
        let held = latex[inside.clone()].trim();
        if held.len() > 1 && held.starts_with('$') && held.ends_with('$') {
            let first = inside.start + latex[inside.clone()].find('$').unwrap_or_default();
            let last = inside.start + latex[inside].rfind('$').unwrap_or_default();
            blank(first..first + 1);
            blank(last..last + 1);
        }
    }
    String::from_utf8(plain).unwrap_or_else(|_| latex.to_string())
}

/// Where the `{…}` stands that comes next after `at`, with its braces.
fn group(latex: &str, at: usize) -> Option<Range<usize>> {
    let rest = latex.get(at..)?.trim_start();
    let start = latex.len() - rest.len();
    if !rest.starts_with('{') {
        return None;
    }
    let mut depth = 0;
    let mut characters = rest.char_indices();
    while let Some((offset, character)) = characters.next() {
        match character {
            '\\' => {
                characters.next();
            }
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(start..start + offset + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// The second file with the boxes of its rows blanked, so that each still finds
/// its row in a note without them.
fn rows_unboxed(file: &str) -> String {
    let written = file.strip_prefix('\u{feff}').unwrap_or(file);
    let Ok(mut value) = serde_json::from_str::<serde_json::Value>(written) else {
        return file.to_string();
    };
    let rows = value.get_mut("rows").and_then(|rows| rows.as_array_mut());
    for entry in rows.into_iter().flatten() {
        if let Some(row) = entry.get_mut("row")
            && let Some(latex) = row.as_str()
        {
            *row = unboxed(latex).into();
        }
    }
    value.to_string()
}

fn piece_at(step: &Step, place: usize) -> Option<usize> {
    step.worked
        .iter()
        .position(|piece| piece.range.contains(&place))
}

fn found_in(exercise: &Exercise, step: usize, piece: usize) -> Option<Need> {
    let from = &exercise.steps[step];
    let PieceKind::Formula(latex) = &from.worked.get(piece)?.kind else {
        return None;
    };
    let name = if from.label.is_empty() {
        &from.title
    } else {
        from.label.trim_end_matches('.')
    };
    Some(Need {
        key: NeedKey::Found(step, piece),
        content: NeedContent::Formula(latex.clone()),
        caption: format!("from {name}"),
        with_result: false,
    })
}

/// Lines of earlier steps that a row of this one comes from.
fn rows_before(exercise: &Exercise, step: usize, study: &Study) -> Vec<Need> {
    let place = |formula: usize| {
        study
            .formulas
            .get(formula)
            .map(|formula| formula.range.start)
    };
    study
        .steps
        .iter()
        .filter(|row| {
            place(row.to.formula)
                .is_some_and(|place| piece_at(&exercise.steps[step], place).is_some())
        })
        .filter_map(|row| {
            let from = place(row.from.formula)?;
            let (earlier, piece) = exercise.steps[..step]
                .iter()
                .enumerate()
                .find_map(|(earlier, step)| Some((earlier, piece_at(step, from)?)))?;
            found_in(exercise, earlier, piece)
        })
        .collect()
}

/// The lines in which earlier steps found a sign that this one has, the last
/// one for each sign.
fn signs_before(exercise: &Exercise, step: usize, signs: &[Signs]) -> Vec<Need> {
    signs[step]
        .used
        .iter()
        .filter_map(|sign| {
            let (earlier, piece) =
                signs[..step]
                    .iter()
                    .enumerate()
                    .rev()
                    .find_map(|(earlier, signs)| {
                        let (_, piece) = signs.found.iter().rfind(|(found, _)| found == sign)?;
                        Some((earlier, *piece))
                    })?;
            found_in(exercise, earlier, piece)
        })
        .collect()
}

/// The signs with a value that no step has to find.
fn given(step: usize, signs: &[Signs], study: &Study) -> Option<Need> {
    let mut entries = signs[step].used.clone();
    entries.sort_unstable();
    entries.dedup();
    entries.retain(|entry| {
        let is_sign = study
            .names
            .get(*entry)
            .is_some_and(|name| name.value.is_some() && !name.written.starts_with('@'));
        is_sign && !signs.iter().any(|signs| signs.finds(*entry))
    });
    let lines = entries
        .iter()
        .filter_map(|entry| {
            let name = study.names.get(*entry)?;
            let value = name.value.as_ref()?;
            let formula = value
                .strip_prefix('$')
                .and_then(|value| value.strip_suffix('$'))
                .filter(|value| !value.contains('$'));
            Some(match formula {
                Some(value) => format!("${} = {value}$", name.written),
                None => format!("${}$ = {value}", name.written),
            })
        })
        .collect::<Vec<_>>();
    let caption = match entries.as_slice() {
        [] => return None,
        [only] => study.names.get(*only)?.means.clone(),
        _ => "given".to_string(),
    };
    Some(Need {
        key: NeedKey::Given(entries),
        content: NeedContent::Lines(lines),
        caption,
        with_result: false,
    })
}

fn from_book(step: &Step, beside: &[Beside], blocks: &[Block]) -> Vec<Need> {
    beside
        .iter()
        .filter_map(|beside| {
            let formula = beside.formula.as_ref()?;
            let place = place_of(beside, blocks)?;
            if !step.range.contains(&place) {
                return None;
            }
            let bare = without_spaces(formula);
            let is_in = |piece: &Piece| {
                matches!(&piece.kind, PieceKind::Formula(latex) if without_spaces(latex).contains(&bare))
            };
            let book = beside.book.as_deref().unwrap_or_default();
            Some(Need {
                key: NeedKey::Formula(formula.clone()),
                content: NeedContent::Formula(formula.clone()),
                caption: book
                    .split_once('#')
                    .map_or(book, |(_, heading)| heading)
                    .to_string(),
                with_result: piece_at(step, place).is_some() || step.worked.iter().any(is_in),
            })
        })
        .collect()
}

/// Where `at` stands in the note, if it stands there as often as the file says.
fn place_of(beside: &Beside, blocks: &[Block]) -> Option<usize> {
    let words = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let (formula, opening) = (without_spaces(&beside.at), words(&beside.at));
    let places = blocks
        .iter()
        .filter(|block| match &block.piece.kind {
            PieceKind::Formula(latex) => without_spaces(latex) == formula,
            PieceKind::Text(text) => words(text).starts_with(&opening),
            _ => false,
        })
        .map(|block| block.piece.range.start)
        .collect::<Vec<_>>();
    let [nth, of] = beside.nth.unwrap_or([1, 1]);
    places
        .get(nth.checked_sub(1)?)
        .copied()
        .filter(|_| places.len() == of)
}

fn without_spaces(latex: &str) -> String {
    latex.split_whitespace().collect()
}
