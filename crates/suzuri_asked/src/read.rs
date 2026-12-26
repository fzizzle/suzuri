//! A note with the signs of its formulas, and what can be answered when somebody asks what one is.

use std::{collections::HashSet, ops::Range};

use suzuri_study::{
    KeptReason, RowAt, Study,
    meanings::{
        Meaning, Meanings, is_same_meaning,
        signs::{self, SignKind, Written},
    },
    one_line,
    parts::states_problem,
    rows_with, which_of,
};

use crate::keep::{self, Entry};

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
    meanings: Meanings,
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
        let meanings = Meanings::new(&text, &study.names, &study.formulas);
        let known = meanings.keys().cloned().collect::<Vec<_>>();
        let mut rows = rows(&text, &study, &known);
        for row in &mut rows {
            row.signs.retain(|sign| {
                sign.entry.is_some() || !meanings.is_unit_or_constant(sign.range.start)
            });
        }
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
            meanings,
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
                self.meanings.parts.nearness(start(formula), at)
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
        rows.filter(|row| self.meanings.parts.is_about(row.range.start, at))
            .min_by_key(|row| row.range.start.abs_diff(at))
    }

    /// Which row this is, if one that reads the same stands where the letters can mean something
    /// else.
    pub fn which_for_signs(&self, row: &Row) -> Option<[usize; 2]> {
        let words = |row: &Row| one_line(&self.text[row.range.clone()]);
        let own = words(row);
        let is_elsewhere = |other: &Row| {
            words(other) == own
                && !self
                    .meanings
                    .parts
                    .is_about(row.range.start, other.range.start)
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
                && self.meanings.is_said_below(&sign.key, from)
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
        let told_as = self.meanings.told_as(&sign.key);
        let means_same = |there: usize| match (&here, self.says(sign, there, end)) {
            (Reply::Says(here), Reply::Says(there)) => is_same_meaning(&here.words, &there.words),
            // The note speaks of two meanings there.
            (Reply::Says(_), Reply::Silent) | (Reply::Silent, Reply::Says(_)) => false,
            // Exercises have their letters for themselves.
            _ => {
                self.meanings.parts.is_same_exercise(at, there)
                    || self.meanings.parts.is_about(at, there)
                    || self.meanings.parts.is_about(there, at)
            }
        };
        self.rows
            .iter()
            .flat_map(|row| &row.signs)
            .filter(|other| self.meanings.told_as(&other.key) == told_as)
            .map(|other| other.range.start)
            .filter(|&there| means_same(there))
            .collect()
    }

    fn says(&self, sign: &Sign, at: usize, end: usize) -> Reply {
        let sheet = (end < self.text.len()).then(|| suzuri_study::SheetWords::new(&self.text, end));
        let visible = |entry: usize| {
            let name = &self.study.names[entry];
            let is_hidden = sheet
                .as_ref()
                .is_some_and(|sheet| sheet.hides_meaning(&name.written, &name.means));
            !is_hidden
        };
        let meaning = match sign.entry {
            Some(entry) if visible(entry) => Meaning::Listed(entry),
            _ => self.meanings.at(&sign.key, at, end, visible),
        };
        self.reply(sign, meaning, end)
    }

    fn reply(&self, sign: &Sign, meaning: Meaning, end: usize) -> Reply {
        let (words, place) = match meaning {
            Meaning::Listed(entry) => {
                let words = self.study.names[entry].means.clone();
                let place = self.meanings.place_of(&self.text, &words);
                // Nobody is led under the sheet.
                (words, place.filter(|place| place.end <= end))
            }
            Meaning::Said { words, place } => (words, Some(place)),
            Meaning::Elsewhere(place) => return Reply::Elsewhere(place),
            Meaning::Unsaid => return Reply::Silent,
        };
        Reply::Says(Answer {
            tex: sign.tex.clone(),
            words,
            place,
        })
    }

    /// The value that the note gives the sign for this place.
    fn value(&self, sign: &Sign, at: usize, end: usize) -> Option<Reply> {
        if sign.entry.is_some() {
            return None;
        }
        let value = self.meanings.value(&sign.key, at, end)?;
        Some(self.reply(sign, value, end))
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
        let starts = std::iter::once(0).chain(self.meanings.parts.iter().map(|part| part.start));
        let ends = self.meanings.parts.iter().map(|part| part.start);
        starts
            .zip(ends.chain([self.text.len()]))
            .map(|(start, end)| start..end)
            .collect()
    }

    /// Places in [`Self::sections`], of those that `at` stands in, the innermost first.
    pub fn sections_around(&self, at: usize) -> Vec<usize> {
        let path = self.meanings.parts.path(at).into_iter().rev();
        path.map(|part| part + 1).collect()
    }

    /// Whether a section states the problem that is solved at a place.
    pub fn states_problem_for(&self, section: usize, at: usize) -> bool {
        let part = section
            .checked_sub(1)
            .and_then(|part| self.meanings.parts.get(part));
        part.is_some_and(|part| {
            states_problem(&part.title) && self.meanings.parts.is_about(part.start, at)
        })
    }

    /// Where the headings over a place stand in the note, the outermost first and without their
    /// hashes.
    pub fn headings_above(&self, at: usize) -> Vec<Range<usize>> {
        let path = self
            .meanings
            .parts
            .path(at)
            .into_iter()
            .map(|part| &self.meanings.parts[part]);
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

    /// Only definitions of signs visible on the page belong in the question, and only those that
    /// hold at the place that is asked about.
    pub fn names_list(
        &self,
        at: usize,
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
        // The list may have a sign without the index or the brackets it has on the page.
        let is_begun_by = |key: &str| {
            keys.iter().any(|longer| {
                let Some(more) = longer.strip_prefix(key) else {
                    return false;
                };
                if more.starts_with('(') {
                    return self.meanings.told_as(longer) == key;
                }
                more.starts_with(['_', '^']) && !self.meanings.keys().any(|known| known == longer)
            })
        };
        let from = covered.iter().map(|range| range.start).min();
        let sheet = from.map(|from| suzuri_study::SheetWords::new(&self.text, from));
        let end = from.unwrap_or(self.text.len());
        let holds = |entry: usize, key: &str| match self.meanings.at(key, at, end, |_| true) {
            Meaning::Listed(meant) => {
                let means = |entry: usize| &self.study.names[entry].means;
                means(meant) == means(entry)
            }
            // An unanswered question is no reason to send conflicting names.
            _ => false,
        };
        let names = self.study.names.iter().enumerate();
        names
            .filter(|(_, name)| !sheet.as_ref().is_some_and(|sheet| sheet.hides(&name.means)))
            .filter(|(entry, name)| {
                let key = signs::key(&name.written);
                !name.written.starts_with('@')
                    && !name.means.is_empty()
                    && !name.is_agents
                    && (keys.contains(&key) || (!hidden.contains(&key) && is_begun_by(&key)))
                    && holds(*entry, &key)
            })
            .map(|(_, name)| format!("${}$: {}", name.written, name.means))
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
        let there = self.meanings.parts.path(place.start).last().copied();
        match there.filter(|there| Some(there) != self.meanings.parts.path(at).last()) {
            Some(part) if !self.meanings.parts[part].title.is_empty() => {
                format!("{}, {direction}", self.meanings.parts[part].title)
            }
            _ => direction.into(),
        }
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
