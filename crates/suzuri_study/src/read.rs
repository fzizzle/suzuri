//! Reads `note.study`, the second file of a note: the names of the signs of its
//! formulas, and which row comes from the one above it. What no longer fits the
//! note is left out, and nothing is guessed. The rules are those of the tool
//! that writes the file.

mod kept;
mod note;
pub mod outgoing;
mod tex;
mod uses;

#[cfg(test)]
mod tests;

use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    ops::Range,
};

use serde::{Deserialize, de::DeserializeOwned};

use crate::{
    meanings::{Meaning, Meanings, signs},
    parts::Parts,
};

pub use kept::{KeptReason, kept_on, one_line, rows_with, shortened, which_of};
use tex::{Shapes, TexRow};
pub use uses::{Lean, Place, Shown};

/// What the second file says about a note. All places are byte ranges in the
/// note.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Study {
    /// The lines of the list, and behind them the signs that the agent told and that were kept.
    pub names: Vec<Name>,
    /// Every formula of the note, in order, with or without names.
    pub formulas: Vec<Formula>,
    /// The rows that come from the row above, in the order of the file.
    pub steps: Vec<Step>,
    /// What the lines of the note lean on, in the order of the lines, and for
    /// each line in the order in which it comes.
    pub leans: Vec<Lean>,
    /// Why a row follows, as the agent said it and it was kept.
    pub kept: Vec<KeptReason>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Name {
    /// As the list has it: a sign in LaTeX, or `@name`.
    pub written: String,
    /// What it means; may hold `$…$`. Empty when the line gives none.
    pub means: String,
    /// The id of a part of a figure.
    pub fig: Option<String>,
    /// The number with its unit; may hold `$…$`.
    pub value: Option<String>,
    /// A second, quieter line under what it means; may hold `$…$`.
    pub sub: Option<String>,
    /// The agent said it, and not the note.
    pub is_agents: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Formula {
    /// Between the dollars.
    pub range: Range<usize>,
    /// Written in `$$`, not in `$`.
    pub display: bool,
    /// The formula to draw: `range` without the `>` of a callout.
    pub source: String,
    pub rows: Vec<Row>,
    /// Which names of the list have a piece in it: places in [`Study::names`].
    pub names: Vec<usize>,
    /// The words right before it that tell how it comes from the formula above: "Divide by k:".
    pub lead: Option<Range<usize>>,
    /// What of the note is not in `source`.
    skipped: Vec<Range<usize>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// From its first sign to its last.
    pub range: Range<usize>,
    /// Outer marks come before the marks inside them.
    pub marks: Vec<Mark>,
    /// The first `=` or other relation that stands on its own.
    pub equals: Option<Range<usize>>,
    /// It begins with that relation: its left side is the one of the row above.
    pub leaves_left_unsaid: bool,
    /// The reason that stands in the row itself, after `&&`.
    pub reason: Option<Range<usize>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    /// The name, without the `@`, or the sign as the list has it.
    pub name: String,
    /// Its line in the list; `None` for a name that only ties two rows.
    pub entry: Option<usize>,
    /// A sign of the list that was found here by its tokens. The others are
    /// written in the file's copy of the row, and only those move.
    pub found: bool,
    pub range: Range<usize>,
    /// The mark around this one, as a place in [`Row::marks`].
    pub inside: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RowAt {
    pub formula: usize,
    pub row: usize,
}

/// A row that comes from the one above it.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub from: RowAt,
    pub to: RowAt,
    /// The reason. Empty: none, or it stands in the row.
    pub why: String,
    /// Where its words stand in the note.
    pub said: Option<Range<usize>>,
    /// Something in the row is not accounted for: it may only fade in.
    pub fades: bool,
    /// The row has its reason in itself.
    pub in_row: bool,
}

/// A list entry can repeat a sentence from the note without giving its position.
pub struct SheetWords {
    above: String,
    below: String,
    // Preserve the case and indices of formulas while ignoring spaces.
    compact_above: String,
    compact_below: String,
    /// The covered paragraphs: the formulas in each, and its words.
    paragraphs: Vec<(String, String)>,
}

impl SheetWords {
    pub fn new(note: &str, from: usize) -> Self {
        let (above, below) = note.split_at(note.floor_char_boundary(from));
        // The answers that the reader kept only repeat what was read already.
        let below = below
            .split_inclusive('\n')
            .filter(|line| !line.trim_start().starts_with("[^sz-ask-"))
            .collect::<String>()
            .replace("$$", "$");
        // The sheet can begin in the middle of a formula.
        let mut is_formula = above.replace("$$", "$").matches('$').count() % 2 == 1;
        let paragraphs = below
            .split("\n\n")
            .map(|paragraph| {
                let mut formulas = String::new();
                for (index, part) in paragraph.split('$').enumerate() {
                    is_formula ^= index > 0;
                    if is_formula {
                        formulas.push_str(part);
                        formulas.push('\n');
                    }
                }
                (formulas, plain(paragraph))
            })
            .collect();
        Self {
            above: plain(above),
            below: plain(&below),
            compact_above: above.split_whitespace().collect(),
            compact_below: below.split_whitespace().collect(),
            paragraphs,
        }
    }

    /// A longer name may quote just the answer from a covered row.
    fn contains_answer(&self, words: &str) -> bool {
        let hidden = |part: &str| has_words(&self.below, part) && !has_words(&self.above, part);
        let numbers = words.split(|c: char| !c.is_ascii_digit());
        if numbers.filter(|part| !part.is_empty()).any(hidden) {
            return true;
        }
        let mut formulas = words.split('$').skip(1).step_by(2);
        formulas.any(|formula| {
            let written = formula.split_whitespace().collect::<String>();
            let formula = plain(formula);
            let formula = formula.trim();
            !formula.is_empty()
                && (self.compact_below.contains(&written) && !self.compact_above.contains(&written)
                    || hidden(formula)
                    || formula
                        .split_once('=')
                        .is_some_and(|(_, value)| hidden(value.trim())))
        })
    }

    /// Whether the words are said under the sheet and nowhere above it.
    pub fn hides(&self, words: &str) -> bool {
        if self.contains_answer(words) {
            return true;
        }
        let words = plain(words);
        let words = words.trim_end_matches(['.', ':']).trim_end();
        has_words(&self.below, words) && !has_words(&self.above, words)
    }

    /// Whether it is said under the sheet, and nowhere above it, that the sign means this. One of
    /// the words alone is no answer.
    pub fn hides_meaning(&self, sign: &str, words: &str) -> bool {
        if sign.starts_with('@') {
            return self.hides(words);
        }
        if self.contains_answer(words) {
            return true;
        }
        let words = plain(words);
        let words = words.trim_end_matches(['.', ':']).trim_end();
        !has_words(&self.above, words)
            && self
                .paragraphs
                .iter()
                .any(|(formulas, said)| has_words(said, words) && has_sign(formulas, sign))
    }
}

/// Whether whole words are in the text, and not only a part of longer ones.
fn has_words(text: &str, words: &str) -> bool {
    let is_part = |sign: Option<char>| sign.is_some_and(char::is_alphanumeric);
    !words.is_empty()
        && text.match_indices(words).any(|(at, _)| {
            !is_part(text[..at].chars().next_back())
                && !is_part(text[at + words.len()..].chars().next())
        })
}

/// Letters side by side are signs of their own, but those of a command are not.
fn has_sign(formulas: &str, sign: &str) -> bool {
    let sign = sign.trim();
    !sign.is_empty()
        && formulas.match_indices(sign).any(|(at, _)| {
            if sign.starts_with('\\') {
                return !formulas[at + sign.len()..].starts_with(char::is_alphabetic);
            }
            let before = formulas[..at].trim_end_matches(char::is_alphabetic);
            !before.ends_with('\\')
        })
}

fn plain(text: &str) -> String {
    one_line(&text.replace(['*', '$', '>', '_', '`'], "")).to_lowercase()
}

impl Study {
    pub(crate) fn above_sheet(&self, note: &str, from: usize) -> Self {
        let mut visible = self.clone();
        let words = SheetWords::new(note, from);
        let before = |place: &Place| place.range(&self.formulas).end <= from;
        visible.steps.retain(|step| {
            before(&Place::Row(step.to))
                && before(&Place::Row(step.from))
                && step.said.as_ref().is_none_or(|place| place.end <= from)
        });
        visible.leans.retain(|lean| {
            before(&lean.line)
                && before(&lean.from)
                && !lean.name.as_deref().is_some_and(|name| words.hides(name))
        });
        visible
            .kept
            .retain(|reason| before(&Place::Row(reason.row)) && !words.hides(&reason.says));
        // Marks in the formulas refer to names by index.
        for name in &mut visible.names {
            let sign = &name.written;
            if words.hides_meaning(sign, &name.means) {
                name.means.clear();
                name.fig = None;
            }
            name.value.take_if(|value| words.hides_meaning(sign, value));
            name.sub.take_if(|sub| words.hides_meaning(sign, sub));
        }
        visible
    }
}

impl Formula {
    /// Where a place of the note is in [`Formula::source`].
    pub fn in_source(&self, place: &Range<usize>) -> Range<usize> {
        let at = |place: usize| {
            let skipped = self
                .skipped
                .iter()
                .take_while(|skipped| skipped.start < place)
                .map(|skipped| skipped.end.min(place) - skipped.start)
                .sum::<usize>();
            place.saturating_sub(self.range.start + skipped)
        };
        at(place.start)..at(place.end)
    }

    /// Where a place of [`Formula::source`] is in the note.
    pub(crate) fn in_note(&self, place: &Range<usize>) -> Range<usize> {
        let at = |place: usize| {
            let mut there = self.range.start + place;
            for skipped in &self.skipped {
                if skipped.start > there {
                    break;
                }
                there += skipped.len();
            }
            there
        };
        // The end is that of the last sign, not the start of what follows it.
        at(place.start)..at(place.end.saturating_sub(1)) + 1
    }
}

/// The entries of a list of the second file, each read by itself, so that one of another shape does
/// the others no harm. In its place is `None`.
pub fn entries_of<T: DeserializeOwned>(
    file: &mut serde_json::Map<String, serde_json::Value>,
    list: &str,
) -> Vec<Option<T>> {
    let Some(serde_json::Value::Array(entries)) = file.remove(list) else {
        return Vec::new();
    };
    let entries = entries.into_iter();
    entries
        .map(|entry| serde_json::from_value(entry).ok())
        .collect()
}

#[derive(Default, Deserialize)]
struct Entry {
    row: String,
    why: Option<String>,
    #[serde(default)]
    under: u64,
    #[serde(default)]
    fade: bool,
    #[serde(default)]
    text: bool,
    nth: Option<[usize; 2]>,
}

/// Reads a note and its second file. A file that cannot be read gives nothing.
pub fn read(note: &str, file: &str) -> Study {
    read_note(note, file, false)
}

/// Space can point to the variable inside a derivative without treating
/// the derivative as that variable in a search or a question.
pub(super) fn for_space(note: &str, file: &str) -> Study {
    read_note(note, file, true)
}

fn read_note(note: &str, file: &str, inside_derivatives: bool) -> Study {
    let file = file.strip_prefix('\u{feff}').unwrap_or(file);
    let Ok(mut file) = serde_json::from_str::<serde_json::Map<_, _>>(file) else {
        return Study::default();
    };
    let list = entries_of::<String>(&mut file, "list");
    // One that cannot be read keeps its place, for the others are found by those beside them.
    let row_entries = entries_of::<Entry>(&mut file, "rows")
        .into_iter()
        .map(Option::unwrap_or_default)
        .collect::<Vec<_>>();
    let uses = entries_of(&mut file, "uses").into_iter().flatten();
    let uses = uses.collect::<Vec<serde_json::Value>>();
    let asked = entries_of(&mut file, "asked").into_iter().flatten();
    let note = note::without_list(note);
    let (found, no_text) = note::formulas(note);
    let written = found
        .iter()
        .map(|formula| tex::parse(&note[formula.start..formula.end]).unwrap_or_default())
        .collect::<Vec<_>>();

    let mut names = list
        .iter()
        .flatten()
        .filter_map(|line| read_name(line))
        .collect::<Vec<_>>();
    let asked = kept::entries(asked.collect());
    let mut kept = Vec::new();
    let mut kept_with = Vec::new();
    let listed = names.len();
    if !asked.is_empty() {
        let rows = kept::Rows::new(note, &found, &written);
        for (name, formulas) in kept::names(&asked, &names, &rows) {
            names.push(name);
            kept_with.push(formulas);
        }
        kept = kept::reasons(asked, &rows);
    }

    let sign_sources = names
        .iter()
        .map(|name| tex::loosen(&name.written))
        .collect::<Vec<_>>();
    let mut shapes = Shapes::default();
    // What was kept is looked for behind the list, so that it takes no sign away from that.
    let mut kept_shapes = Vec::new();
    let mut named = HashMap::new();
    for (entry, (name, source)) in names.iter().zip(&sign_sources).enumerate() {
        if let Some(name) = name.written.strip_prefix('@') {
            named.insert(name, entry);
        } else if let Some(rows) = tex::parse(source)
            && let Some(row) = rows.first()
        {
            let shape = row.texts().collect::<Vec<_>>();
            match entry.checked_sub(listed) {
                Some(kept) => kept_shapes.push((shape, entry, &kept_with[kept])),
                None => shapes.insert(shape, entry),
            }
        }
    }
    let parts = if kept_shapes.is_empty() {
        Parts::default()
    } else {
        Parts::new(note)
    };
    // A letter can mean another thing in another exercise.
    let kept_for = |formula: usize| {
        let at = found[formula].start;
        let mut near = kept_shapes
            .iter()
            .filter_map(|(shape, entry, formulas)| {
                let nearness = formulas.iter().filter_map(|&other| {
                    if other == formula {
                        return Some(usize::MAX);
                    }
                    parts.nearness(found[other].start, at)
                });
                Some((nearness.max()?, shape, *entry))
            })
            .collect::<Vec<_>>();
        near.sort_by_key(|(nearness, ..)| *nearness);
        let mut shapes = Shapes::default();
        for (_, shape, entry) in near {
            shapes.insert(shape.clone(), entry);
        }
        shapes
    };

    let copy_sources = row_entries
        .iter()
        .map(|entry| tex::loosen(&entry.row))
        .collect::<Vec<_>>();
    let copies = copy_sources
        .iter()
        .map(|source| {
            let row = tex::parse(source)?.into_iter().next()?;
            Some((row.key(source), row))
        })
        .collect::<Vec<_>>();
    let places = find_rows(note, &found, &written, &row_entries, &copies);

    // The marks of the file, by the row of the note its copy belongs to.
    let mut file_marks: HashMap<RowAt, &TexRow> = HashMap::new();
    for (copy, place) in copies.iter().zip(&places) {
        if let (Some((_, copy)), Some(place)) = (copy, place) {
            file_marks.insert(*place, copy);
        }
    }

    let mut formulas = found
        .iter()
        .zip(&written)
        .enumerate()
        .map(|(formula, (place, rows))| {
            let shapes = [&shapes, &kept_for(formula)];
            let rows = rows
                .iter()
                .enumerate()
                .map(|(row, written)| {
                    let at = RowAt { formula, row };
                    let copy = file_marks.get(&at).copied();
                    read_row(
                        place.start,
                        written,
                        copy,
                        &shapes,
                        &named,
                        &names,
                        inside_derivatives,
                    )
                })
                .collect::<Vec<_>>();
            let (source, skipped) = without_quote_marks(note, place.start..place.end);
            Formula {
                range: place.start..place.end,
                display: place.display,
                source,
                names: names_in(&rows),
                rows,
                lead: note::lead(note, &found, formula),
                skipped,
            }
        })
        .collect::<Vec<_>>();

    if !shapes.is_empty() {
        let meanings = Meanings::without_values(note, &names, &formulas);
        for formula in &mut formulas {
            for row in &mut formula.rows {
                keep_what_is_meant(row, &names[..listed], &meanings, note);
            }
            formula.names = names_in(&formula.rows);
        }
    }

    let steps = read_steps(note, &found, &formulas, &row_entries, &places);
    let leans = if uses.is_empty() {
        Vec::new()
    } else {
        uses::read(uses, note, &no_text, &written, &formulas)
    };
    Study {
        names,
        formulas,
        steps,
        leans,
        kept,
    }
}

/// The lines of the list that have a piece in these rows.
fn names_in(rows: &[Row]) -> Vec<usize> {
    let marks = rows.iter().flat_map(|row| &row.marks);
    let mut entries = marks.filter_map(|mark| mark.entry).collect::<Vec<_>>();
    entries.sort_unstable();
    entries.dedup();
    entries
}

/// The list knows a sign by its letters, and the note can use these for something else. What is
/// marked in the file's copy of the row stays.
fn keep_what_is_meant(row: &mut Row, listed: &[Name], meanings: &Meanings, note: &str) {
    let source = &note[row.range.clone()];
    let signs = std::cell::OnceCell::new();
    let mut places = Vec::new();
    let mut kept: Vec<Mark> = Vec::new();
    for mut mark in std::mem::take(&mut row.marks) {
        let name = mark.entry.and_then(|entry| listed.get(entry));
        let name = name.filter(|name| mark.found && !name.means.is_empty());
        let meaning = name.map(|name| {
            let key = signs::key(&name.written);
            // The mark can stop at the letter of a function. Its argument
            // may make it a different sign with a definition of its own.
            if key == "d" {
                let found = signs.get_or_init(|| signs::signs(source, &[]));
                if found.iter().any(|sign| {
                    sign.kind == signs::SignKind::Derivative
                        && (row.range.start + sign.range.start..row.range.start + sign.range.end)
                            .contains(&mark.range.start)
                }) && !found.iter().any(|sign| {
                    sign.key == key && row.range.start + sign.range.start == mark.range.start
                }) {
                    return Meaning::Unsaid;
                }
            }
            let mut here = &key;
            if note[mark.range.end..].trim_start().starts_with('(') {
                let found = signs.get_or_init(|| signs::signs(source, &[]));
                if let Some(function) = found.iter().find(|sign| {
                    row.range.start + sign.range.start == mark.range.start
                        && sign
                            .key
                            .strip_prefix(&key)
                            .is_some_and(|rest| rest.starts_with('('))
                }) {
                    here = &function.key;
                }
            }
            meanings.at(here, mark.range.start, note.len(), |_| true)
        });
        // The marks come from the outer to the inner ones.
        mark.inside = mark.inside.and_then(|around| places[around]);
        match meaning {
            None => {}
            Some(Meaning::Listed(entry)) => mark.entry = Some(entry),
            Some(_) => {
                places.push(mark.inside);
                continue;
            }
        }
        places.push(Some(kept.len()));
        kept.push(mark);
    }
    row.marks = kept;
}

/// `q  load per metre  fig: load`: fields parted by two spaces or a tab.
fn read_name(line: &str) -> Option<Name> {
    let mut fields = Vec::new();
    let mut rest = line.trim();
    while !rest.is_empty() {
        let mut spaces = rest
            .char_indices()
            .filter(|(_, character)| character.is_whitespace());
        let cut = spaces.find(|&(at, character)| {
            character == '\t' || rest[at + character.len_utf8()..].starts_with(char::is_whitespace)
        });
        let (field, after) = cut.map_or((rest, ""), |(at, _)| rest.split_at(at));
        fields.push(field);
        rest = after.trim_start();
    }
    let mut fields = fields.into_iter();
    let written = fields.next()?.to_string();
    let mut fields = fields.peekable();
    let means = fields
        .next_if(|field| !field.starts_with("fig:"))
        .map(without_marks)
        .unwrap_or_default();
    let mut name = Name {
        written,
        means,
        fig: None,
        value: None,
        sub: None,
        is_agents: false,
    };
    for field in fields {
        let Some((word, value)) = field.split_once(':') else {
            continue;
        };
        let value = value.trim_start();
        match word {
            "fig" => name.fig = Some(value.to_string()),
            "value" => name.value = Some(without_marks(value)),
            "sub" => name.sub = Some(without_marks(value)),
            _ => {}
        }
    }
    Some(name)
}

/// Words that are drawn as they are, without the marks that make them bold, slanted or bright in a
/// note. The sign of a product and that of an index stay, and so do the formulas.
fn without_marks(words: &str) -> String {
    let mut read = String::with_capacity(words.len());
    let mut open = Vec::new();
    let mut formula = None;
    let mut rest = words;
    while let Some(sign) = rest.chars().next() {
        let before = words[..words.len() - rest.len()].chars().next_back();
        let after = rest.trim_start_matches(sign);
        let run = &rest[..rest.len() - after.len()];
        let next = after.chars().next();
        rest = after;
        if sign == '$' && before != Some('\\') {
            if formula.is_none() {
                formula = Some(run);
            } else if formula == Some(run) {
                formula = None;
            }
        }
        let mark = matches!(sign, '*' | '_' | '`') || run == "==";
        if mark && formula.is_none() && before != Some('\\') {
            // Leave an unmatched mark in place. A product such as a*(b+c)
            // has no opening mark at a word boundary.
            let boundary = |c: char| !c.is_alphanumeric() && !"\\^{}".contains(c);
            if before.is_some_and(|c| !c.is_whitespace())
                && next.is_none_or(boundary)
                && let Some(&(start, left)) = open.last()
                && left == run
            {
                read.replace_range(start..start + run.len(), "");
                open.pop();
                continue;
            }
            if before.is_none_or(boundary) && next.is_some_and(|c| !c.is_whitespace()) {
                open.push((read.len(), run));
            }
        }
        read.push_str(run);
    }
    read
}

type Copy<'a> = Option<(Vec<&'a str>, TexRow<'a>)>;

/// The row of the note that each entry of the file is a copy of.
fn find_rows(
    note: &str,
    found: &[note::Found],
    written: &[Vec<TexRow>],
    entries: &[Entry],
    copies: &[Copy],
) -> Vec<Option<RowAt>> {
    // Rows with the same key, parted by their tokens, which nearly always are
    // the same too.
    type Alike<'a> = Vec<(Vec<&'a str>, Vec<RowAt>)>;
    let mut by_key: HashMap<(bool, Vec<&str>), Alike> = HashMap::new();
    // The rows in `$$`, in the order of the note.
    let mut order = Vec::new();
    for (formula, (place, rows)) in found.iter().zip(written).enumerate() {
        let source = &note[place.start..place.end];
        for (row, written) in rows.iter().enumerate() {
            let at = RowAt { formula, row };
            let tokens = written.texts().collect::<Vec<_>>();
            let alike = by_key
                .entry((place.display, written.key(source)))
                .or_default();
            match alike.iter_mut().find(|(other, _)| *other == tokens) {
                Some((_, rows)) => rows.push(at),
                None => alike.push((tokens, vec![at])),
            }
            if place.display {
                order.push(at);
            }
        }
    }
    let position = order
        .iter()
        .enumerate()
        .map(|(position, at)| (*at, position))
        .collect::<HashMap<_, _>>();

    // Rows that read the same and begin with the same tokens as the copy, in
    // the order of the note.
    let same = entries
        .iter()
        .zip(copies)
        .map(|(entry, copy)| {
            let Some((key, copy)) = copy else {
                return Cow::Borrowed([].as_slice());
            };
            let tokens = copy.texts().collect::<Vec<_>>();
            let mut fitting = by_key
                .get(&(!entry.text, key.clone()))
                .into_iter()
                .flatten()
                .filter(|(written, _)| tokens.starts_with(written));
            let mut rows = Cow::Borrowed(
                fitting
                    .next()
                    .map_or([].as_slice(), |(_, rows)| rows.as_slice()),
            );
            for (_, more) in fitting {
                rows.to_mut().extend(more);
                rows.to_mut().sort_unstable();
            }
            rows
        })
        .collect::<Vec<_>>();
    let mut places = entries
        .iter()
        .zip(&same)
        .map(|(entry, same)| {
            let [nth, of] = entry.nth.unwrap_or([1, 1]);
            let index = nth.checked_sub(1)?;
            same.get(index).copied().filter(|_| same.len() == of)
        })
        .collect::<Vec<_>>();

    // There is one more or one less of a row now: it is the one beside the
    // other row of its step.
    let mut taken = places.iter().flatten().copied().collect::<HashSet<_>>();
    let pairs = entries.len().saturating_sub(1);
    for downwards in [true, false] {
        for turn in 0..pairs {
            let up = if downwards { turn } else { pairs - 1 - turn };
            let low = up + 1;
            let (known, other) = if downwards { (up, low) } else { (low, up) };
            let (Some(at), None) = (places[known], places[other]) else {
                continue;
            };
            let beside = position.get(&at).and_then(|&position| {
                if downwards {
                    order.get(position + 1)
                } else {
                    order.get(position.checked_sub(1)?)
                }
            });
            if entries[low].why.is_some()
                && let Some(&beside) = beside
                && same[other].binary_search(&beside).is_ok()
                && taken.insert(beside)
            {
                places[other] = Some(beside);
            }
        }
    }
    places
}

