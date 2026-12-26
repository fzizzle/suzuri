//! What a note says about its signs: the lines of its second file, and the
//! sentences of the note that plainly tell what a sign is. Nothing is worked
//! out. What could be about another sign, or could be meant in another way,
//! counts as not said.

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

use suzuri_study::{
    KeptReason, RowAt, Study, one_line,
    parts::{self, Line, Parts, callout_title, heading_hashes, states_problem},
    rows_with, which_of,
};

use crate::{
    keep::{self, Entry},
    signs::{self, SignKind, Written},
    values,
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
    /// What the agent said and was kept, while its row is in the note.
    kept: Vec<KeptSign>,
    /// The signs of the list, by their keys. `None` for one that the list has
    /// with two meanings.
    named: HashMap<String, Option<usize>>,
    paragraphs: Vec<Paragraph>,
    said: Vec<Said>,
    /// Where a sign may get another meaning in words that are not plain enough
    /// to be quoted.
    hinted: Vec<Said>,
    /// Where a sign gets its value.
    values: Vec<Said>,
    parts: Parts,
}

#[derive(Debug)]
struct KeptSign {
    key: String,
    entry: Entry,
    /// The places of the formulas that have its row.
    formulas: Vec<usize>,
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
    /// The clause, including the sign.
    range: Range<usize>,
    /// The words that name the sign.
    words: String,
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
        let paragraphs = split(&text, &study);
        let parts = Parts::new(&text);
        let said = paragraphs
            .iter()
            .flat_map(|paragraph| paragraph.said(&text))
            .collect::<Vec<_>>();
        let hinted = paragraphs
            .iter()
            .flat_map(|paragraph| paragraph.hinted(&text))
            .collect();
        let values = paragraphs
            .iter()
            .flat_map(|paragraph| paragraph.values(&text))
            .collect();
        let known = named
            .keys()
            .chain(said.iter().map(|said| &said.key))
            .cloned()
            .collect::<Vec<_>>();
        let rows = rows(&text, &study, &known);
        let mut kept = file.map(keep::entries).unwrap_or_default();
        kept.retain(|entry| entry.sign.is_some());
        let places = rows_with(
            &study,
            &text,
            kept.iter().map(|entry| (entry.row.as_str(), entry.nth)),
        );
        let kept = kept
            .into_iter()
            .zip(places)
            .filter_map(|(entry, places)| {
                Some(KeptSign {
                    key: signs::key(entry.sign.as_ref()?),
                    entry,
                    formulas: places.into_iter().map(|row| row.formula).collect(),
                })
            })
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
            values,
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
        if matches!(reply, Reply::Says(_)) {
            return reply;
        }
        if let Some(entry) = self.kept(&sign.key, at) {
            return Reply::Kept(entry.clone());
        }
        match self.value(sign, at, self.text.len()).unwrap_or(reply) {
            Reply::Silent if sign.kind == SignKind::Derivative => {
                signs::in_general(&sign.tex).map_or(Reply::Silent, Reply::General)
            }
            reply => reply,
        }
    }

    /// What was kept of a sign for a place of the note. Another exercise can have the same letter
    /// for something else.
    pub fn kept(&self, key: &str, at: usize) -> Option<&Entry> {
        let asked = self.row_at(at).map(|row| row.formula);
        let kept = self.kept.iter().filter(|kept| kept.key == key);
        kept.filter_map(|kept| {
            let start = |formula: usize| self.study.formulas[formula].range.start;
            let nearness = kept.formulas.iter().filter_map(|&formula| {
                if Some(formula) == asked {
                    return Some(usize::MAX);
                }
                self.parts.nearness(start(formula), at)
            });
            Some((nearness.max()?, &kept.entry))
        })
        // Of two that are as near it is the one kept last.
        .max_by_key(|(nearness, _)| *nearness)
        .map(|(_, entry)| entry)
    }

    /// The row to keep an answer with that was asked for at a place without a formula.
    pub fn row_with(&self, sign: &Sign, at: usize) -> Option<&Row> {
        let has_sign = |row: &&Row| row.signs.iter().any(|other| other.key == sign.key);
        let rows = self.rows.iter().filter(has_sign);
        rows.filter(|row| self.parts.is_about(row.range.start, at))
            .min_by_key(|row| row.range.start.abs_diff(at))
    }

    /// Which row this is, if one that reads the same stands where the letters can mean something
    /// else.
    pub fn which_for_signs(&self, row: &Row) -> Option<[usize; 2]> {
        let words = |row: &Row| one_line(&self.text[row.range.clone()]);
        let own = words(row);
        let is_elsewhere = |other: &Row| {
            words(other) == own && !self.parts.is_about(row.range.start, other.range.start)
        };
        self.rows
            .iter()
            .any(is_elsewhere)
            .then(|| self.which_of(row))
            .flatten()
    }

    /// A disagreement further down must not hide an answer the reader can still see.
    pub fn above_sheet(&self, sign: &Sign, at: usize, from: usize) -> Option<Reply> {
        let mut reply = self.says(sign, at, from);
        if !matches!(reply, Reply::Says(_)) && self.kept(&sign.key, at).is_none() {
            reply = self.value(sign, at, from).unwrap_or(reply);
        }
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

    /// The derivative or the named piece that a sign is in, the smallest one.
    pub fn whole_around(&self, sign: &Sign) -> Option<Sign> {
        self.rows
            .iter()
            .flat_map(|row| &row.signs)
            .filter(|other| {
                (other.kind == SignKind::Derivative || other.entry.is_some())
                    && other.range != sign.range
                    && other.range.start <= sign.range.start
                    && sign.range.end <= other.range.end
            })
            .min_by_key(|other| other.range.len())
            .cloned()
    }

    /// Where the sign stands and does not mean something else than it does at `at`.
    pub fn places_of(&self, sign: &Sign, at: usize) -> HashSet<usize> {
        let end = self.text.len();
        let here = self.says(sign, at, end);
        let means_same = |there: usize| match (&here, self.says(sign, there, end)) {
            (Reply::Says(here), Reply::Says(there)) => {
                meaning(&here.words) == meaning(&there.words)
            }
            // The note speaks of two meanings there.
            (Reply::Says(_), Reply::Silent) | (Reply::Silent, Reply::Says(_)) => false,
            // Exercises have their letters for themselves.
            _ => {
                self.parts.is_same_exercise(at, there)
                    || self.parts.is_about(at, there)
                    || self.parts.is_about(there, at)
            }
        };
        // What is said counts for a whole part.
        let mut by_part = HashMap::new();
        self.rows
            .iter()
            .flat_map(|row| &row.signs)
            .filter(|other| other.key == sign.key)
            .map(|other| other.range.start)
            .filter(|&there| {
                let part = self.parts.path(there).last().copied();
                *by_part.entry(part).or_insert_with(|| means_same(there))
            })
            .collect()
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
            of_sign.partition(|said| self.parts.is_about(said.range.start, at));
        let agree = |said: &[&Said]| {
            // "Find the speed $v$" and "$v$ is the speed" agree.
            fn name(said: &Said) -> &str {
                said.words.strip_prefix("is the ").unwrap_or(&said.words)
            }
            said.windows(2)
                .all(|two| name(two[0]).eq_ignore_ascii_case(name(two[1])))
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

    /// The value that a sentence for this place gives the sign, if it is only one. Of another part
    /// of the same exercise only the place is told.
    fn value(&self, sign: &Sign, at: usize, end: usize) -> Option<Reply> {
        let is_counted_along = |other: &Sign| values::is_counted_along(&sign.key, &other.key);
        let mut signs = self.rows.iter().flat_map(|row| &row.signs);
        if sign.entry.is_some() || self.named.contains_key(&sign.key) || signs.any(is_counted_along)
        {
            return None;
        }
        let of_sign = self
            .values
            .iter()
            .filter(|value| value.key == sign.key && value.range.end <= end)
            .filter(|value| self.parts.is_same_exercise(value.range.start, at))
            .map(|value| (self.parts.nearness(value.range.start, at), value))
            .collect::<Vec<_>>();
        let nearest = of_sign.iter().map(|(nearness, _)| *nearness).max()?;
        let mut near = of_sign
            .iter()
            .filter(|(nearness, _)| *nearness == nearest)
            .map(|(_, value)| *value);
        let first = near.next()?;
        if !near.all(|value| value.words == first.words) {
            return None;
        }
        Some(match nearest {
            Some(_) => Reply::Says(Answer {
                tex: sign.tex.clone(),
                words: first.words.clone(),
                place: Some(first.range.clone()),
            }),
            None => Reply::Elsewhere(first.range.clone()),
        })
    }

    /// Whether the note seems to use the sign for something else as well, where it
    /// speaks of `at`.
    fn is_contested(&self, said: &Said, at: usize, end: usize) -> bool {
        let meaning = meaning(&said.words);
        self.hinted
            .iter()
            .filter(|hint| {
                hint.key == said.key
                    && hint.range.end <= end
                    && self.parts.is_about(hint.range.start, at)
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
        let path = self.parts.path(at).into_iter().rev();
        path.map(|part| part + 1).collect()
    }

    /// Whether a section states the problem that is solved at a place.
    pub fn states_problem_for(&self, section: usize, at: usize) -> bool {
        let part = section.checked_sub(1).and_then(|part| self.parts.get(part));
        part.is_some_and(|part| states_problem(&part.title) && self.parts.is_about(part.start, at))
    }

    /// Where the headings over a place stand in the note, the outermost first and without their
    /// hashes.
    pub fn headings_above(&self, at: usize) -> Vec<Range<usize>> {
        let path = self
            .parts
            .path(at)
            .into_iter()
            .map(|part| &self.parts[part]);
        path.filter(|part| !part.title.is_empty())
            .map(|part| {
                let line = line_around(&self.text, part.start);
                let written = &self.text[line.clone()];
                let hashes = written.find('#').unwrap_or(0);
                let title = written[hashes..].trim_start_matches('#');
                line.end - title.len()..line.end
            })
            .collect()
    }

    /// Only definitions of signs visible on the page belong in the question.
    pub fn names_list(
        &self,
        covered: &[Range<usize>],
        visible: impl Fn(&Range<usize>) -> bool,
    ) -> String {
        if self.study.names.is_empty() {
            return String::new();
        }
        let signs = self.rows.iter().flat_map(|row| row.signs.iter());
        let (keys, hidden): (Vec<_>, Vec<_>) = signs.partition(|sign| visible(&sign.range));
        let keys_of = |signs: Vec<&Sign>| {
            let keys = signs.into_iter().map(|sign| sign.key.clone());
            keys.collect::<HashSet<_>>()
        };
        let (keys, hidden) = (keys_of(keys), keys_of(hidden));
        // The list may have a sign without the index it has on the page.
        let is_begun_by = |key: &str| {
            keys.iter()
                .filter_map(|longer| longer.strip_prefix(key))
                .any(|index| index.starts_with(['_', '^']))
        };
        let sheet = covered
            .iter()
            .map(|range| range.start)
            .min()
            .map(|from| suzuri_study::SheetWords::new(&self.text, from));
        let names = self.study.names.iter();
        names
            .filter(|name| !sheet.as_ref().is_some_and(|sheet| sheet.hides(&name.means)))
            .filter(|name| {
                let key = signs::key(&name.written);
                !name.written.starts_with('@')
                    && !name.means.is_empty()
                    && !name.is_agents
                    && (keys.contains(&key) || (!hidden.contains(&key) && is_begun_by(&key)))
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
        let there = self.parts.path(place.start).last().copied();
        match there.filter(|there| Some(there) != self.parts.path(at).last()) {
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
            let written = signs::signs(&text[range.clone()], known);
            // A piece with several signs is a thing of its own, and so is each of them.
            let holds = |piece: &Range<usize>, at: &Range<usize>| {
                piece != at && piece.start <= at.start && at.end <= piece.end
            };
            let has_several = |piece: &Range<usize>| {
                let own = written.iter().map(|written| &written.range);
                let inside =
                    own.filter(|at| holds(piece, &(range.start + at.start..range.start + at.end)));
                inside.count() > 1
            };
            let marked = marked
                .iter()
                .map(|piece| (piece, has_several(piece)))
                .collect::<Vec<_>>();
            for written in &written {
                let Written {
                    range: at,
                    key,
                    kind,
                    order,
                } = written.clone();
                let at = range.start + at.start..range.start + at.end;
                let is_marked = marked.iter().any(|&(marked, has_several)| {
                    let is_part = kind == SignKind::Derivative && holds(&at, marked)
                        || has_several && holds(marked, &at);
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

/// The paragraphs of a note, and what it is divided into.
fn split(text: &str, study: &Study) -> Vec<Paragraph> {
    let mut paragraphs = Vec::new();
    let mut open: Vec<Range<usize>> = Vec::new();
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
    for line in parts::lines(text) {
        let Line::Text {
            start: at,
            line,
            quoted,
            written,
            is_hidden,
        } = line
        else {
            close(&mut open);
            continue;
        };
        let is_drawn = displays
            .iter()
            .any(|display| display.start < at + line.len() && at < display.end);
        let hashes = heading_hashes(written);
        if let Some(hashes) = hashes {
            is_mistaken = is_about_mistakes(written[hashes..].trim());
        }
        is_warned = quoted > 0 && (is_warned || is_warning(written));
        let ends_paragraph = written.is_empty()
            || hashes.is_some()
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
    paragraphs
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
            // An instruction may give the name just before the sign.
            if let Some(name) = requested_quantity(flat) {
                let end = sentence.start + flat.trim_end_matches('.').len();
                let start = end - FORMULA.len_utf8() - 1 - name.len();
                let index = self.flat[..start].matches(FORMULA).count();
                if let Some(key) = only_sign(&text[self.formulas[index].clone()]) {
                    said.push(Said {
                        key,
                        range: self.in_note(start..end),
                        words: name.to_string(),
                    });
                }
                continue;
            }
            // A legend below a formula often leaves out every "is the".
            // Require parallel entries, so a sentence about one sign is not a name.
            if let Some(entries) = legend(flat) {
                for (start, words) in entries {
                    let start = sentence.start + start;
                    let index = self.flat[..start].matches(FORMULA).count();
                    if let Some(key) = only_sign(&text[self.formulas[index].clone()]) {
                        let end = start + FORMULA.len_utf8() + 1 + words.len();
                        said.push(Said {
                            key,
                            range: self.in_note(start..end),
                            words: words.to_string(),
                        });
                    }
                }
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

    /// The formulas that give a sign its value.
    fn values(&self, text: &str) -> Vec<Said> {
        let mut found = Vec::new();
        for sentence in self.sentences() {
            let flat = &self.flat[sentence.clone()];
            if flat.contains('?') || !is_statement(flat) {
                continue;
            }
            let before = self.flat[..sentence.start].matches(FORMULA).count();
            let mut last = 0;
            let mut is_place = false;
            for (index, (at, formula)) in (before..).zip(flat.match_indices(FORMULA)) {
                let end = at + formula.len();
                let after = &flat[end..];
                is_place = values::is_a_place(&flat[..at], after)
                    || is_place && values::goes_on(&flat[last..at]);
                last = end;
                let written = &text[self.formulas[index].clone()];
                if is_place {
                    continue;
                }
                for given in values::given(written) {
                    let unit = values::unit(given.value, after);
                    let end = unit.map_or(end, |unit| end + unit.end);
                    let unit = &flat[at + formula.len()..end];
                    found.push(Said {
                        key: given.key,
                        range: self.in_note(sentence.start + at..sentence.start + end),
                        words: format!("is ${}${unit}", one_line(given.value)),
                    });
                }
            }
        }
        found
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

/// Only a direct request ending in a labelled sign, as in "Find the speed $v$."
fn requested_quantity(sentence: &str) -> Option<&str> {
    let before = sentence
        .trim_end_matches('.')
        .strip_prefix("Find the ")?
        .strip_suffix(FORMULA)?
        .strip_suffix(' ')?;
    let name = before
        .rsplit_once(" and the ")
        .map_or(before, |(_, name)| name);
    is_quantity(name).then_some(name)
}

/// Short labels in a list such as "$m$ mass, $v$ speed". A shared
/// punctuation pattern alone would also match "$m$ rises, $v$ falls".
fn legend(sentence: &str) -> Option<Vec<(usize, &str)>> {
    if !sentence.starts_with(FORMULA) {
        return None;
    }
    let mut entries = Vec::new();
    let mut start = 0;
    for part in sentence.trim_end_matches('.').split([',', ';']) {
        let item = part.trim_start();
        let item = item.strip_prefix("and ").unwrap_or(item);
        let words = item.strip_prefix(FORMULA)?.strip_prefix(' ')?;
        // A unit in parentheses belongs to the label. Never read an
        // equation or a further clause as a unit.
        let name = if let Some((name, unit)) = words.split_once(" (") {
            if !unit
                .strip_suffix(')')?
                .chars()
                .all(|c| c.is_alphanumeric() || "/·^-".contains(c))
            {
                return None;
            }
            name
        } else {
            words
        };
        if !is_quantity(name) {
            return None;
        }
        entries.push((start + part.len() - item.len(), words));
        start += part.len() + 1;
    }
    (entries.len() >= 2).then_some(entries)
}

fn is_quantity(name: &str) -> bool {
    const NOUNS: &[&str] = &[
        "area",
        "density",
        "mass",
        "load",
        "speed",
        "velocity",
        "acceleration",
        "displacement",
        "length",
        "force",
        "moment",
        "pressure",
        "temperature",
        "volume",
        "time",
        "stress",
        "strain",
        "stiffness",
        "power",
        "inertia",
        "energy",
        "height",
        "width",
        "depth",
    ];
    const MODIFIERS: &[&str] = &[
        "distributed",
        "vertical",
        "horizontal",
        "linear",
        "angular",
        "axial",
        "cross-sectional",
        "bending",
        "second",
        "initial",
        "final",
        "total",
        "normal",
        "shear",
        "fluid",
    ];
    let (name, unit) = name
        .split_once(" per unit ")
        .or_else(|| name.split_once(" of "))
        .map_or((name, None), |(name, unit)| (name, Some(unit)));
    let (modifier, noun) = name
        .split_once(' ')
        .map_or((None, name), |(first, last)| (Some(first), last));
    NOUNS.contains(&noun)
        && modifier.is_none_or(|word| MODIFIERS.contains(&word))
        && unit.is_none_or(|word| NOUNS.contains(&word))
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
