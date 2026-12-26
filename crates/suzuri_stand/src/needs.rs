//! What a step needs from elsewhere, as far as the second file of the note says so, and what the
//! note itself shows that it goes on from.

#[cfg(test)]
mod tests;

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    path::PathBuf,
};

use markdown_live_preview::question_text::asks;
use serde::Deserialize;
use suzuri_study::{Place, Row, Shown, Study, entries_of, read};

use crate::{
    before::goes_on_from,
    results::{
        Found, finds, formula_tells, inline_formulas, passes, results, says, sentence_at,
        table_results, tells,
    },
    statements::{Left, is_same_value, signs, starts_with_a_sign},
    steps::{Block, Exercise, Piece, PieceKind, Step, blocks, exercises},
};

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
    /// Less or other than such a piece, or from another exercise: its place in
    /// the note.
    Taken(usize),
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
    /// Rows of cells, as Markdown. The first row is the header.
    Table(Vec<Vec<String>>),
    /// The file of a formula that the book keeps as a picture.
    Picture(PathBuf),
}

/// What the second file lays beside a place of the note.
#[derive(Deserialize)]
struct Beside {
    at: String,
    nth: Option<[usize; 2]>,
    book: Option<String>,
    formula: Option<String>,
}

fn read_beside(file: &str) -> Vec<Beside> {
    let mut file = serde_json::from_str(file).unwrap_or_default();
    entries_of(&mut file, "beside")
        .into_iter()
        .flatten()
        .collect()
}

/// The places in a formula book that the second file names.
pub fn book_links(file: &str) -> Vec<String> {
    let file = file.strip_prefix('\u{feff}').unwrap_or(file);
    let mut links = read_beside(file)
        .into_iter()
        .filter_map(|beside| beside.book)
        .collect::<Vec<_>>();
    links.sort_unstable();
    links.dedup();
    links
}

/// What each step of the exercise needs. `pictures` are those that the book keeps at a place of
/// [`book_links`].
pub fn needs(
    note: &str,
    file: &str,
    exercise: &Exercise,
    pictures: &HashMap<String, PathBuf>,
) -> Vec<Vec<Need>> {
    let study = read(note, file);
    // What a row says the value of is the same with a box around it.
    let out_of_boxes = read(&unboxed(note), &rows_unboxed(file));
    let file = file.strip_prefix('\u{feff}').unwrap_or(file);
    let beside = read_beside(file);
    let blocks = blocks(note);
    let all_steps = exercises(note)
        .into_iter()
        .flat_map(|exercise| exercise.steps)
        .collect::<Vec<_>>();
    let signs = exercise
        .steps
        .iter()
        .map(|step| Signs::of(step, &out_of_boxes))
        .collect::<Vec<_>>();
    let answers = Answers::new(&all_steps, exercise);
    (0..exercise.steps.len())
        .map(|step| {
            let mut taken = taken(exercise, step, &all_steps, &study);
            let is_there = |need: &Need, place: usize, taken: &[(Need, usize)]| {
                // The file says which part of a formula it is.
                let piece = exercise.steps[..step].iter().find_map(|earlier| {
                    let piece = piece_at(earlier, place)?;
                    Some(earlier.worked[piece].range.clone())
                });
                taken.iter().any(|(other, at)| {
                    other.key == need.key || piece.as_ref().is_some_and(|piece| piece.contains(at))
                })
            };
            for (need, place) in goes_on_from(exercise, step) {
                if !is_there(&need, place, &taken) {
                    taken.push((need, place));
                }
            }
            // A formula of which a part is taken over is not brought whole as well.
            let has_part = |need: &Need| match need.key {
                NeedKey::Found(earlier, piece) => {
                    let range = &exercise.steps[earlier].worked[piece].range;
                    let mut taken = taken.iter();
                    taken.any(|(_, place)| range.contains(place))
                }
                _ => false,
            };
            let mut others = rows_before(exercise, step, &study);
            others.extend(from_book(&exercise.steps[step], &beside, &blocks, pictures));
            others.extend(signs_before(exercise, step, &signs));
            others.extend(given(step, &signs, &study, &answers));
            others.retain(|need| !has_part(need));
            let mut found = taken.into_iter().map(|(need, _)| need).collect::<Vec<_>>();
            found.extend(others);
            let mut found = found
                .into_iter()
                .filter_map(|need| answers.keep_back(need, step))
                .collect::<Vec<_>>();
            let mut seen = HashSet::new();
            found.retain(|need| seen.insert(need.key.clone()));
            found.truncate(MOST);
            found.sort_by(|a, b| a.key.cmp(&b.key));
            found
        })
        .collect()
}

