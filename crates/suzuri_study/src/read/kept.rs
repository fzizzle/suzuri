//! What the agent said about the note and the reader kept: the list `asked` of the second file.
//! Each entry counts for as long as its row stands in the note.

use std::ops::Range;

use chrono::{Datelike as _, NaiveDate};
use serde::Deserialize;

use super::{Name, RowAt, Study, note, tex, without_marks};

/// How long the words of a name are, in characters.
const LONGEST_NAME: usize = 60;

/// With a sign it tells what that is, and without one why its row follows from the one above.
#[derive(Deserialize)]
pub(super) struct Entry {
    sign: Option<String>,
    /// The row of the note, on one line.
    row: String,
    name: Option<String>,
    says: String,
    /// The day, such as 2026-12-25.
    #[serde(default)]
    on: String,
    /// Which of the rows that read the same, and how many those are. With a sign it is there
    /// only where the others stand in other exercises.
    nth: Option<[usize; 2]>,
}

/// Why a row follows from the one above it, as the agent said it.
#[derive(Clone, Debug, PartialEq)]
pub struct KeptReason {
    pub row: RowAt,
    /// May hold `$…$`.
    pub says: String,
    /// The day it was kept, such as 2026-12-25.
    pub on: String,
}

/// Those that can be read. A bad one harms no other.
pub(super) fn entries(asked: Vec<serde_json::Value>) -> Vec<Entry> {
    let entries = asked.into_iter().map(serde_json::from_value::<Entry>);
    entries
        .filter_map(Result::ok)
        .filter(|entry| !entry.says.trim().is_empty())
        .collect()
}

/// The rows of the note, each on one line, and whether it stands in `$$`.
pub(super) struct Rows(Vec<(RowAt, bool, String)>);

impl Rows {
    pub(super) fn new(text: &str, found: &[note::Found], written: &[Vec<tex::TexRow>]) -> Self {
        let mut all = Vec::new();
        for (formula, (place, rows)) in found.iter().zip(written).enumerate() {
            for (row, written) in rows.iter().enumerate() {
                let (start, end) = written.place();
                let own = place.start + start..place.start + end;
                let whole = place.start..place.end;
                let written = row_text(text, own, whole, rows.len(), place.display);
                all.push((RowAt { formula, row }, place.display, written));
            }
        }
        Self(all)
    }

    /// Those that read like this one, or the one of them that is meant.
    fn with(&self, row: &str, nth: Option<[usize; 2]>) -> Vec<RowAt> {
        if let Some([nth, of]) = nth {
            let same = self.like(row);
            let meant = nth.checked_sub(1).and_then(|index| same.get(index));
            return meant
                .filter(|_| same.len() == of)
                .copied()
                .into_iter()
                .collect();
        }
        let row = one_line(row);
        let same = self.0.iter();
        same.filter(|(.., written)| !row.is_empty() && *written == row)
            .map(|(at, ..)| *at)
            .collect()
    }

    /// The rows in `$$` that read like this one.
    fn like(&self, row: &str) -> Vec<RowAt> {
        let row = one_line(row);
        let same = self.0.iter();
        same.filter(|(_, display, written)| *display && !row.is_empty() && *written == row)
            .map(|(at, ..)| *at)
            .collect()
    }
}

/// A row as it is kept. One that is alone in its formula has the whole of it.
fn row_text(
    note: &str,
    own: Range<usize>,
    whole: Range<usize>,
    rows: usize,
    display: bool,
) -> String {
    let is_alone = rows == 1 || !display;
    one_line(&note[if is_alone { whole } else { own }])
}

fn rows_of(study: &Study, note: &str) -> Rows {
    let mut all = Vec::new();
    for (formula, read) in study.formulas.iter().enumerate() {
        if read.rows.is_empty() {
            let whole = one_line(&note[read.range.clone()]);
            all.push((RowAt { formula, row: 0 }, read.display, whole));
        }
        for (row, written) in read.rows.iter().enumerate() {
            let (own, whole) = (written.range.clone(), read.range.clone());
            let text = row_text(note, own, whole, read.rows.len(), read.display);
            all.push((RowAt { formula, row }, read.display, text));
        }
    }
    Rows(all)
}

/// For the row that each answer about a sign was kept with, where it stands in the note.
pub fn rows_with<'a>(
    study: &Study,
    note: &str,
    kept: impl Iterator<Item = (&'a str, Option<[usize; 2]>)>,
) -> Vec<Vec<RowAt>> {
    let rows = rows_of(study, note);
    kept.map(|(row, nth)| rows.with(row, nth)).collect()
}