/// A row of the note with the marks of its copy and the signs of the list.
fn read_row(
    offset: usize,
    row: &TexRow,
    copy: Option<&TexRow>,
    shapes: &[&Shapes; 2],
    named: &HashMap<&str, usize>,
    names: &[Name],
    inside_derivatives: bool,
) -> Row {
    let count = row.tokens.len();
    // Tokens of the row, the line of the list, and the name in the file.
    let mut pieces = copy
        .iter()
        .flat_map(|copy| &copy.marks)
        .filter(|mark| mark.first < mark.end && mark.end <= count)
        .map(|mark| {
            let entry = named.get(mark.name).copied();
            (mark.first, mark.end, entry, Some(mark.name))
        })
        .collect::<Vec<_>>();
    let listed = pieces.len();
    let marked = pieces.iter().map(|piece| piece.0).collect::<Vec<_>>();
    let operators = if inside_derivatives {
        row.differentials()
    } else {
        Vec::new()
    };
    for shapes in shapes.iter().filter(|shapes| !shapes.is_empty()) {
        for (first, end, entry) in row.signs(shapes, &marked, &operators) {
            let clashes = pieces.iter().enumerate().any(|(index, &(a, b, other, _))| {
                if index >= listed {
                    a < end && first < b
                } else {
                    other.is_some()
                        && ((a, b) == (first, end)
                            || a < first && first < b && b < end
                            || first < a && a < end && end < b)
                }
            });
            if !clashes {
                pieces.push((first, end, Some(entry), None));
            }
        }
    }
    // Outer before inner; a mark of the file is around a sign that is as long.
    pieces.sort_by_key(|&(first, end, _, name)| (first, std::cmp::Reverse(end), name.is_none()));
    let range = |first: usize, end: usize| {
        offset + row.tokens[first].start..offset + row.tokens[end - 1].end
    };
    let mut around: Vec<(usize, usize)> = Vec::new();
    let marks = pieces
        .iter()
        .enumerate()
        .map(|(index, &(first, end, entry, name))| {
            while around.last().is_some_and(|&(_, outer_end)| outer_end < end) {
                around.pop();
            }
            let inside = around.last().map(|&(outer, _)| outer);
            around.push((index, end));
            let written = entry
                .and_then(|entry| names.get(entry))
                .map_or("", |name| name.written.as_str());
            Mark {
                name: name.unwrap_or(written).to_string(),
                entry,
                found: name.is_none(),
                range: range(first, end),
                inside,
            }
        })
        .collect();
    let (start, end) = row.place();
    Row {
        range: offset + start..offset + end,
        marks,
        equals: row.equals.map(|equals| range(equals, equals + 1)),
        leaves_left_unsaid: row.leaves_left_unsaid(),
        reason: (row.said < count).then(|| range(row.said, count)),
    }
}

