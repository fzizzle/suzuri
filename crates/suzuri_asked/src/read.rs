//! What a note says about its signs: the lines of its second file, and the
//! sentences of the note that plainly tell what a sign is. Nothing is worked
//! out. What could be about another sign, or could be meant in another way,
//! counts as not said.

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

use suzuri_study::{KeptReason, RowAt, Study, one_line, which_of};

use crate::{
    keep::{self, Entry},
    signs::{self, SignKind, Written},
};

/// Stands for a formula in the flat text of a paragraph.
const FORMULA: char = '\u{fffc}';

/// A note with its second file, as it was read.
#[derive(Debug, Default)]
pub(crate) struct Reading {
    pub text: String,
    /// The second file as it is on the disk.
    pub file: Option<String>,
    pub study: Study,
    pub rows: Vec<Row>,
    /// What the agent said and was kept, by the keys of the signs, while its row is in the note.
    kept: HashMap<String, Entry>,
    /// The signs of the list, by their keys. `None` for one that the list has
    /// with two meanings.
    named: HashMap<String, Option<usize>>,
    paragraphs: Vec<Paragraph>,
    said: Vec<Said>,
    /// Where a sign may get another meaning in words that are not plain enough
    /// to be quoted.
    hinted: Vec<Said>,
    parts: Vec<Part>,
}

/// A row of a formula, or a formula in the text.
#[derive(Debug, PartialEq)]
pub(crate) struct Row {
    pub formula: usize,
    /// Which row of the formula it is.
    pub index: usize,
    pub range: Range<usize>,
    pub signs: Vec<Sign>,
}

