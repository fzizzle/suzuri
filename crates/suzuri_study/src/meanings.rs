//! What a note says about its signs: the lines of its second file, and the sentences that plainly
//! tell what a sign is. Nothing is worked out. What could be about another sign, or could be meant
//! in another way, counts as not said.

pub mod signs;
mod values;
mod words;

use std::{collections::HashMap, ops::Range};

use crate::{
    parts::Parts,
    read::{Formula, Name},
};
use words::{FORMULA, Paragraph, Said, meaning, split};

/// All that a note says about its signs.
#[derive(Debug, Default)]
pub struct Meanings {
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
    pub parts: Parts,
}

/// What a sign means at a place of the note.
#[derive(Clone, Debug, PartialEq)]
pub enum Meaning {
    /// A line of the list tells it: a place in [`crate::Study::names`].
    Listed(usize),
    /// The note tells it, in these words and at this place. Formulas are in dollars.
    Said {
        words: String,
        place: Range<usize>,
    },
    /// Only a part of the note tells it that is not about this place.
    Elsewhere(Range<usize>),
    Unsaid,
}

impl Meanings {
    pub fn new(text: &str, names: &[Name], formulas: &[Formula]) -> Self {
        let mut named: HashMap<String, Option<usize>> = HashMap::new();
        for (entry, name) in names.iter().enumerate() {
            // What the agent said and was kept is among them, and is not the note's.
            if name.written.starts_with('@') || name.means.is_empty() || name.is_agents {
                continue;
            }
            named
                .entry(signs::key(&name.written))
                .and_modify(|known| {
                    let means = known.map(|known| &names[known].means);
                    if means != Some(&name.means) {
                        *known = None;
                    }
                })
                .or_insert(Some(entry));
        }
        let paragraphs = split(text, formulas);
        let of_all = |read: fn(&Paragraph, &str) -> Vec<Said>| {
            let paragraphs = paragraphs.iter();
            paragraphs
                .flat_map(|paragraph| read(paragraph, text))
                .collect::<Vec<_>>()
        };
        Self {
            named,
            said: of_all(Paragraph::said),
            hinted: of_all(Paragraph::hinted),
            values: of_all(Paragraph::values),
            paragraphs,
            parts: Parts::new(text),
        }
    }

    /// The signs that have a meaning anywhere, by their keys.
    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.named
            .keys()
            .chain(self.said.iter().map(|said| &said.key))
    }

    /// Whether a sentence that ends behind `from` tells what the sign is.
    pub fn is_said_below(&self, key: &str, from: usize) -> bool {
        let mut said = self.said.iter();
        said.any(|said| said.key == key && said.range.end > from)
    }

    /// What the sign with this key means at a place. Nothing behind `end` counts, and no line of
    /// the list that is not `visible`.
    pub fn at(&self, key: &str, at: usize, end: usize, visible: impl Fn(usize) -> bool) -> Meaning {
        let of_sign = self
            .said
            .iter()
            .filter(|said| said.key == key && said.range.end <= end);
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
        let has_two_meanings = {
            let all = here.iter().chain(&elsewhere).copied().collect::<Vec<_>>();
            !agree(&all)
        };
        // The list knows one meaning, but the note may have more than one.
        let named = self.named.get(key);
        if !has_two_meanings
            && let Some(&Some(entry)) = named
            && visible(entry)
        {
            return Meaning::Listed(entry);
        }
        match (named, here.first()) {
            (_, Some(said)) if agree(&here) && !self.is_contested(said, at, end) => said.quoted(),
            (None, None) if !elsewhere.is_empty() && agree(&elsewhere) => {
                Meaning::Elsewhere(elsewhere[0].range.clone())
            }
            _ => Meaning::Unsaid,
        }
    }

    /// The value that a sentence for this place gives the sign, if it is only one. Of another part
    /// of the same exercise only the place is told. `others` are the keys of all signs of the note.
    pub fn value<'a>(
        &self,
        key: &str,
        at: usize,
        end: usize,
        mut others: impl Iterator<Item = &'a str>,
    ) -> Option<Meaning> {
        if self.named.contains_key(key) || others.any(|other| values::is_counted_along(key, other))
        {
            return None;
        }
        let of_sign = self
            .values
            .iter()
            .filter(|value| value.key == key && value.range.end <= end)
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
            Some(_) => first.quoted(),
            None => Meaning::Elsewhere(first.range.clone()),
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

    /// Where the note has these words, if it has them once.
    pub fn place_of(&self, text: &str, words: &str) -> Option<Range<usize>> {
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
                    signs::key(&text[formula.clone()]) == *wanted
                });
                (!cuts_word && has_formulas).then(|| paragraph.in_note(at..end))
            })
        });
        let only = found.next()?;
        found.next().is_none().then_some(only)
    }
}

/// Whether two answers say the same, however each leads to it.
pub fn is_same_meaning(one: &str, other: &str) -> bool {
    meaning(one) == meaning(other)
}

impl Said {
    fn quoted(&self) -> Meaning {
        Meaning::Said {
            words: self.words.clone(),
            place: self.range.clone(),
        }
    }
}
