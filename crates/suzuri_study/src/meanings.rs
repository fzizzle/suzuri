//! What a note says about its signs: the lines of its second file, and the sentences that plainly
//! tell what a sign is. Nothing is worked out. What could be about another sign, or could be meant
//! in another way, counts as not said.

mod labels;
pub mod signs;
mod values;
mod words;

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

use crate::{
    parts::Parts,
    read::{Formula, Name},
};
use words::{
    Drawn, FORMULA, Paragraph, Said, TO_FIND, differ, is_about_same, is_collection, is_short_for,
    meaning, names_quantity, split,
};

/// All that a note says about its signs.
#[derive(Debug, Default)]
pub struct Meanings {
    /// The signs of the list, by their keys, each with all it means there and the line that says
    /// so.
    named: HashMap<String, Vec<(usize, String)>>,
    paragraphs: Vec<Paragraph>,
    examples: Vec<Range<usize>>,
    said: Vec<Said>,
    /// Where a sign may get another meaning in words that are not plain enough
    /// to be quoted.
    hinted: Vec<Said>,
    /// Where a sign gets its value.
    values: Vec<Said>,
    /// The same in formulas on lines of their own.
    drawn: Vec<Drawn>,
    /// Formulas in the text that are one sign, and that are in no list of several.
    alone: Vec<Range<usize>>,
    /// Units after a number, which can look just like a named variable.
    units_and_constants: HashSet<usize>,
    /// The keys of all signs in the formulas.
    keys: HashSet<String>,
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

/// What the sentences say of a sign for one place.
enum Nearest<'a> {
    Said(&'a Said),
    /// They only say it for another part of the note.
    Elsewhere(Range<usize>),
    /// More than one thing can be meant.
    Unsure,
    Unsaid,
}

impl Meanings {
    pub fn new(text: &str, names: &[Name], formulas: &[Formula]) -> Self {
        let mut meanings = Self::without_values(text, names, formulas);
        let paragraphs = meanings.paragraphs.iter();
        meanings.values = paragraphs
            .flat_map(|paragraph| paragraph.values(text))
            .collect();
        meanings.drawn = words::drawn_values(text, formulas);
        let signs = formulas
            .iter()
            .flat_map(|formula| signs::signs(&text[formula.range.clone()], &[]));
        meanings.keys = signs.map(|sign| sign.key).collect();
        meanings
    }

    /// What tells a name, for those who do not ask for more.
    pub fn without_values(text: &str, names: &[Name], formulas: &[Formula]) -> Self {
        let mut named: HashMap<String, Vec<(usize, String)>> = HashMap::new();
        for (entry, name) in names.iter().enumerate() {
            // What the agent said and was kept is among them, and is not the note's.
            if name.written.starts_with('@') || name.means.is_empty() || name.is_agents {
                continue;
            }
            let known = named.entry(signs::key(&name.written)).or_default();
            if !known.iter().any(|(_, means)| *means == name.means) {
                known.push((entry, name.means.clone()));
            }
        }
        let mut examples = Vec::new();
        let paragraphs = split(text, formulas, &mut examples);
        let of_all = |read: fn(&Paragraph, &str) -> Vec<Said>| {
            let paragraphs = paragraphs.iter();
            paragraphs
                .flat_map(|paragraph| read(paragraph, text))
                .collect::<Vec<_>>()
        };
        let mut said = of_all(Paragraph::said);
        for label in of_all(Paragraph::labels) {
            // "Find the speed `$v$`" was read already.
            let is_known = |said: &Said| said.key == label.key && said.range.end == label.range.end;
            if !said.iter().any(is_known) {
                said.push(label);
            }
        }
        said.extend(words::said_in_tables(text));
        said.sort_by_key(|said| said.range.start);
        Self {
            named,
            units_and_constants: formulas
                .iter()
                .flat_map(|formula| {
                    let source = &text[formula.range.clone()];
                    // What the file marks in its copy of the row is a sign.
                    let is_marked = |at: &usize| {
                        let mut marks = formula.rows.iter().flat_map(|row| &row.marks);
                        marks.any(|mark| !mark.found && mark.range.start == *at)
                    };
                    values::units_in(source)
                        .chain(signs::constants_in(source))
                        .map(|at| formula.range.start + at)
                        .filter(move |at| !is_marked(at))
                })
                .collect(),
            said,
            hinted: of_all(Paragraph::hinted),
            alone: paragraphs
                .iter()
                .flat_map(|paragraph| paragraph.signs_alone(text))
                .collect(),
            paragraphs,
            examples,
            parts: Parts::new(text),
            ..Self::default()
        }
    }