impl Row {
    fn place(&self) -> RowAt {
        RowAt {
            formula: self.formula,
            row: self.index,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Sign {
    pub range: Range<usize>,
    pub key: String,
    pub tex: String,
    /// The line of the list that speaks of just this place.
    pub entry: Option<usize>,
    pub kind: SignKind,
}

/// A run of text without a blank line, a heading or anything drawn in it.
#[derive(Debug)]
struct Paragraph {
    /// On one line, without quote marks, and with [`FORMULA`] for each formula.
    flat: String,
    /// Where in the note the characters of `flat` are, by their bytes.
    places: Vec<(usize, usize)>,
    /// The formulas between the dollars, in their order.
    formulas: Vec<Range<usize>>,
}

/// A clause of the note that says what a sign is.
#[derive(Debug)]
struct Said {
    key: String,
    /// The clause, from the sign on.
    range: Range<usize>,
    /// What comes after the sign.
    words: String,
}

/// What stands under a heading, or from a line that begins an exercise.
#[derive(Debug)]
struct Part {
    start: usize,
    level: usize,
    title: String,
    /// It is one of several exercises.
    is_exercise: bool,
}

/// What can be answered.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Reply {
    Says(Answer),
    /// The agent said it, and it was kept.
    Kept(Entry),
    /// Only a part of the note says it that is not about this line.
    Elsewhere(Range<usize>),
    /// The note says nothing, and this is so in any note.
    General(String),
    Silent,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Answer {
    pub tex: String,
    /// The words of the note or its second file, with formulas in dollars.
    pub words: String,
    /// Where the note says it. `None` when only the second file does.
    pub place: Option<Range<usize>>,
}

impl Reading {
    pub fn new(text: String, file: Option<&str>) -> Self {
        let study = suzuri_study::read(&text, file.unwrap_or("{}"));
        // A file that cannot be read says nothing, and the note goes on speaking.
        let study = if study.formulas.is_empty() {
            suzuri_study::read(&text, "{}")
        } else {
            study
        };
        let mut named: HashMap<String, Option<usize>> = HashMap::new();
        for (entry, name) in study.names.iter().enumerate() {
            // What the agent said and was kept is among them, and is not the note's.
            if name.written.starts_with('@') || name.means.is_empty() || name.is_agents {
                continue;
            }
            named
                .entry(signs::key(&name.written))
                .and_modify(|known| {
                    let means = known.map(|known| &study.names[known].means);
                    if means != Some(&name.means) {
                        *known = None;
                    }
                })
                .or_insert(Some(entry));
        }
        let (paragraphs, parts) = split(&text, &study);
        let said = paragraphs
            .iter()
            .flat_map(|paragraph| paragraph.said(&text))
            .collect::<Vec<_>>();
        let hinted = paragraphs
            .iter()
            .flat_map(|paragraph| paragraph.hinted(&text))
            .collect();
        let known = named
            .keys()
            .chain(said.iter().map(|said| &said.key))
            .cloned()
            .collect::<Vec<_>>();
        let rows = rows(&text, &study, &known);
        let written = rows.iter().map(|row| one_line(&text[row.range.clone()]));
        let written = written.collect::<HashSet<_>>();
        let kept = file.map(keep::entries).unwrap_or_default();
        let kept = kept
            .into_iter()
            .filter(|entry| written.contains(&one_line(&entry.row)))
            .filter_map(|entry| Some((signs::key(entry.sign.as_ref()?), entry)))
            .collect();
        Self {
            text,
            file: file.map(str::to_string),
            study,
            rows,
            kept,
            named,
            paragraphs,
            said,
            hinted,
            parts,
        }
    }

    /// The sign that somebody typed, if the line or the note has it. `None` also
    /// when it could be one of two.
    pub fn find_typed(&self, typed: &str, on_line: &[&Sign]) -> Option<Sign> {
        let typed = signs::typed(typed);
        let only = |mut fitting: Vec<Sign>| {
            fitting.dedup_by(|a, b| a.key == b.key && a.entry == b.entry);
            (fitting.len() == 1).then(|| fitting.swap_remove(0))
        };
        let fits = |sign: &Sign| signs::typed(&sign.tex) == typed;
        let here = on_line
            .iter()
            .filter(|sign| fits(sign))
            .map(|sign| (*sign).clone())
            .collect::<Vec<_>>();
        if !here.is_empty() {
            return only(here);
        }
        let mut anywhere = self
            .rows
            .iter()
            .flat_map(|row| &row.signs)
            .filter(|sign| sign.entry.is_none() && fits(sign))
            .cloned()
            .collect::<Vec<_>>();
        anywhere.sort_by(|a, b| a.key.cmp(&b.key));
        only(anywhere)
    }

    /// What can be said of a sign that is asked about at a place in the note.
    pub fn answer(&self, sign: &Sign, at: usize) -> Reply {
        let reply = self.says(sign, at, self.text.len());
        if !matches!(reply, Reply::Says(_))
            && let Some(entry) = self.kept(&sign.key)
        {
            return Reply::Kept(entry.clone());
        }
        match reply {
            Reply::Silent if sign.kind == SignKind::Derivative => {
                signs::in_general(&sign.tex).map_or(Reply::Silent, Reply::General)
            }
            reply => reply,
        }
    }

    /// A disagreement further down must not hide an answer the reader can still see.
    pub fn above_sheet(&self, sign: &Sign, at: usize, from: usize) -> Option<Reply> {
        let reply = self.says(sign, at, from);
        if matches!(reply, Reply::Says(_) | Reply::Elsewhere(_)) {
            return Some(reply);
        }
        let reply = self.answer(sign, at);
        if self.under_sheet(&reply, from)
            || matches!(reply, Reply::Silent | Reply::General(_))
                && self
                    .said
                    .iter()
                    .any(|said| said.key == sign.key && said.range.end > from)
        {
            return None;
        }
        Some(reply)
    }

    pub fn under_sheet(&self, reply: &Reply, from: usize) -> bool {
        match reply {
            Reply::Elsewhere(range) => range.end > from,
            Reply::Says(answer) => match &answer.place {
                Some(range) => range.end > from,
                None => suzuri_study::SheetWords::new(&self.text, from).hides(&answer.words),
            },
            Reply::Kept(entry) => {
                let words = suzuri_study::SheetWords::new(&self.text, from);
                words.hides(&entry.row)
                    || words.hides(&entry.says)
                    || entry.name.as_deref().is_some_and(|name| words.hides(name))
            }
            Reply::Silent | Reply::General(_) => false,
        }
    }

    pub fn kept(&self, key: &str) -> Option<&Entry> {
        self.kept.get(key)
    }

    /// Why the row at a place follows, if the agent said it and it was kept.
    pub fn reason_at(&self, at: usize) -> Option<&KeptReason> {
        let row = self.row_at(at)?.place();
        self.study.kept.iter().find(|kept| kept.row == row)
    }

    /// Which row this is of those that read the same.
    pub fn which_of(&self, row: &Row) -> Option<[usize; 2]> {
        which_of(&self.study, &self.text, row.place())
    }

    /// Whether another formula of its own line stands above the row.
    pub fn has_row_above(&self, at: usize) -> bool {
        let Some(row) = self.row_at(at) else {
            return true;
        };
        let above = self.study.formulas.iter().take(row.formula);
        row.index > 0 || above.into_iter().any(|formula| formula.display)
    }

    /// The derivative that a letter is in, the smallest one.
    pub fn derivative_around(&self, sign: &Sign) -> Option<Sign> {
        self.rows
            .iter()
            .flat_map(|row| &row.signs)
            .filter(|other| {
                other.kind == SignKind::Derivative
                    && other.range != sign.range
                    && other.range.start <= sign.range.start
                    && sign.range.end <= other.range.end
            })
            .min_by_key(|other| other.range.len())
            .cloned()
    }

    fn says(&self, sign: &Sign, at: usize, end: usize) -> Reply {
        let sheet = (end < self.text.len()).then(|| suzuri_study::SheetWords::new(&self.text, end));
        let visible = |entry: usize| {
            let name = &self.study.names[entry];
            let is_hidden = sheet
                .as_ref()
                .is_some_and(|sheet| sheet.hides_meaning(&name.written, &name.means));
            (!is_hidden).then(|| {
                Reply::Says(Answer {
                    tex: sign.tex.clone(),
                    // Nobody is led under the sheet.
                    place: self
                        .find_words(&name.means)
                        .filter(|place| place.end <= end),
                    words: name.means.clone(),
                })
            })
        };
        if let Some(answer) = sign.entry.and_then(visible) {
            return answer;
        }
        let of_sign = self
            .said
            .iter()
            .filter(|said| said.key == sign.key && said.range.end <= end);
        let (here, elsewhere): (Vec<_>, Vec<_>) =
            of_sign.partition(|said| self.is_about(said.range.start, at));
        let agree = |said: &[&Said]| {
            said.windows(2)
                .all(|two| two[0].words.eq_ignore_ascii_case(&two[1].words))
        };
        let quote = |said: &Said| {
            Reply::Says(Answer {
                tex: sign.tex.clone(),
                words: said.words.clone(),
                place: Some(said.range.clone()),
            })
        };
        let has_two_meanings = {
            let all = here.iter().chain(&elsewhere).copied().collect::<Vec<_>>();
            !agree(&all)
        };
        // The list knows one meaning, but the note may have more than one.
        let named = self.named.get(&sign.key);
        if !has_two_meanings
            && let Some(Some(entry)) = named
            && let Some(answer) = visible(*entry)
        {
            return answer;
        }
        match (named, here.first()) {
            (_, Some(said)) if agree(&here) && !self.is_contested(said, at, end) => quote(said),
            (None, None) if !elsewhere.is_empty() && agree(&elsewhere) => {
                Reply::Elsewhere(elsewhere[0].range.clone())
            }
            _ => Reply::Silent,
        }
    }

    /// Whether the note seems to use the sign for something else as well, where it
    /// speaks of `at`.
    fn is_contested(&self, said: &Said, at: usize, end: usize) -> bool {
        let meaning = meaning(&said.words);
        self.hinted
            .iter()
            .filter(|hint| {
                hint.key == said.key && hint.range.end <= end && self.is_about(hint.range.start, at)
            })
            .any(|hint| {
                let other = self::meaning(&hint.words);
                !meaning.starts_with(&other) && !other.starts_with(&meaning)
            })
    }

    /// The formula that a place of the note is in.
    pub fn formula_in(&self, place: &Range<usize>) -> Option<usize> {
        self.study.formulas.iter().position(|formula| {
            let written = &formula.range;
            place.start <= written.start && written.end <= place.end
                || written.start <= place.start && place.end <= written.end
        })
    }

    /// The row that a place of the note is in.
    pub fn row_at(&self, at: usize) -> Option<&Row> {
        self.rows
            .iter()
            .find(|row| (row.range.start..=row.range.end).contains(&at))
    }

    /// The note from end to end: what stands before the first part, and then each of these.
    pub fn sections(&self) -> Vec<Range<usize>> {
        let starts = std::iter::once(0).chain(self.parts.iter().map(|part| part.start));
        let ends = self.parts.iter().map(|part| part.start);
        starts
            .zip(ends.chain([self.text.len()]))
            .map(|(start, end)| start..end)
            .collect()
    }

    /// Places in [`Self::sections`], of those that `at` stands in, the innermost first.
    pub fn sections_around(&self, at: usize) -> Vec<usize> {
        let path = self.path(at).into_iter().rev();
        path.map(|part| part + 1).collect()
    }

    /// Whether a section states the problem that is solved at a place.
    pub fn states_problem_for(&self, section: usize, at: usize) -> bool {
        let part = section.checked_sub(1).and_then(|part| self.parts.get(part));
        part.is_some_and(|part| states_problem(&part.title) && self.is_about(part.start, at))
    }

    /// The headings over a place, the outermost first.
    pub fn titles_above(&self, at: usize) -> Vec<&str> {
        let path = self.path(at).into_iter();
        path.map(|part| self.parts[part].title.as_str())
            .filter(|title| !title.is_empty())
            .collect()
    }

    /// The names that are kept with the note, a line for each.
    pub fn names_list(&self, covered: &[Range<usize>]) -> String {
        let sheet = covered
            .iter()
            .map(|range| range.start)
            .min()
            .map(|from| suzuri_study::SheetWords::new(&self.text, from));
        let names = self.study.names.iter();
        names
            .filter(|name| !sheet.as_ref().is_some_and(|sheet| sheet.hides(&name.means)))
            .filter(|name| {
                !name.written.starts_with('@') && !name.means.is_empty() && !name.is_agents
            })
            .map(|name| format!("${}$: {}", name.written, name.means))
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn signs_of(&self, formula: usize) -> Vec<Sign> {
        self.rows
            .iter()
            .filter(|row| row.formula == formula)
            .flat_map(|row| row.signs.iter().cloned())
            .collect()
    }

    /// How a place is called for somebody who is at another one.
    pub fn name_of(&self, place: &Range<usize>, at: usize) -> String {
        let line = line_around(&self.text, at);
        if line.contains(&place.start) {
            return "on this line".into();
        }
        let direction = if place.start < at {
            "further up"
        } else {
            "further down"
        };
        let there = self.path(place.start).last().copied();
        match there.filter(|there| Some(there) != self.path(at).last()) {
            Some(part) if !self.parts[part].title.is_empty() => {
                format!("{}, {direction}", self.parts[part].title)
            }
            _ => direction.into(),
        }
    }

    /// Where the note has these words, if it has them once.
    fn find_words(&self, words: &str) -> Option<Range<usize>> {
        let mut wanted = String::new();
        let mut wanted_formulas = Vec::new();
        for (index, piece) in words.split('$').enumerate() {
            if index % 2 == 1 {
                wanted.push(FORMULA);
                wanted_formulas.push(signs::key(piece));
            } else {
                wanted.push_str(piece);
            }
        }
        let wanted = wanted.split_whitespace().collect::<Vec<_>>().join(" ");
        let wanted = wanted.trim_end_matches('.');
        if wanted.is_empty() {
            return None;
        }
        let mut found = self.paragraphs.iter().flat_map(|paragraph| {
            let flat = &paragraph.flat;
            let wanted_formulas = &wanted_formulas;
            flat.match_indices(wanted).filter_map(move |(at, found)| {
                let end = at + found.len();
                let is_word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
                let cuts_word = is_word(found.chars().next())
                    && is_word(flat[..at].chars().next_back())
                    || is_word(found.chars().next_back()) && is_word(flat[end..].chars().next());
                let first = flat[..at].matches(FORMULA).count();
                let has_formulas = wanted_formulas.iter().enumerate().all(|(index, wanted)| {
                    let formula = &paragraph.formulas[first + index];
                    signs::key(&self.text[formula.clone()]) == *wanted
                });
                (!cuts_word && has_formulas).then(|| paragraph.in_note(at..end))
            })
        });
        let only = found.next()?;
        found.next().is_none().then_some(only)
    }

    /// The parts a place is in, the outermost first.
    fn path(&self, at: usize) -> Vec<usize> {
        let mut path: Vec<usize> = Vec::new();
        let before = self.parts.iter().take_while(|part| part.start <= at);
        for (index, part) in before.enumerate() {
            while path
                .last()
                .is_some_and(|last| self.parts[*last].level >= part.level)
            {
                path.pop();
            }
            path.push(index);
        }
        path
    }

    /// Whether what is said at one place is said for the other: it is in the same
    /// part of the note, in one around it, or where the problem is stated.
    fn is_about(&self, said: usize, at: usize) -> bool {
        let (said, at) = (self.path(said), self.path(at));
        if at.starts_with(&said) {
            return true;
        }
        let between = said.last().copied().unwrap_or(0)..at.last().map_or(0, |last| last + 1);
        said.split_last().is_some_and(|(last, around)| {
            at.starts_with(around)
                && states_problem(&self.parts[*last].title)
                && self
                    .parts
                    .get(between)
                    .is_some_and(|parts| !parts.iter().any(|part| part.is_exercise))
        })
    }
}

/// Headings whose text is meant for all that comes with them. With a number it is
/// one of several.
fn states_problem(title: &str) -> bool {
    const TITLES: &[&str] = &[
        "question",
        "problem",
        "the problem",
        "problem statement",
        "statement",
        "given",
        "data",
        "notation",
        "notations",
        "symbols",
        "assumptions",
        "énoncé",
        "enoncé",
        "problème",
        "données",
        "symboles",
        "hypothèses",
    ];
    let title = title
        .trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | ')' | ' '))
        .trim_end_matches([':', '.', ' '])
        .to_lowercase();
    TITLES.contains(&title.as_str())
}

/// Whether a line begins one of several exercises, also where it is no heading.
fn begins_exercise(line: &str) -> bool {
    const WORDS: &[&str] = &[
        "exercise",
        "exercice",
        "problem",
        "problème",
        "question",
        "example",
        "exemple",
        "case",
        "cas",
    ];
    let line = line.trim_start_matches(['*', '_', ' ']).to_lowercase();
    WORDS.iter().any(|word| {
        line.strip_prefix(word)
            .is_some_and(|rest| rest.trim_start().starts_with(|c: char| c.is_ascii_digit()))
    })
}

fn rows(text: &str, study: &Study, known: &[String]) -> Vec<Row> {
    let mut rows = Vec::new();
    for (formula, read) in study.formulas.iter().enumerate() {
        let written = if read.rows.is_empty() {
            vec![(0, read.range.clone(), [].as_slice())]
        } else {
            read.rows
                .iter()
                .enumerate()
                .map(|(index, row)| {
                    // One without rows of its own has the whole of it.
                    let range = if read.rows.len() == 1 {
                        read.range.clone()
                    } else {
                        row.range.clone()
                    };
                    (index, range, row.marks.as_slice())
                })
                .collect()
        };
        for (index, range, marks) in written {
            // A piece that the file marks in just this place has its own meaning,
            // whatever its letters mean elsewhere.
            let mut found = marks
                .iter()
                .filter(|mark| !mark.found)
                .filter_map(|mark| {
                    let entry = mark.entry?;
                    let tex = text[mark.range.clone()].to_string();
                    (!study.names[entry].means.is_empty()).then(|| Sign {
                        range: mark.range.clone(),
                        key: format!("@{}", mark.name),
                        tex,
                        entry: Some(entry),
                        kind: SignKind::Plain,
                    })
                })
                .map(|sign| (sign.range.start, sign))
                .collect::<Vec<_>>();
            let marked = found
                .iter()
                .map(|(_, sign)| sign.range.clone())
                .collect::<Vec<_>>();
            for written in signs::signs(&text[range.clone()], known) {
                let Written {
                    range: at,
                    key,
                    kind,
                    order,
                } = written;
                let at = range.start + at.start..range.start + at.end;
                let is_marked = marked.iter().any(|marked| {
                    let is_part = kind == SignKind::Derivative
                        && *marked != at
                        && at.start <= marked.start
                        && marked.end <= at.end;
                    !is_part && marked.start < at.end && at.start < marked.end
                });
                if !is_marked {
                    let sign = Sign {
                        tex: text[at.clone()].to_string(),
                        range: at,
                        key,
                        entry: None,
                        kind,
                    };
                    found.push((range.start + order, sign));
                }
            }
            found.sort_by_key(|(order, sign)| (*order, sign.range.end));
            rows.push(Row {
                formula,
                index,
                range,
                signs: found.into_iter().map(|(_, sign)| sign).collect(),
            });
        }
    }
    rows
}

pub(crate) fn line_around(text: &str, at: usize) -> Range<usize> {
    let start = text[..at].rfind('\n').map_or(0, |found| found + 1);
    let end = text[at..].find('\n').map_or(text.len(), |found| at + found);
    start..end
}

/// Takes the marks of quotes and callouts off a line, and says how long they are.
pub(crate) fn quote_length(line: &str) -> usize {
    let rest = line.trim_start_matches([' ', '\t', '>']);
    if line[..line.len() - rest.len()].contains('>') {
        line.len() - rest.len()
    } else {
        0
    }
}

/// The paragraphs of a note, and what it is divided into.
fn split(text: &str, study: &Study) -> (Vec<Paragraph>, Vec<Part>) {
    enum In<'a> {
        Text,
        Properties,
        Fence(&'a str),
        /// Until this closes it.
        Hidden(&'static str),
    }
    let mut paragraphs = Vec::new();
    let mut parts = Vec::new();
    let mut open: Vec<Range<usize>> = Vec::new();
    let mut state = In::Text;
    let mut exercise_level = None;
    // What is said under a heading or in a callout about mistakes is one.
    let mut is_mistaken = false;
    let mut is_warned = false;
    let displays = study
        .formulas
        .iter()
        .filter(|formula| formula.display)
        .map(|formula| formula.range.start.saturating_sub(2)..formula.range.end + 2)
        .collect::<Vec<_>>();
    let mut close = |open: &mut Vec<Range<usize>>| {
        if !open.is_empty() {
            paragraphs.push(Paragraph::new(text, study, &std::mem::take(open)));
        }
    };
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        let at = start;
        start += line.len();
        let line = line.trim_end_matches(['\n', '\r']);
        let quoted = quote_length(line);
        let written = line[quoted..].trim_start();
        match state {
            In::Properties => {
                if line.trim_end() == "---" {
                    state = In::Text;
                }
                continue;
            }
            In::Fence(fence) => {
                if written.starts_with(fence)
                    && written.trim_start_matches(&fence[..1]).trim().is_empty()
                {
                    state = In::Text;
                }
                continue;
            }
            In::Hidden(end) => {
                if written.contains(end) {
                    state = In::Text;
                }
                continue;
            }
            In::Text => {}
        }
        if at == 0 && line.trim_end() == "---" {
            state = In::Properties;
            continue;
        }
        if let Some(fence) = ["```", "~~~"].into_iter().find(|f| written.starts_with(f)) {
            close(&mut open);
            state = In::Fence(fence);
            continue;
        }
        for (begins, ends) in [("%%", "%%"), ("<!--", "-->")] {
            if let Some(rest) = written.strip_prefix(begins)
                && !rest.contains(ends)
            {
                state = In::Hidden(ends);
            }
        }
        let is_hidden = written.starts_with("%%") || written.starts_with("<!--");
        let is_drawn = displays
            .iter()
            .any(|display| display.start < at + line.len() && at < display.end);
        let hashes = written.len() - written.trim_start_matches('#').len();
        let is_heading = (1..=6).contains(&hashes) && written[hashes..].starts_with([' ', '\t']);
        let title = if is_heading {
            written[hashes..].trim()
        } else {
            callout_title(written).unwrap_or(written)
        };
        if is_heading {
            is_mistaken = is_about_mistakes(title);
        }
        is_warned = quoted > 0 && (is_warned || is_warning(written));
        let is_exercise = begins_exercise(title);
        if is_heading || is_exercise {
            // Exercises that are no headings are all on one level, half a step
            // under the heading before the first of them.
            let level = if is_heading {
                hashes * 2
            } else {
                *exercise_level
                    .get_or_insert_with(|| parts.last().map_or(1, |part: &Part| part.level + 1))
            };
            let title = if is_heading { title } else { "" };
            parts.push(Part {
                start: at,
                level,
                title: plain(title.trim_end_matches('#').trim_end()),
                is_exercise,
            });
        }
        let ends_paragraph = written.is_empty()
            || is_heading
            || is_hidden
            || is_drawn
            || is_mistaken
            || is_warned
            || written.starts_with('|')
            || written.starts_with("[^")
            || callout_title(written).is_some();
        if ends_paragraph {
            close(&mut open);
            continue;
        }
        let words = without_list_mark(written);
        // An item of a list says something by itself.
        if words.len() != written.len() {
            close(&mut open);
        }
        let first = at + line.len() - words.len();
        open.push(first..at + line.len());
    }
    close(&mut open);
    (paragraphs, parts)
}

fn is_warning(line: &str) -> bool {
    const KINDS: &[&str] = &[
        "warning",
        "caution",
        "attention",
        "danger",
        "error",
        "failure",
        "fail",
        "missing",
        "bug",
        "question",
        "help",
        "faq",
        "example",
    ];
    let kind = line
        .strip_prefix("[!")
        .and_then(|line| line.split_once(']'));
    kind.is_some_and(|(kind, title)| {
        KINDS.contains(&kind.trim().to_lowercase().as_str()) || is_about_mistakes(title)
    })
}

fn is_about_mistakes(title: &str) -> bool {
    const WORDS: &[&str] = &[
        "mistake", "mistakes", "wrong", "trap", "traps", "pitfall", "pitfalls", "erreur",
        "erreurs", "piège", "pièges",
    ];
    title
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| WORDS.contains(&word))
}

fn callout_title(line: &str) -> Option<&str> {
    let (_, title) = line.strip_prefix("[!")?.split_once(']')?;
    Some(title.trim_start_matches(['+', '-']).trim())
}

fn without_list_mark(line: &str) -> &str {
    if let Some(rest) = ["- ", "* ", "+ "].iter().find_map(|m| line.strip_prefix(m)) {
        return rest.trim_start();
    }
    let rest = line.trim_start_matches(|c: char| c.is_ascii_digit());
    if rest.len() < line.len()
        && let Some(rest) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") "))
    {
        return rest.trim_start();
    }
    line
}