/// Which of the rows that read like this one it is, where there are several.
pub fn which_of(study: &Study, note: &str, at: RowAt) -> Option<[usize; 2]> {
    let all = rows_of(study, note);
    let (.., row) = all.0.iter().find(|(other, ..)| *other == at)?;
    let same = all.like(row);
    let which = same.iter().position(|other| *other == at)?;
    (same.len() > 1).then_some([which + 1, same.len()])
}

/// The signs that were kept, for behind the names of the list. That has the last word on its own.
/// With each come the places of the formulas that have its row.
pub(super) fn names(entries: &[Entry], listed: &[Name], rows: &Rows) -> Vec<(Name, Vec<usize>)> {
    let tokens = |sign: &str| {
        let source = tex::loosen(sign);
        let rows = tex::parse(&source)?;
        let [row] = rows.as_slice() else {
            return None;
        };
        let tokens = row.texts().map(str::to_string).collect::<Vec<_>>();
        (!tokens.is_empty()).then_some(tokens)
    };
    let listed = listed
        .iter()
        .filter_map(|name| tokens(&name.written))
        .collect::<Vec<_>>();
    let mut names: Vec<(Vec<String>, Vec<RowAt>, Name)> = Vec::new();
    for entry in entries {
        let Some(sign) = entry.sign.as_deref().map(str::trim) else {
            continue;
        };
        // A name with an `@` is the tool's that writes the file.
        let places = rows.with(&entry.row, entry.nth);
        if sign.starts_with('@') || places.is_empty() {
            continue;
        }
        let Some(tokens) = tokens(sign).filter(|tokens| !listed.contains(tokens)) else {
            continue;
        };
        let name = entry.name.as_deref().filter(|name| !name.trim().is_empty());
        let means = name.map_or_else(
            || shortened(&without_marks(&entry.says), LONGEST_NAME),
            without_marks,
        );
        // Of one row the one kept last counts.
        names.retain(|(other, at, _)| *other != tokens || *at != places);
        names.push((
            tokens,
            places,
            Name {
                written: sign.to_string(),
                means,
                fig: None,
                value: None,
                sub: None,
                is_agents: true,
            },
        ));
    }
    let names = names.into_iter();
    names
        .map(|(_, places, name)| (name, places.into_iter().map(|row| row.formula).collect()))
        .collect()
}

/// The reasons that were kept. Of rows that read the same it must be told which one is meant.
pub(super) fn reasons(entries: Vec<Entry>, rows: &Rows) -> Vec<KeptReason> {
    let mut reasons: Vec<KeptReason> = Vec::new();
    for entry in entries {
        if entry.sign.is_some() {
            continue;
        }
        let same = rows.like(&entry.row);
        let [nth, of] = entry.nth.unwrap_or([1, 1]);
        let row = nth.checked_sub(1).and_then(|index| same.get(index));
        let Some(&row) = row.filter(|_| same.len() == of) else {
            continue;
        };
        reasons.retain(|other| other.row != row);
        reasons.push(KeptReason {
            row,
            says: entry.says,
            on: entry.on,
        });
    }
    reasons
}

/// The line under what the agent said and was kept.
pub fn kept_on(day: &str, today: NaiveDate) -> String {
    let Ok(day) = NaiveDate::parse_from_str(day, "%Y-%m-%d") else {
        return "From the agent, kept with the note.".into();
    };
    let format = if day.year() == today.year() {
        "%-d %B"
    } else {
        "%-d %B %Y"
    };
    format!("From the agent, kept {}.", day.format(format))
}

pub fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Cut at the end of a sentence, or else between two words, and never in a formula.
pub fn shortened(text: &str, longest: usize) -> String {
    if text.chars().count() <= longest {
        return text.to_string();
    }
    let mut sentence = None;
    let mut word = 0;
    let mut is_formula = false;
    let characters = text.char_indices().zip(text.chars().skip(1));
    // One less, for the dots that show that something is gone.
    for ((at, character), next) in characters.take(longest - 1) {
        if character == '$' {
            is_formula = !is_formula;
        }
        if is_formula {
            continue;
        }
        if next == ' ' {
            let end = at + character.len_utf8();
            word = end;
            if matches!(character, '.' | '!' | '?') {
                sentence = Some(end);
            }
        }
    }
    match sentence {
        Some(end) => text[..end].to_string(),
        // One formula and nothing else.
        None if word == 0 => text.to_string(),
        None => format!("{}…", text[..word].trim_end_matches([',', ';', ':'])),
    }
}