/// What all steps of the note find, so that nothing says it before.
struct Answers<'a> {
    steps: &'a [Step],
    /// Where the steps of the exercise begin in `steps`.
    first: usize,
    question: &'a [Piece],
    results: Vec<Vec<Found>>,
    /// Every sign that a step says the value of, in its result or on the way to it.
    finds: Vec<Vec<Left>>,
    passes: Vec<Vec<String>>,
}

impl<'a> Answers<'a> {
    fn new(steps: &'a [Step], exercise: &'a Exercise) -> Self {
        let first = exercise.steps.first().map(|step| step.range.start);
        let first = steps
            .iter()
            .position(|step| Some(step.range.start) == first);
        Self {
            steps,
            first: first.unwrap_or_default(),
            question: &exercise.question,
            results: steps.iter().map(|step| results(&step.worked)).collect(),
            finds: steps.iter().map(|step| finds(&step.worked)).collect(),
            passes: steps.iter().map(|step| passes(&step.worked)).collect(),
        }
    }

    /// The need as the step may show it: with its result if it says that, and not at all if it
    /// says what is found only later.
    fn keep_back(&self, mut need: Need, step: usize) -> Option<Need> {
        let step = self.first + step;
        need.with_result |= self.results.get(step).is_some_and(|found| need.says(found));
        let later = self.later(step);
        if tells(&need.caption, &later) {
            return None;
        }
        if let NeedContent::Lines(lines) = &mut need.content {
            lines.retain(|line| !tells(line, &later));
            return (!lines.is_empty()).then_some(need);
        }
        (!need.says(&later)).then_some(need)
    }

    /// What the steps after this one find, and nobody has said before it.
    fn later(&self, step: usize) -> Vec<Found> {
        let later = self.results.iter().skip(step + 1).flatten();
        later
            .filter(|found| !self.is_known(found, step))
            .cloned()
            .collect()
    }

    fn is_known(&self, found: &Found, step: usize) -> bool {
        let steps = self.steps.iter().take(step);
        let mut before = steps
            .flat_map(|step| step.say.iter().chain(&step.worked))
            .chain(self.question);
        before.any(|piece| match &piece.kind {
            PieceKind::Text(text) => {
                let mut formulas = inline_formulas(text).into_iter();
                formulas.any(|(_, latex)| says(&latex, found))
            }
            PieceKind::Formula(latex) => says(latex, found),
            _ => false,
        })
    }

    /// A sign used elsewhere as an unknown can have a value here. Check the
    /// value and its unit in this question before trusting the second file.
    fn is_given(&self, sign: &str, value: &str) -> bool {
        let written = without_spaces(&format!("{sign}={}", value.replace('$', "")));
        self.question.iter().any(|piece| match &piece.kind {
            PieceKind::Text(text) => inline_formulas(text).iter().any(|(range, latex)| {
                let formula = without_spaces(latex);
                if formula == written {
                    return true;
                }
                let unit = text[range.end..]
                    .split_whitespace()
                    .next()
                    .unwrap_or_default();
                let unit = unit.trim_end_matches([',', '.', ';', ':']);
                written
                    .strip_prefix(&formula)
                    .is_some_and(|rest| !rest.is_empty() && rest == unit)
            }),
            PieceKind::Formula(latex) => without_spaces(latex) == written,
            _ => false,
        })
    }

    /// Whether a step of the note finds what this sign is. The file can have its value too, and
    /// then that is no given one.
    fn is_found(&self, sign: &str) -> bool {
        let Left { signs, .. } = Left::new(sign);
        let [sign] = signs.as_slice() else {
            return false;
        };
        self.finds.iter().flatten().any(|left| left.signs == signs)
            || self.passes.iter().flatten().any(|passed| passed == sign)
                && !self.is_introduced(sign)
    }

    /// Whether the question speaks of the sign, and not only to ask for it.
    fn is_introduced(&self, sign: &str) -> bool {
        let mut texts = self.question.iter().filter_map(|piece| match &piece.kind {
            PieceKind::Text(text) => Some(text),
            _ => None,
        });
        texts.any(|text| {
            let mut formulas = inline_formulas(text).into_iter();
            formulas.any(|(range, latex)| {
                signs(&latex).iter().any(|other| other == sign) && !asks(sentence_at(text, &range))
            })
        })
    }
}