/// An entry with a `why` whose row and whose reason are both where they were.
fn read_steps(
    note: &str,
    found: &[note::Found],
    formulas: &[Formula],
    entries: &[Entry],
    places: &[Option<RowAt>],
) -> Vec<Step> {
    let position = formulas
        .iter()
        .enumerate()
        .filter(|(_, formula)| formula.display)
        .flat_map(|(formula, read)| (0..read.rows.len()).map(move |row| RowAt { formula, row }))
        .enumerate()
        .map(|(position, at)| (at, position))
        .collect::<HashMap<_, _>>();
    entries
        .iter()
        .zip(places)
        .skip(1)
        .zip(places)
        .filter_map(|((entry, &to), &from)| {
            let why = entry.why.as_deref()?;
            let (from, to) = (from?, to?);
            if position.get(&to)? != &(position.get(&from)? + 1) {
                return None;
            }
            let formula = found.get(to.formula)?;
            let beside = if entry.under > 0 {
                formula.end..formula.ceiling.unwrap_or(note.len())
            } else {
                formula.floor..formula.start
            };
            let said = if why.trim().is_empty() {
                None
            } else {
                let words = find_words(note.get(beside.clone())?, why, entry.under > 0)?;
                Some(beside.start + words.start..beside.start + words.end)
            };
            Some(Step {
                from,
                to,
                why: why.to_string(),
                said,
                fades: entry.fade,
                in_row: formulas.get(to.formula)?.rows.get(to.row)?.reason.is_some(),
            })
        })
        .collect()
}