/// A title as it is read: emphasis goes, formulas stay in their dollars.
fn plain(title: &str) -> String {
    title
        .split('$')
        .enumerate()
        .map(|(index, piece)| match index % 2 {
            0 => piece.replace(['*', '_', '`'], ""),
            _ => format!("${piece}$"),
        })
        .collect()
}

impl Paragraph {
    fn new(text: &str, study: &Study, lines: &[Range<usize>]) -> Self {
        let mut paragraph = Self {
            flat: String::new(),
            places: Vec::new(),
            formulas: Vec::new(),
        };
        let mut next = study
            .formulas
            .partition_point(|formula| formula.range.end < lines[0].start);
        let mut from = 0;
        for line in lines {
            paragraph.push(' ', line.start);
            let mut at = line.start.max(from);
            while at < line.end {
                while study
                    .formulas
                    .get(next)
                    .is_some_and(|formula| formula.range.end < at)
                {
                    next += 1;
                }
                let formula = study
                    .formulas
                    .get(next)
                    .filter(|formula| !formula.display && formula.range.start == at + 1);
                if let Some(formula) = formula {
                    paragraph.push(FORMULA, at);
                    paragraph.formulas.push(formula.range.clone());
                    at = formula.range.end + 1;
                    from = at;
                    continue;
                }
                let Some(character) = text[at..].chars().next() else {
                    break;
                };
                if character != '*' {
                    paragraph.push(character, at);
                }
                at += character.len_utf8();
            }
        }
        paragraph
    }