    /// The signs that have a meaning anywhere, by their keys.
    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.named
            .keys()
            .chain(self.said.iter().map(|said| &said.key))
    }

    /// The sign under which the note tells what this one is. `M(x)` is told with `M`, and `v` with
    /// `v(t)`, where nothing is said of itself.
    pub fn told_as<'a>(&'a self, key: &'a str) -> &'a str {
        let is_told = |key: &str| {
            self.named.contains_key(key) || self.said.iter().any(|said| said.key == key)
        };
        if is_told(key) {
            return key;
        }
        if signs::function(key).is_some() {
            let letter = self.letter_of(key).filter(|letter| is_told(letter));
            return letter.unwrap_or(key);
        }
        let mut functions = self.keys().map(String::as_str).filter(|other| {
            signs::function(other).is_some_and(|(letter, mut arguments)| {
                letter == key && arguments.all(signs::is_variable)
            })
        });
        match functions.next() {
            Some(function) if functions.all(|other| other == function) => function,
            _ => key,
        }
    }

    /// The letter of a function. What is made from a whole function is something else.
    fn letter_of<'a>(&self, key: &'a str) -> Option<&'a str> {
        let (letter, mut arguments) = signs::function(key)?;
        let is_function = |argument: &str| {
            let starts = [format!("{argument}("), format!("{argument}'")];
            let dotted = [r"\dot", r"\ddot"].map(|dot| signs::key(&format!("{dot} {argument}")));
            self.keys.iter().any(|key| {
                dotted.contains(key) || starts.iter().any(|start| key.starts_with(start))
            })
        };
        (!arguments.any(is_function)).then_some(letter)
    }

    /// Whether a sentence that ends behind `from` tells what the sign is.
    pub fn is_said_below(&self, key: &str, from: usize) -> bool {
        let key = self.told_as(key);
        let drawn = self.drawn.iter().map(|drawn| &drawn.said);
        let mut said = self.said.iter().chain(&self.values).chain(drawn);
        said.any(|said| said.key == key && said.range.end > from)
    }

    pub fn is_unit_or_constant(&self, at: usize) -> bool {
        self.units_and_constants.contains(&at)
    }

    /// What the sign with this key means at a place. Nothing behind `end` counts, and no line of
    /// the list that is not `visible`.
    ///
    /// Of several meanings it is the one that was said last before the place, in the parts around
    /// it. Where another one may have come between, nothing is told.
    pub fn at(&self, key: &str, at: usize, end: usize, visible: impl Fn(usize) -> bool) -> Meaning {
        let key = self.told_as(key);
        if self.units_and_constants.contains(&at) {
            return Meaning::Unsaid;
        }
        // The note can tell `M(x)` where the list has `M`.
        let listed = self
            .named
            .get(key)
            .or_else(|| self.named.get(self.letter_of(key)?));
        let listed = listed
            .into_iter()
            .flatten()
            .filter(|(entry, _)| visible(*entry))
            .collect::<Vec<_>>();
        let (meaning, words) = match (self.nearest(key, at, end), listed.as_slice()) {
            (Nearest::Said(said), listed) => {
                let agrees = |words: &str| {
                    let quote = words
                        .strip_prefix('$')
                        .and_then(|words| words.split_once('$'));
                    let words = match quote {
                        Some((sign, rest))
                            if signs::key(sign) == key && !rest.trim().is_empty() =>
                        {
                            rest
                        }
                        _ => words,
                    };
                    is_same_meaning(words.trim_end_matches('.'), &said.words)
                };
                // The same quantity can be measured on two different objects.
                // Keep the words here unless the list actually says the same,
                // or says more than a short name like "uniform load".
                let is_it = |means: &str| {
                    agrees(means) || said.is_label && is_short_for(&said.words, means)
                };
                if said.from > at && listed.iter().any(|(_, words)| !is_it(words)) {
                    return Meaning::Unsaid;
                }
                let mut fitting = listed.iter().filter(|(_, means)| is_it(means));
                match (fitting.next(), fitting.next()) {
                    (Some((entry, means)), None) => (Meaning::Listed(*entry), means),
                    _ => (self.with_number(said, at, end), &said.words),
                }
            }
            (Nearest::Elsewhere(place), []) => return Meaning::Elsewhere(place),
            (Nearest::Elsewhere(_) | Nearest::Unsaid, [(entry, means)])
                if !self.means_other(key, means, at, end) =>
            {
                (Meaning::Listed(*entry), means)
            }
            _ => return Meaning::Unsaid,
        };
        if is_collection(words) && !self.stands_alone(at) {
            return Meaning::Unsaid;
        }
        meaning
    }

    fn example_at(&self, at: usize) -> Option<usize> {
        let index = self.examples.partition_point(|example| example.end <= at);
        self.examples
            .get(index)
            .filter(|example| example.contains(&at))
            .map(|_| index)
    }

    /// The words of the note, and the number that belongs to them. A bare name has it from another
    /// sentence too.
    fn with_number(&self, said: &Said, at: usize, end: usize) -> Meaning {
        let still_holds = || {
            let drawn = self.drawn.iter().map(|drawn| &drawn.said);
            !self.values.iter().chain(drawn).any(|value| {
                value.range.start >= said.range.end
                    && value.from <= at
                    && self.is_of_exercise(value, &said.key, at, end)
                    && self.parts.is_about(value.range.start, at)
            })
        };
        let told = if (said.is_label || said.number.is_some()) && !self.is_counted_along(&said.key)
        {
            self.told_value(&said.key, at, end)
        } else {
            None
        };
        let told = told
            .filter(|(_, is_here)| *is_here)
            .and_then(|(value, _)| value.words.strip_prefix("is "))
            .map(str::to_string);
        let number = told.or_else(|| {
            let own = said
                .number
                .clone()
                .filter(|_| said.from <= at && still_holds())?;
            let values = self.values_of(&said.key, at, end).into_iter();
            let mut values = values.filter(|value| self.parts.is_about(value.range.start, at));
            values
                .all(|value| value.words.strip_prefix("is ") == Some(&own))
                .then_some(own)
        });
        let words = match number {
            Some(number) => format!("{}, {number}", said.words),
            None => said.words.clone(),
        };
        Meaning::Said {
            words,
            place: said.range.clone(),
        }
    }

    fn said_of(&self, key: &str, at: usize, end: usize) -> Vec<&Said> {
        let said = self.said.iter();
        let example = self.example_at(at);
        said.filter(|said| {
            said.key == key && said.range.end <= end && self.example_at(said.range.start) == example
        })
        .collect()
    }

    /// What the sentences of the note say of the sign for a place.
    fn nearest(&self, key: &str, at: usize, end: usize) -> Nearest<'_> {
        let is_here = |said: &Said| {
            self.parts.is_about(said.range.start, at)
                && self.example_at(said.range.start) == self.example_at(at)
        };
        let said = self.said_of(key, at, end);
        let here = said.iter().copied().filter(|said| is_here(said));
        let here = here.collect::<Vec<_>>();
        let Some(first) = here.first() else {
            // The names of another exercise are its own.
            let said = said
                .into_iter()
                .filter(|said| !said.is_label || self.parts.is_same_exercise(said.range.start, at))
                .collect::<Vec<_>>();
            return match said.first() {
                None => Nearest::Unsaid,
                Some(first) if all_same(&said) => Nearest::Elsewhere(first.range.clone()),
                Some(_) => Nearest::Unsure,
            };
        };
        let hints = self
            .hinted
            .iter()
            .filter(|hint| hint.key == key && hint.range.end <= end && is_here(hint));
        let in_exercise = said
            .iter()
            .copied()
            .filter(|said| self.parts.is_same_exercise(said.range.start, at));
        let mut others = in_exercise.chain(hints);
        let before = here.iter().filter(|said| said.from <= at);
        match before.max_by_key(|said| (said.from, said.range.start)) {
            Some(last) => {
                let is_doubted = others.any(|other| {
                    let comes_since =
                        other.range.start > last.range.start && other.may_count_from <= at;
                    // One that is told in the same breath is as good. A name before the sign is
                    // short, and says something else only where both name a quantity.
                    let is_beside = other.may_count_from == last.may_count_from
                        && (other.is_label == last.is_label
                            || names_quantity(&other.words) && names_quantity(&last.words));
                    (comes_since || is_beside) && differ(other, last)
                });
                if is_doubted {
                    return Nearest::Unsure;
                }
                // More than a name may have been told before, and nothing else since.
                let since = here
                    .iter()
                    .rev()
                    .filter(|said| said.range.start < last.range.start);
                let fuller = since
                    .take_while(|said| !differ(said, last))
                    .find(|said| !said.is_label);
                Nearest::Said(fuller.filter(|_| last.is_label).unwrap_or(last))
            }
            // It is told only further down.
            None if others.all(|other| !differ(other, first)) => Nearest::Said(first),
            None => Nearest::Unsure,
        }
    }

    /// Whether the note has used the sign for something else than the list before a place.
    fn means_other(&self, key: &str, means: &str, at: usize, end: usize) -> bool {
        let comes_before = |other: &&Said| {
            other.key == key
                && other.range.end <= end
                && other.may_count_from <= at
                && self.example_at(other.range.start) == self.example_at(at)
                && self.parts.is_same_exercise(other.range.start, at)
        };
        let mut said = self.said.iter().filter(comes_before);
        let mut hints = self.hinted.iter().filter(comes_before);
        said.any(|said| denies(said, means))
            || hints.any(|hint| {
                self.parts.is_about(hint.range.start, at)
                    && names_quantity(&hint.words)
                    && (hint.words == TO_FIND || names_quantity(means))
                    && !is_about_same(means, &hint.words)
            })
    }

    /// Whether the formula at a place is one sign by itself, and not one of a list of numbers, or
    /// is told there what it is.
    fn stands_alone(&self, at: usize) -> bool {
        let tells = |said: &Said| said.range.contains(&at);
        self.alone
            .iter()
            .any(|formula| (formula.start..=formula.end).contains(&at))
            || self.said.iter().chain(&self.values).any(tells)
    }

    /// The value that a sentence for this place gives the sign, if it is only one. Of another part
    /// of the same exercise only the place is told.
    pub fn value(&self, key: &str, at: usize, end: usize) -> Option<Meaning> {
        if self.is_unit_or_constant(at)
            || self.named.contains_key(key)
            || self.is_counted_along(key)
        {
            return None;
        }
        if self.values_of(key, at, end).is_empty() {
            return self.drawn_value(key, at, end);
        }
        let (value, is_here) = self.told_value(key, at, end)?;
        Some(if is_here {
            value.quoted()
        } else {
            Meaning::Elsewhere(value.range.clone())
        })
    }

    fn is_counted_along(&self, key: &str) -> bool {
        let mut others = self.keys.iter();
        others.any(|other| values::is_counted_along(key, other))
    }

    /// What the sentences of the exercise set a sign to.
    fn values_of(&self, key: &str, at: usize, end: usize) -> Vec<&Said> {
        let values = self.values.iter();
        values
            .filter(|value| self.is_of_exercise(value, key, at, end))
            .collect()
    }

    fn is_of_exercise(&self, said: &Said, key: &str, at: usize, end: usize) -> bool {
        said.key == key
            && said.range.end <= end
            && self.example_at(said.range.start) == self.example_at(at)
            && self.parts.is_same_exercise(said.range.start, at)
    }

    /// The one value that sentences give, and whether they are about the place.
    fn told_value(&self, key: &str, at: usize, end: usize) -> Option<(&Said, bool)> {
        let of_sign = self
            .values_of(key, at, end)
            .into_iter()
            .map(|value| (self.parts.nearness(value.range.start, at), value))
            .collect::<Vec<_>>();
        let nearest = of_sign.iter().map(|(nearness, _)| *nearness).max()?;
        let mut near = of_sign
            .iter()
            .filter(|(nearness, _)| *nearness == nearest)
            .map(|(_, value)| *value);
        let first = near.next()?;
        if first.from > at {
            return None;
        }
        if !near.all(|value| value.words == first.words) {
            return None;
        }
        // It may have been set again since.
        let drawn = self.drawn.iter().map(|drawn| &drawn.said);
        let is_set_again = self.values.iter().chain(drawn).any(|value| {
            self.is_of_exercise(value, key, at, end)
                && value.range.start > first.range.start
                && value.may_count_from <= at
                && !values::is_same(&value.value, &first.value)
        });
        if is_set_again
            || self.is_renamed(first, at, end)
            || is_collection(&first.words) && !self.stands_alone(at)
        {
            return None;
        }
        Some((first, nearest.is_some()))
    }

    /// Whether the sign has got another meaning between its value and a place. Without a name for it
    /// before, one that comes in the same part goes with the value.
    fn is_renamed(&self, value: &Said, at: usize, end: usize) -> bool {
        let is_here = |said: &&Said| {
            said.key == value.key
                && said.range.end <= end
                && self.example_at(said.range.start) == self.example_at(at)
                && self.parts.is_about(said.range.start, at)
        };
        let mut named = self.said.iter().filter(is_here);
        let before = named.rfind(|said| said.range.start < value.range.end);
        let mut names = self.said.iter().chain(&self.hinted).filter(is_here);
        names.any(|said| {
            said.range.start >= value.range.end
                && said.may_count_from <= at
                && match before {
                    Some(before) => differ(before, said),
                    None => {
                        let part = |at: usize| self.parts.path(at);
                        !self.said.iter().any(|plain| plain.range == said.range)
                            || part(said.range.start) != part(value.range.start)
                    }
                }
        })
    }

    /// The value from a formula on lines of its own, if all of these for the place agree. Whoever
    /// asks at the formula itself has read it, unless it stands there beside another one.
    fn drawn_value(&self, key: &str, at: usize, end: usize) -> Option<Meaning> {
        const LONGEST: usize = 160;
        let drawn = self.drawn.iter().filter(|drawn| {
            let said = &drawn.said;
            said.key == key
                && said.range.end <= end
                && self.example_at(said.range.start) == self.example_at(at)
                && self.parts.is_about(said.range.start, at)
                && self.example_at(said.range.start) == self.example_at(at)
        });
        let drawn = drawn.collect::<Vec<_>>();
        let first = drawn.first()?;
        let agree = drawn
            .iter()
            .all(|drawn| values::is_same(&drawn.said.value, &first.said.value));
        let said = &first.said;
        let is_here = (said.from..=said.range.end).contains(&at);
        (agree
            && said.from <= at
            && (!is_here || first.is_used)
            && said.words.len() <= LONGEST
            && !self.is_renamed(said, at, end)
            && !is_collection(&said.words))
        .then(|| said.quoted())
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

fn all_same(said: &[&Said]) -> bool {
    said.windows(2).all(|two| !differ(two[0], two[1]))
}

/// Whether a sentence tells something else than the list. A name before the sign is short, and says
/// so only where both name a quantity.
fn denies(said: &Said, means: &str) -> bool {
    (!said.is_label || names_quantity(means)) && !is_about_same(means, &said.words)
}

/// Whether two answers say the same, however each leads to it.
pub fn is_same_meaning(one: &str, other: &str) -> bool {
    let formulas = |words: &str| {
        words
            .split('$')
            .skip(1)
            .step_by(2)
            .map(signs::key)
            .collect::<Vec<_>>()
    };
    // The formulas may have other spaces in them.
    let plain = |words: &str| {
        let words = meaning(words);
        words.split('$').step_by(2).collect::<Vec<_>>().join("$")
    };
    plain(one) == plain(other) && formulas(one) == formulas(other)
}

impl Said {
    fn quoted(&self) -> Meaning {
        Meaning::Said {
            words: self.words.clone(),
            place: self.range.clone(),
        }
    }
}