/// Where the words stand in the text, however the lines are broken and quoted. It does not matter
/// whether a letter is a capital, nor which sign ends the sentence. Of several places the one
/// nearest to the formula counts: the first one below it, and the last one above it.
fn find_words(text: &str, words: &str, is_below: bool) -> Option<Range<usize>> {
    let words = words.trim();
    let words = words.strip_suffix(['.', ':']).unwrap_or(words).trim_end();
    let words = words.split_whitespace().collect::<Vec<_>>();
    let (first, rest) = words.split_first()?;
    let word_at = |at: usize, word: &str| {
        let mut end = at;
        let mut there = text[at..].chars();
        for letter in word.chars() {
            let other = there.next()?;
            if other != letter && !other.to_lowercase().eq(letter.to_lowercase()) {
                return None;
            }
            end += other.len_utf8();
        }
        Some(end)
    };
    let mut places = text.char_indices().filter_map(|(start, _)| {
        let mut end = word_at(start, first)?;
        for word in rest {
            let gap = text[end..]
                .find(|character: char| !character.is_whitespace() && character != '>')
                .unwrap_or(text.len() - end);
            // The word itself may begin with a `>`.
            end = (1..=gap)
                .rev()
                .filter(|skip| text.is_char_boundary(end + skip))
                .find_map(|skip| word_at(end + skip, word))?;
        }
        Some(start..end)
    });
    if is_below {
        places.next()
    } else {
        places.next_back()
    }
}

/// A formula without the `>` at the start of its lines, and where those stood.
fn without_quote_marks(note: &str, range: Range<usize>) -> (String, Vec<Range<usize>>) {
    let text = &note[range.clone()];
    let mut source = String::with_capacity(text.len());
    let mut skipped = Vec::new();
    let mut from = 0;
    for (at, _) in text.match_indices('\n') {
        if at < from {
            continue;
        }
        if let Some(length) = tex::quote_length(&text[at..]) {
            source.push_str(&text[from..=at]);
            from = at + length;
            skipped.push(range.start + at + 1..range.start + from);
        }
    }
    source.push_str(&text[from..]);
    (source, skipped)
}