    /// One blank stands for any number of them.
    fn push(&mut self, character: char, at: usize) {
        let character = if character.is_whitespace() {
            if self.flat.is_empty() || self.flat.ends_with(' ') {
                return;
            }
            ' '
        } else {
            character
        };
        self.places.push((self.flat.len(), at));
        self.flat.push(character);
    }

    fn in_note(&self, range: Range<usize>) -> Range<usize> {
        let first = self.places.partition_point(|(flat, _)| *flat < range.start);
        let last = self.places.partition_point(|(flat, _)| *flat < range.end);
        let start = self.places.get(first).map_or(0, |place| place.1);
        let end = last.checked_sub(1).and_then(|last| {
            let (flat, at) = *self.places.get(last)?;
            let character = self.flat[flat..].chars().next()?;
            let formula = self
                .formulas
                .iter()
                .find(|formula| character == FORMULA && formula.start == at + 1);
            Some(formula.map_or(at + character.len_utf8(), |formula| formula.end + 1))
        });
        start..end.unwrap_or(start)
    }

    /// A part of the flat text with its formulas in dollars.
    fn quote(&self, text: &str, range: Range<usize>) -> String {
        let mut next = self.flat[..range.start].matches(FORMULA).count();
        let mut quote = String::new();
        for character in self.flat[range].chars() {
            if character != FORMULA {
                quote.push(character);
                continue;
            }
            let formula = text[self.formulas[next].clone()].trim();
            quote.push('$');
            quote.extend(formula.split_whitespace().flat_map(|word| [word, " "]));
            quote.truncate(quote.trim_end().len());
            quote.push('$');
            next += 1;
        }
        quote
    }