impl Need {
    fn says(&self, results: &[Found]) -> bool {
        tells(&self.caption, results)
            || match &self.content {
                NeedContent::Formula(latex) => formula_tells(latex, results),
                NeedContent::Lines(lines) => lines.iter().any(|line| tells(line, results)),
                NeedContent::Table(rows) => {
                    table_results(rows).iter().any(|cell| {
                        results.iter().any(|result| {
                            cell.left.is(&result.left) && is_same_value(&cell.value, &result.value)
                        })
                    }) || rows.iter().flatten().any(|cell| tells(cell, results))
                }
                // The file can say which formula the picture shows.
                NeedContent::Picture(_) => match &self.key {
                    NeedKey::Formula(latex) => formula_tells(latex, results),
                    _ => false,
                },
            }
    }
}

/// The signs of the list that a step has, by their places in it.
struct Signs {
    used: Vec<usize>,
    /// What stands alone to the left of an equals sign in the result, with the
    /// piece it is in.
    found: Vec<(usize, usize)>,
    /// A formula of the step has a number put in.
    puts_numbers: bool,
}

impl Signs {
    fn of(step: &Step, study: &Study) -> Self {
        let mut signs = Self {
            used: Vec::new(),
            found: Vec::new(),
            puts_numbers: false,
        };
        for formula in &study.formulas {
            if !step.range.contains(&formula.range.start) {
                continue;
            }
            signs.puts_numbers |= has_a_number(&formula.source);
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

/// Whether `latex` puts a number in: one with two digits or more or a point in it, or with a
/// unit or a mark of degrees or percent behind it. A power, a counter under a sign and a factor
/// as in a half or in `24 E I` are not such numbers.
fn has_a_number(latex: &str) -> bool {
    let mut rest = latex;
    // Below letters.
    let mut factor_ends = None;
    while let Some(character) = rest.chars().next() {
        if character == '_' || character == '^' {
            rest = after_one(&rest[1..]);
        } else if character.is_ascii_digit() {
            let mut digits = 0;
            let mut is_whole = true;
            let is_factor = factor_ends == Some(rest.len());
            loop {
                let digit = |text: &str| text.starts_with(|next: char| next.is_ascii_digit());
                if digit(rest) {
                    digits += 1;
                    rest = &rest[1..];
                    continue;
                }
                // A point, a comma, or the space between thousands.
                let after = [".", "{,}", ",", r"\,"]
                    .into_iter()
                    .filter_map(|mark| rest.strip_prefix(mark))
                    .find(|after| digit(after));
                match after {
                    Some(after) => {
                        digits += 1;
                        is_whole = false;
                        rest = after;
                    }
                    None => break,
                }
            }
            let next = rest.trim_start_matches([' ', '~']);
            let before_a_sign = is_whole
                && (next.starts_with(|next: char| next.is_alphabetic())
                    || next.strip_prefix('\\').is_some_and(starts_with_a_sign));
            let is_factor = before_a_sign || is_whole && is_factor && next.starts_with('}');
            if has_unit(rest) || digits > 1 && !is_factor {
                return true;
            }
        } else if character == '\\' {
            // A command, whose name may not be read as anything else.
            let name = rest[1..]
                .find(|next: char| !next.is_ascii_alphabetic())
                .unwrap_or(rest.len() - 1);
            let name = name.max(rest[1..].chars().next().map_or(0, char::len_utf8));
            let is_fraction = matches!(&rest[1..1 + name], "frac" | "dfrac" | "tfrac");
            rest = &rest[1 + name..];
            if is_fraction && let Some(above) = group(rest, 0) {
                let has_letters = rest[above.clone()].contains(char::is_alphabetic);
                let below = rest[above.end..].trim_start().strip_prefix('{');
                factor_ends = below
                    .filter(|_| has_letters)
                    .map(|below| below.trim_start().len());
            }
        } else {
            rest = &rest[character.len_utf8()..];
        }
    }
    false
}

/// What follows the one thing that a `^` or a `_` is for.
fn after_one(latex: &str) -> &str {
    let latex = latex.trim_start();
    if latex.starts_with('{') {
        let mut open = 0;
        for (at, character) in latex.char_indices() {
            match character {
                '{' => open += 1,
                '}' => open -= 1,
                _ => {}
            }
            if open == 0 {
                return &latex[at + 1..];
            }
        }
        return "";
    }
    if let Some(command) = latex.strip_prefix('\\') {
        return command.trim_start_matches(|next: char| next.is_ascii_alphabetic());
    }
    let mut characters = latex.chars();
    characters.next();
    characters.as_str()
}

fn has_unit(after_a_number: &str) -> bool {
    let mut rest = after_a_number;
    let spaces = [r"\,", r"\;", r"\:", r"\ ", "~", " "];
    while let Some(after) = spaces.iter().find_map(|space| rest.strip_prefix(space)) {
        rest = after;
    }
    if [r"\%", "°", r"^\circ", r"^{\circ}", r"\degree"]
        .iter()
        .any(|mark| rest.starts_with(mark))
    {
        return true;
    }
    let words = [r"\text{", r"\mathrm{"]
        .iter()
        .find_map(|command| rest.strip_prefix(command));
    // Words that go on after a number begin with a space, and a `d` is that of an integral.
    words.is_some_and(|words| !words.starts_with(' ') && !words.starts_with("d}"))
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
pub(crate) fn unboxed(latex: &str) -> String {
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
pub(crate) fn group(latex: &str, at: usize) -> Option<Range<usize>> {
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

pub(crate) fn caption_of(step: &Step) -> String {
    format!("from {}", name_of(step))
}

/// "Step 3" or "3", and the title of a part of an exercise.
fn name_of(step: &Step) -> &str {
    if step.label.is_empty() {
        &step.title
    } else {
        step.label.trim_end_matches('.')
    }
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
    Some(Need {
        key: NeedKey::Found(step, piece),
        content: NeedContent::Formula(latex.clone()),
        caption: caption_of(from),
        with_result: false,
    })
}

/// A thing that lines of a step take from an earlier one.
struct TakenThing<'a> {
    key: NeedKey,
    /// Where the first part of it that is taken stands.
    place: usize,
    caption: String,
    parts: Vec<&'a Shown>,
}

/// What the file says that lines of this step take from an earlier step of the
/// note, each with its place there.
fn taken(
    exercise: &Exercise,
    step: usize,
    all_steps: &[Step],
    study: &Study,
) -> Vec<(Need, usize)> {
    let this = &exercise.steps[step];
    let mut things: Vec<TakenThing> = Vec::new();
    for lean in &study.leans {
        if !this.range.contains(&lean.line.range(&study.formulas).start) {
            continue;
        }
        let place = lean.from.range(&study.formulas).start;
        let Some(from) = all_steps
            .iter()
            .find(|from| from.range.end <= this.range.start && from.range.contains(&place))
        else {
            continue;
        };
        // Found on the ledge as it is taken, so that it can go from there to its place.
        let whole = exercise.steps[..step]
            .iter()
            .enumerate()
            .find_map(|(earlier, step)| {
                let piece = piece_at(step, place)?;
                let is_it = matches!(
                    (&step.worked[piece].kind, &lean.shown),
                    (PieceKind::Formula(written), Shown::Formula(shown))
                        if written.trim() == shown.trim()
                );
                is_it.then_some(NeedKey::Found(earlier, piece))
            });
        // Rows of one formula are one thing to read.
        let formula = match &lean.from {
            Place::Row(at) => study.formulas.get(at.formula),
            _ => None,
        };
        let key =
            whole.unwrap_or_else(|| NeedKey::Taken(formula.map_or(place, |at| at.range.start)));
        let caption = match lean.called() {
            called if called.is_empty() => caption_of(from),
            called => called,
        };
        match things.iter_mut().find(|thing| thing.key == key) {
            Some(thing) => {
                if !thing.parts.contains(&&lean.shown) {
                    thing.parts.push(&lean.shown);
                }
            }
            None => things.push(TakenThing {
                key,
                place,
                caption,
                parts: vec![&lean.shown],
            }),
        }
    }
    things
        .into_iter()
        .map(|thing| {
            let need = Need {
                with_result: thing.parts.iter().any(|part| says_result(part, this)),
                content: content_of(&thing.parts),
                key: thing.key,
                caption: thing.caption,
            };
            (need, thing.place)
        })
        .collect()
}

fn content_of(parts: &[&Shown]) -> NeedContent {
    let formulas = parts
        .iter()
        .filter_map(|part| match part {
            Shown::Formula(latex) => Some(latex.as_str()),
            Shown::Text(_) => None,
        })
        .collect::<Vec<_>>();
    if formulas.len() == parts.len() {
        return NeedContent::Formula(match formulas.as_slice() {
            [only] => only.to_string(),
            several => format!(
                "\\begin{{gathered}}\n{}\n\\end{{gathered}}",
                several.join(" \\\\\n")
            ),
        });
    }
    let lines = parts.iter().map(|part| match part {
        Shown::Formula(latex) => format!("${latex}$"),
        Shown::Text(text) => text.clone(),
    });
    NeedContent::Lines(lines.collect())
}

/// Whether a thing says what the step ends with, or sets in a box, so that
/// seeing it would be seeing the result.
fn says_result(shown: &Shown, step: &Step) -> bool {
    let said = match shown {
        Shown::Formula(latex) => latex,
        Shown::Text(text) => text,
    };
    let formulas = step.worked.iter().filter_map(|piece| match &piece.kind {
        PieceKind::Formula(latex) => Some(latex),
        _ => None,
    });
    let last = formulas
        .clone()
        .next_back()
        .and_then(|latex| rows_of(latex).into_iter().rfind(|row| !row.is_empty()));
    let boxed = formulas
        .flat_map(|latex| rows_of(latex).into_iter().zip(latex.split(r"\\")))
        .filter(|(_, written)| is_boxed(written))
        .map(|(row, _)| row);
    let said = rows_of(said);
    last.into_iter().chain(boxed).any(|result| {
        // A row without a relation says no result that could be told again.
        let Some((_, value)) = result.rsplit_once('=') else {
            return false;
        };
        let is_telling = !matches!(value, "" | "0" | "1");
        said.iter().any(|row| {
            row.contains(&result)
                || is_telling
                    && row
                        .rsplit_once('=')
                        .is_some_and(|(_, other)| other == value)
        })
    })
}

pub(crate) fn is_boxed(written: &str) -> bool {
    let mut boxes = BOXES.iter();
    boxes.any(|(name, _)| written.contains(&format!("\\{name}")))
}

/// The rows of a formula with only the signs that say something, also the empty
/// ones.
pub(crate) fn rows_of(latex: &str) -> Vec<String> {
    let rows = unboxed(latex);
    let rows = rows.split(r"\\").map(|row| {
        let mut row = row.to_string();
        for layout in [
            r"\begin{aligned}",
            r"\end{aligned}",
            r"\begin{gathered}",
            r"\end{gathered}",
            r"\qquad",
            r"\quad",
            r"\,",
            r"\;",
        ] {
            row = row.replace(layout, "");
        }
        row.retain(|character| !character.is_whitespace() && !matches!(character, '&' | '$'));
        row.trim_end_matches(['.', ',']).to_string()
    });
    rows.collect()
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

/// The signs with a value that no step has to find, where the step puts numbers in. A step
/// that works in letters has no use for them.
fn given(step: usize, signs: &[Signs], study: &Study, answers: &Answers) -> Option<Need> {
    if !signs[step].puts_numbers {
        return None;
    }
    let mut entries = signs[step].used.clone();
    entries.sort_unstable();
    entries.dedup();
    entries.retain(|entry| {
        study.names.get(*entry).is_some_and(|name| {
            !name.written.starts_with('@')
                && name.value.as_ref().is_some_and(|value| {
                    (!answers.is_found(&name.written)
                        && !signs.iter().any(|signs| signs.finds(*entry)))
                        || answers.is_given(&name.written, value)
                })
        })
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

fn from_book(
    step: &Step,
    beside: &[Beside],
    blocks: &[Block],
    pictures: &HashMap<String, PathBuf>,
) -> Vec<Need> {
    beside
        .iter()
        .filter_map(|beside| {
            let book = beside.book.as_deref().unwrap_or_default();
            let formula = beside.formula.as_deref();
            let content = match (pictures.get(book), formula) {
                (Some(picture), _) => NeedContent::Picture(picture.clone()),
                (None, Some(formula)) => NeedContent::Formula(formula.to_string()),
                (None, None) => return None,
            };
            let place = place_of(beside, blocks)?;
            if !step.range.contains(&place) {
                return None;
            }
            let is_worked = formula.is_some_and(|formula| {
                let bare = without_spaces(formula);
                step.worked.iter().any(|piece| {
                    matches!(&piece.kind, PieceKind::Formula(latex) if without_spaces(latex).contains(&bare))
                })
            });
            Some(Need {
                key: NeedKey::Formula(formula.unwrap_or(book).to_string()),
                content,
                caption: book
                    .split_once('#')
                    .map_or(book, |(_, heading)| heading)
                    .to_string(),
                with_result: is_worked || piece_at(step, place).is_some(),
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