    /// The sentences, without the blanks between them.
    fn sentences(&self) -> Vec<Range<usize>> {
        const SHORTENED: &[&str] = &[
            "e.g", "i.e", "cf", "fig", "eq", "eqs", "approx", "resp", "vs", "no", "ch", "sec",
            "ex", "p", "pp", "etc", "ca", "c.-à-d",
        ];
        let flat = &self.flat;
        let mut sentences = Vec::new();
        let mut start = 0;
        for (at, character) in flat.char_indices() {
            if !matches!(character, '.' | '!' | '?') {
                continue;
            }
            let end = at + character.len_utf8();
            let rest = &flat[end..];
            let is_followed = rest.is_empty()
                || rest.strip_prefix(' ').is_some_and(|rest| {
                    rest.starts_with(|c: char| c.is_uppercase() || c == FORMULA || c == '(')
                });
            let word = flat[start..at].rsplit([' ', '(']).next().unwrap_or("");
            let is_short = character == '.'
                && (SHORTENED.contains(&word.to_lowercase().as_str())
                    || word.chars().count() == 1 && word.chars().all(char::is_alphabetic));
            if is_followed && !(is_short && !rest.is_empty()) {
                sentences.push(start..end);
                start = end + (rest.len() - rest.trim_start().len());
            }
        }
        if start < flat.len() {
            sentences.push(start..flat.len());
        }
        sentences
    }

    /// The clauses that say what a sign is: `$E$ is the stiffness`, at the
    /// start of a sentence, or after "where" and in the list that follows it.
    fn said(&self, text: &str) -> Vec<Said> {
        let mut said = Vec::new();
        for sentence in self.sentences() {
            let flat = &self.flat[sentence.clone()];
            // Links, code and the like are not plain words, and a question or a
            // condition says nothing.
            if flat.contains(['[', ']', '`', '<', '\\', '?', '=']) || !is_statement(flat) {
                continue;
            }
            let mut clauses: Vec<(usize, usize)> = Vec::new();
            let mut is_list = false;
            for (at, sign) in flat.match_indices(FORMULA) {
                let after = at + sign.len();
                let before = flat[..at].trim_end();
                let link = link_before(before);
                let begins = match link {
                    Link::Start => true,
                    Link::Where | Link::With => {
                        is_list = true;
                        true
                    }
                    Link::Next => is_list,
                    Link::None => false,
                };
                let is_with = matches!(link, Link::With | Link::Next);
                if begins && says_what(&flat[after..], is_with) {
                    if let Some(last) = clauses.last_mut() {
                        last.1 = last.1.min(without_link(before).len());
                    }
                    clauses.push((at, flat.len()));
                }
            }
            for (start, end) in clauses {
                let clause = flat[start..end].trim_end_matches(['.', ',', ';', ':', ' ', '!']);
                let clause = clause.split("; ").next().unwrap_or(clause);
                let opened = clause.matches('(').count() < clause.matches(')').count();
                let clause = if opened {
                    clause.trim_end_matches([')', '.'])
                } else {
                    clause
                };
                let words = clause.len() - FORMULA.len_utf8();
                const LONGEST: usize = 240;
                if words > LONGEST || !is_statement(clause) {
                    continue;
                }
                let start = sentence.start + start;
                let index = self.flat[..start].matches(FORMULA).count();
                let formula = &text[self.formulas[index].clone()];
                let Some(key) = only_sign(formula) else {
                    continue;
                };
                let end = start + clause.len();
                let words = self.quote(text, start + FORMULA.len_utf8()..end);
                said.push(Said {
                    key,
                    range: self.in_note(start..end),
                    words: words.trim().to_string(),
                });
            }
        }
        said
    }

    /// Every place that might say what a sign is, however it is worded.
    fn hinted(&self, text: &str) -> Vec<Said> {
        let mut hinted = Vec::new();
        for (index, (at, sign)) in self.flat.match_indices(FORMULA).enumerate() {
            let after = at + sign.len();
            let Some(length) = hint_length(&self.flat[after..]) else {
                continue;
            };
            let Some(key) = only_sign(&text[self.formulas[index].clone()]) else {
                continue;
            };
            hinted.push(Said {
                key,
                range: self.in_note(at..after + length),
                words: self.quote(text, after..after + length),
            });
        }
        hinted
    }
}

/// The key of a formula that is one sign and nothing else.
fn only_sign(formula: &str) -> Option<String> {
    let key = signs::key(formula);
    let signs = signs::signs(formula, &[]);
    signs.iter().any(|sign| sign.key == key).then_some(key)
}

/// How long the words after a sign are that may give it a meaning.
fn hint_length(after: &str) -> Option<usize> {
    const DENIALS: &[&str] = &[
        " is not ",
        " isn't ",
        " isn’t ",
        " is no longer ",
        " is now ",
        " n'est ",
        " n’est ",
        " be the ",
        " be a ",
        " be an ",
        " means ",
        " soit ",
        " becomes the ",
    ];
    let end_of = |ends: &[char]| after.find(ends).unwrap_or(after.len());
    if let Some(rest) = after.strip_prefix(" (") {
        let is_name = ARTICLES.iter().any(|article| rest.starts_with(article));
        return is_name.then(|| end_of(&[')']));
    }
    if let Some(rest) = after.strip_prefix(", ") {
        // "$F$, the load, is small", and no list of several.
        let end = rest.find([',', '.', FORMULA])?;
        let is_name = rest[end..].starts_with(',')
            && ARTICLES.iter().any(|article| rest.starts_with(article));
        return is_name.then_some(end + 2);
    }
    let is_hint = says_what(after, false) || DENIALS.iter().any(|denial| after.starts_with(denial));
    is_hint.then(|| end_of(&[',', ';', '.', ':', ')']))
}

/// What is said of a sign without the words that lead to it.
fn meaning(words: &str) -> String {
    let words = words.trim_start_matches([' ', ',', '(']).to_lowercase();
    let mut rest = words.as_str();
    for lead in [VERBS, &["be ", "means "], ARTICLES] {
        rest = lead
            .iter()
            .find_map(|lead| rest.strip_prefix(lead))
            .unwrap_or(rest);
    }
    let rest = ARTICLES
        .iter()
        .find_map(|article| rest.strip_prefix(article))
        .unwrap_or(rest);
    rest.trim().to_string()
}

/// These lead from a sign to its meaning.
const VERBS: &[&str] = &[
    "is the ",
    "is a ",
    "is an ",
    "is its ",
    "is their ",
    "denotes ",
    "stands for ",
    "designates ",
    "represents ",
    "est le ",
    "est la ",
    "est l'",
    "est l’",
    "est un ",
    "est une ",
    "désigne ",
    "représente ",
];
const ARTICLES: &[&str] = &[
    "the ", "a ", "an ", "its ", "le ", "la ", "l'", "l’", "un ", "une ",
];

enum Link {
    /// The sentence begins here.
    Start,
    Where,
    /// After "with" no verb is needed.
    With,
    /// The next in a list.
    Next,
    None,
}

fn link_before(before: &str) -> Link {
    let words = before.to_lowercase();
    let words = words.trim_end_matches([',', ':']);
    if words.is_empty() || matches!(words, "here" | "ici" | "in it") {
        return Link::Start;
    }
    let (rest, last) = words.rsplit_once(' ').unwrap_or(("", words));
    let last = last.trim_start_matches('(');
    let is_apart = rest.is_empty()
        || rest.ends_with([',', ';', ':', '.', FORMULA])
        || words.ends_with("(where")
        || words.ends_with("(with");
    match last {
        "where" | "où" => Link::Where,
        "with" | "avec" if is_apart => Link::With,
        "and" | "et" => Link::Next,
        _ if before.ends_with([',', ';']) => Link::Next,
        _ => Link::None,
    }
}

/// What comes before the word that leads on to the next in a list.
fn without_link(before: &str) -> &str {
    let mut rest = before.trim_end_matches([',', ';', ' ']);
    for word in [" and", " et", " where", " où", " with", " avec"] {
        rest = rest.strip_suffix(word).unwrap_or(rest);
    }
    rest.trim_end_matches([',', ';', ' '])
}

/// Whether the words after a sign tell what it is, and not how large, how good or
/// how much like another it is.
fn says_what(after: &str, needs_no_verb: bool) -> bool {
    /// These begin a judgement or a comparison.
    const OTHER: &[&str] = &[
        "same",
        "only",
        "first",
        "second",
        "third",
        "right",
        "wrong",
        "correct",
        "true",
        "false",
        "quantity",
        "thing",
        "value",
        "variable",
        "parameter",
        "letter",
        "symbol",
        "largest",
        "smallest",
        "greatest",
        "biggest",
        "highest",
        "lowest",
        "larger",
        "smaller",
        "greater",
        "higher",
        "lower",
        "last",
        "next",
        "most",
        "least",
        "best",
        "worst",
        "main",
        "key",
        "one",
        "other",
        "opposite",
        "answer",
        "result",
        "reason",
        "cause",
        "unknown",
        "case",
        "problem",
        "function",
        "constant",
        "maximum",
        "minimum",
        "scalar",
        "multiple",
        "good",
        "bad",
        "small",
        "large",
        "little",
        "lot",
        "bit",
        "way",
        "mistake",
        "trap",
        "même",
        "seul",
        "seule",
        "plus",
        "premier",
        "première",
        "dernier",
        "dernière",
        "bon",
        "bonne",
        "vrai",
        "vraie",
        "faux",
        "fausse",
        "quantité",
        "grandeur",
        "valeur",
        "paramètre",
        "réponse",
        "résultat",
        "inconnue",
        "fonction",
        "constante",
    ];
    let Some(after) = after.strip_prefix(' ') else {
        return false;
    };
    let starts = |words: &[&str]| words.iter().find_map(|word| after.strip_prefix(word));
    let rest = starts(VERBS).or_else(|| needs_no_verb.then(|| starts(ARTICLES)).flatten());
    let Some(rest) = rest else {
        return false;
    };
    let rest = ARTICLES
        .iter()
        .find_map(|article| rest.strip_prefix(article))
        .unwrap_or(rest);
    let first = rest
        .split(|c: char| !c.is_alphanumeric())
        .next()
        .unwrap_or("")
        .to_lowercase();
    !first.is_empty() && !OTHER.contains(&first.as_str())
}

/// Whether the sentence says that something is so, for good.
fn is_statement(sentence: &str) -> bool {
    const DOUBT: &[&str] = &[
        "not",
        "never",
        "no",
        "if",
        "unless",
        "would",
        "could",
        "might",
        "may",
        "suppose",
        "assume",
        "imagine",
        "instead",
        "wrong",
        "otherwise",
        "whether",
        "case",
        "pas",
        "si",
        "jamais",
        "supposons",
        "sinon",
        "cas",
    ];
    !sentence
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| DOUBT.contains(&word))
        && !sentence.contains("n't")
        && !sentence.contains("n’t")
}
