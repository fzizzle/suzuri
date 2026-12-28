//! All the notes of the folders that are open, and what in them answers a question. Each note has
//! a small table of its own words, so that a note that changes costs no more than itself.

use std::{collections::BTreeMap, path::Path, sync::Arc};

use collections::HashSet;

use crate::{
    note::{Note, Part, Place, is_common_heading, numbers_in_formula, parts},
    signs::{Formula, Reading, greek, is_name},
    words::{
        OtherWords, decimals_of, is_empty, is_everyday, is_one_slip, plain_text, root_key, words_of,
    },
};

/// Cheap to clone, so that a question is asked beside the window while the course goes on changing.
#[derive(Clone, Default)]
pub struct Course {
    notes: Arc<BTreeMap<Arc<Path>, Arc<Note>>>,
}

/// Something in a note that answers.
#[derive(Clone)]
pub struct Found {
    pub note: Arc<Note>,
    pub place: FoundPlace,
    /// Where the heading starts that was asked for, when something stands between it and these
    /// words that the reader should see too, a picture for one.
    pub under: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FoundPlace {
    /// The note, by its name.
    Note,
    Heading(u32),
    Piece(u32),
}

impl Found {
    /// Two answers with the same key show the same thing.
    pub fn key(&self) -> (Arc<Path>, FoundPlace, usize) {
        let start = match self.place {
            FoundPlace::Note => 0,
            FoundPlace::Heading(heading) => self
                .note
                .headings
                .get(heading as usize)
                .map_or(0, |heading| heading.range.start),
            FoundPlace::Piece(piece) => self
                .note
                .pieces
                .get(piece as usize)
                .map_or(0, |piece| piece.range.start),
        };
        (self.note.path.clone(), self.place, start)
    }

    /// The heading that says where it stands. None if that is one which every exercise has.
    pub fn heading(&self) -> Option<&str> {
        let FoundPlace::Piece(piece) = self.place else {
            return None;
        };
        self.note
            .headings_over(piece)
            .map(|heading| self.note.title(heading))
            .find(|title| !is_common_heading(title))
            // The first heading of a note is often its name once more.
            .filter(|title| plain_text(title) != plain_text(&self.note.name))
    }
}

/// What was asked, taken apart.
#[derive(Default)]
pub struct Asked {
    words: Vec<Word>,
    formula: Option<Formula>,
    formula_text: String,
    /// Whether the last word or the formula may go on.
    is_begun: bool,
}

struct Word {
    /// As it was typed.
    typed: String,
    /// In small letters and without accents.
    word: String,
    /// The roots that answer it: its own, those of other words for the same thing, or that of the
    /// word it was read as.
    roots: Vec<String>,
    is_everyday: bool,
    /// The last word, while it is still being typed.
    is_begun: bool,
    /// The sign that it names in a formula.
    sign: Option<char>,
    /// A number that was typed by itself, and not as the end of a name such as `TD6`.
    is_number: bool,
    /// What it is in the formulas, when no word of the notes answers it.
    in_formulas: Option<InFormulas>,
}

enum InFormulas {
    /// A number of a single digit.
    Digit(char),
    /// Signs side by side, as in `EI`.
    Signs(Formula),
}

impl Word {
    /// How it may stand in a formula and in no word.
    fn as_signs(&self) -> Option<InFormulas> {
        const MOST_SIGNS: usize = 3;
        let mut letters = self.typed.chars();
        match (letters.next(), letters.next()) {
            (Some(digit), None) if digit.is_ascii_digit() => Some(InFormulas::Digit(digit)),
            (Some(_), Some(_)) if self.typed.chars().count() <= MOST_SIGNS && !self.is_number => {
                Some(InFormulas::Signs(Formula::read(
                    &self.typed,
                    Reading::Typed,
                )))
            }
            _ => None,
        }
    }

    fn meets(&self, word: &str) -> bool {
        self.is_begun && word.starts_with(&self.word) || self.roots.contains(&root_key(word))
    }

    /// Whether it is a number that the formula says.
    fn is_number_of(&self, latex: &str) -> bool {
        self.is_number
            && numbers_in_formula(latex).iter().any(|number| {
                *number == self.word || self.is_begun && number.starts_with(&self.word)
            })
    }

    /// Whether it stands in `text` by itself: of a number, `3` does and the one in `B3` does not.
    fn stands_in(&self, text: &str) -> bool {
        let is_in_formula = || {
            let mut parts = parts(text).into_iter();
            parts.any(|part| matches!(part, Part::Formula(latex) if self.is_number_of(latex)))
        };
        // What has a decimal mark is no end of a name.
        self.word.contains('.') || self.stands_in_words(text) || is_in_formula()
    }

    fn stands_in_words(&self, text: &str) -> bool {
        text.split(|letter: char| !letter.is_alphanumeric())
            .any(|token| {
                token == self.word
                    || self.is_begun
                        && token.starts_with(&self.word)
                        && token.chars().all(char::is_numeric)
            })
    }

    fn places(&self, note: &Note, places: &mut Vec<Place>) {
        places.clear();
        for root in &self.roots {
            places.extend(note.places_of(root));
        }
        if self.is_begun {
            places.extend(note.places_beginning(&self.word));
        }
        if let Some(sign) = self.sign {
            let with_sign = note
                .formulas
                .iter()
                .filter(|(_, formula)| formula.has(sign))
                .map(|(piece, _)| Place::Piece(*piece));
            places.extend(with_sign);
        }
        match &self.in_formulas {
            Some(InFormulas::Digit(digit)) => places.extend(note.places_of_digit(*digit)),
            Some(InFormulas::Signs(signs)) => {
                let with_signs = note
                    .formulas
                    .iter()
                    .filter(|(_, formula)| formula.has_all(signs))
                    .map(|(piece, _)| Place::Piece(*piece));
                places.extend(with_signs);
            }
            None => {}
        }
        places.sort_unstable();
        places.dedup();
    }
}

#[derive(Clone, Default)]
pub struct Answer {
    pub found: Vec<Found>,
    pub said: Option<Said>,
    /// The question may only be begun, so that what is said about it may be said too early.
    pub is_open: bool,
    pub asked: Arc<Asked>,
}

/// What has to be told beside what was found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Said {
    /// A word was read as another one that it is one slip away from.
    ReadAs(String),
    /// These words, or this formula, are nowhere in the notes. What was found has the others.
    Missing(Vec<String>),
    /// Each word is somewhere, and no place has all of them. What was found has the formula.
    NotTogether,
}

const MOST_NOTES: usize = 3;
const MOST_HEADINGS: usize = 4;
const MOST_PIECES: usize = 14;

impl Course {
    /// Whether nothing was read since.
    pub fn is_same(&self, other: &Self) -> bool {
        let mut both = self.notes().zip(other.notes());
        self.notes.len() == other.notes.len() && both.all(|(one, other)| Arc::ptr_eq(one, other))
    }

    pub fn put(&mut self, note: impl Into<Arc<Note>>) {
        let note = note.into();
        Arc::make_mut(&mut self.notes).insert(note.path.clone(), note);
    }

    pub fn remove(&mut self, path: &Path) -> bool {
        self.notes.contains_key(path) && Arc::make_mut(&mut self.notes).remove(path).is_some()
    }

    /// The course as if these notes were not in it.
    pub fn without<'a>(mut self, paths: impl IntoIterator<Item = &'a Arc<Path>>) -> Self {
        for path in paths {
            self.remove(path);
        }
        self
    }

    pub fn note(&self, path: &Path) -> Option<&Arc<Note>> {
        self.notes.get(path)
    }

    pub fn notes(&self) -> impl Iterator<Item = &Arc<Note>> {
        self.notes.values()
    }

    /// Whether some word of the notes begins like this.
    pub fn has_word_beginning(&self, start: &str) -> bool {
        self.notes()
            .any(|note| note.places_beginning(start).next().is_some())
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.notes.len()
    }

    #[cfg(test)]
    pub fn bytes(&self) -> usize {
        self.notes().map(|note| note.bytes()).sum()
    }

    /// What answers `typed`, the best first. `here` is the note that is open: among equals its own
    /// places come first, and then the notes of `recent`, which were open lately.
    pub fn ask(
        &self,
        typed: &str,
        here: Option<&Path>,
        recent: &[Arc<Path>],
        others: &OtherWords,
    ) -> Answer {
        let mut asked = Asked::new(typed, others);
        if asked.is_nothing() {
            return Answer {
                is_open: true,
                ..Answer::default()
            };
        }
        let has_formula = asked.formula.as_ref().is_some_and(|asked| {
            self.notes()
                .flat_map(|note| &note.formulas)
                .any(|(_, formula)| formula.meets(asked).is_some())
        });
        if !has_formula && let Some(words) = asked.quantity(others) {
            // Its unit stands as words behind the number.
            if words
                .iter()
                .all(|word| word.is_everyday || self.count_word(word) > 0)
            {
                asked.words.extend(words);
                asked.formula = None;
            }
        }
        let mut read_as = None;
        let mut missing = Vec::new();
        let mut counts = self.count(&asked);
        for (word, count) in asked.words.iter_mut().zip(&mut counts) {
            if *count > 0 || word.is_everyday {
                continue;
            }
            word.in_formulas = word.as_signs();
            *count = self.count_word(word);
            if *count > 0 {
                continue;
            }
            word.in_formulas = None;
            if let Some(known) = self.one_slip_away(&word.word) {
                word.roots = vec![root_key(&known)];
                word.is_begun = false;
                *count = self.count_word(word);
                read_as = Some(known);
            } else {
                missing.push(word.typed.clone());
            }
        }
        if asked.formula.is_some() && !has_formula {
            missing.push(asked.formula_text.trim().to_string());
        }

        let mut said = if missing.is_empty() {
            read_as.map(Said::ReadAs)
        } else {
            Some(Said::Missing(missing))
        };
        let search = Search {
            course: self,
            asked: &asked,
            counts: &counts,
            formula: asked.formula.as_ref().filter(|_| has_formula),
            here,
            recent,
        };
        let mut found = Vec::new();
        for need in [Need::EveryWord, Need::EveryTellingWord] {
            if found.is_empty() {
                found = search.find(need);
            }
        }
        if found.is_empty() {
            found = search.find(Need::Formula);
            if !found.is_empty() || !matches!(said, Some(Said::Missing(_))) {
                said = Some(Said::NotTogether);
            }
        }
        Answer {
            is_open: asked.is_begun && said.is_some(),
            found,
            said,
            asked: Arc::new(asked),
        }
    }

    /// In how many places each word is.
    fn count(&self, asked: &Asked) -> Vec<usize> {
        let words = asked.words.iter();
        words.map(|word| self.count_word(word)).collect()
    }

    fn count_word(&self, word: &Word) -> usize {
        let mut places = Vec::new();
        self.notes()
            .map(|note| {
                word.places(note, &mut places);
                places.len()
            })
            .sum()
    }

    /// The one word of the notes that `typed` may have been meant for.
    fn one_slip_away(&self, typed: &str) -> Option<String> {
        const SHORTEST: usize = 5;
        // Another number is another thing.
        if typed.chars().count() < SHORTEST || typed.starts_with(|c: char| c.is_ascii_digit()) {
            return None;
        }
        let mut near = HashSet::<String>::default();
        let mut shortest = None::<&str>;
        for word in self.notes().flat_map(|note| note.words()) {
            if word.len().abs_diff(typed.len()) < 5 && is_one_slip(typed, word) {
                near.insert(root_key(word));
                if shortest.is_none_or(|shortest| word.len() < shortest.len()) {
                    shortest = Some(word);
                }
            }
        }
        // Between two words nobody can tell.
        shortest.filter(|_| near.len() == 1).map(str::to_string)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Need {
    EveryWord,
    /// Every one that is not an everyday word.
    EveryTellingWord,
    /// No word, only the formula. The words put its places in order.
    Formula,
}

struct Search<'a> {
    course: &'a Course,
    asked: &'a Asked,
    /// In how many places each word is.
    counts: &'a [usize],
    formula: Option<&'a Formula>,
    here: Option<&'a Path>,
    /// The last first.
    recent: &'a [Arc<Path>],
}

/// A word that is looked for.
struct Wanted<'a> {
    word: &'a Word,
    /// How much it tells: a word that is everywhere tells nothing.
    worth: f32,
    is_needed: bool,
}

struct Scored {
    found: Found,
    score: f32,
}

#[derive(Default)]
struct Lists {
    notes: Vec<Scored>,
    headings: Vec<Scored>,
    pieces: Vec<Scored>,
}

impl Search<'_> {
    fn find(&self, need: Need) -> Vec<Found> {
        let pieces = self.course.notes().map(|note| note.pieces.len());
        let all = pieces.sum::<usize>().max(1) as f32;
        let wanted = self
            .asked
            .words
            .iter()
            .zip(self.counts)
            .filter(|(word, count)| **count > 0 || word.is_everyday)
            .map(|(word, count)| {
                let worth = (all / (*count).max(1) as f32).ln().max(0.) + 0.3;
                Wanted {
                    word,
                    worth: if word.is_everyday { worth * 0.3 } else { worth },
                    is_needed: match need {
                        Need::EveryWord => true,
                        Need::EveryTellingWord => !word.is_everyday,
                        Need::Formula => false,
                    },
                }
            })
            .collect::<Vec<_>>();
        let has_need = wanted.iter().any(|wanted| wanted.is_needed);
        if self.formula.is_none() && !has_need {
            return Vec::new();
        }

        let mut lists = Lists::default();
        for note in self.course.notes() {
            self.find_in(note, &wanted, &mut lists);
        }
        let Lists {
            mut notes,
            mut headings,
            mut pieces,
        } = lists;
        for list in [&mut notes, &mut headings, &mut pieces] {
            // Equals stay in the order of the course.
            list.sort_by(|one, other| other.score.total_cmp(&one.score));
        }
        // Among notes of one folder the second comes before the tenth.
        notes.sort_by(|one, other| {
            let (one_note, other_note) = (&one.found.note, &other.found.note);
            other
                .score
                .total_cmp(&one.score)
                .then_with(|| one_note.folder.cmp(&other_note.folder))
                .then_with(|| util::paths::natural_sort(&one_note.name, &other_note.name))
        });
        notes.truncate(MOST_NOTES);
        pieces.truncate(MOST_PIECES);
        // A piece that stands under a heading shows the way there already.
        headings.retain(|heading| {
            !pieces.iter().any(|piece| {
                let (FoundPlace::Heading(title), FoundPlace::Piece(piece_index)) =
                    (heading.found.place, piece.found.place)
                else {
                    return false;
                };
                let note = &piece.found.note;
                Arc::ptr_eq(note, &heading.found.note)
                    && note.headings_over(piece_index).any(|over| over == title)
            })
        });
        headings.truncate(MOST_HEADINGS);
        let lists = notes.into_iter().chain(headings).chain(pieces);
        lists.map(|scored| scored.found).collect()
    }

    fn find_in(&self, note: &Arc<Note>, wanted: &[Wanted], lists: &mut Lists) {
        let found = |place| Found {
            note: note.clone(),
            place,
            under: None,
        };
        let none = || vec![false; wanted.len()];
        let mut formulas = BTreeMap::<u32, f32>::new();
        if let Some(asked) = self.formula {
            for (piece, formula) in &note.formulas {
                if let Some(score) = formula.meets(asked) {
                    let best = formulas.entry(*piece).or_default();
                    *best = best.max(score);
                }
            }
            if formulas.is_empty() {
                return;
            }
        }

        // Which words stand in the name, in each heading and in each piece.
        let mut in_name = none();
        let mut is_by_own_name = false;
        let mut in_headings = vec![none(); note.headings.len()];
        let mut in_pieces = BTreeMap::<u32, Vec<bool>>::new();
        let mut places = Vec::new();
        for (index, wanted) in wanted.iter().enumerate() {
            wanted.word.places(note, &mut places);
            for place in &places {
                match place {
                    Place::Name | Place::Folder => {
                        in_name[index] = true;
                        is_by_own_name |= *place == Place::Name && !wanted.word.is_everyday;
                    }
                    Place::Heading(heading) => {
                        if let Some(has) = in_headings.get_mut(*heading as usize) {
                            has[index] = true;
                        }
                    }
                    Place::Piece(piece) => {
                        in_pieces.entry(*piece).or_insert_with(none)[index] = true;
                    }
                }
            }
        }
        let is_here = f32::from(self.here == Some(&*note.path));
        // While a part of this note is covered, a heading of it that shows is what is meant.
        let here_heading = is_here * if note.is_in_part { 1. } else { 0.1 };

        if self.formula.is_none() {
            let has_every = |has: &dyn Fn(usize) -> bool| {
                let mut words = wanted.iter().enumerate();
                words.all(|(index, wanted)| has(index) || !wanted.is_needed)
            };
            // The shorter a name is, the more of it was asked for.
            let share = |text: &str| wanted.len() as f32 / words_of(text).len().max(1) as f32;
            if is_by_own_name && has_every(&|index| in_name[index]) {
                // It decides only between notes that are as good.
                let mut recent = self.recent.iter();
                let recent = recent.position(|path| *path == note.path);
                let recent = recent.map_or(0., |place| 0.05 / (place + 1) as f32);
                lists.notes.push(Scored {
                    found: found(FoundPlace::Note),
                    score: share(&note.name) + is_here * 0.1 + recent,
                });
            }
            for (heading, has) in in_headings.iter().enumerate() {
                let title = note.title(heading as u32);
                let mut words = wanted.iter().zip(has);
                if words.any(|(wanted, has)| *has && !wanted.word.is_everyday)
                    && has_every(&|index| has[index] || in_name[index])
                    && plain_text(title) != plain_text(&note.name)
                {
                    lists.headings.push(Scored {
                        found: found(FoundPlace::Heading(heading as u32)),
                        score: share(title) + here_heading,
                    });
                }
            }
        }

        let mut candidates = if self.formula.is_some() {
            formulas
                .into_iter()
                .map(|(piece, score)| (piece, in_pieces.remove(&piece).unwrap_or_else(none), score))
                .collect::<Vec<_>>()
        } else {
            let pieces = in_pieces.into_iter();
            pieces.map(|(piece, has)| (piece, has, 0.)).collect()
        };
        // A heading that says all of what was typed stands for its exercise, which may have
        // none of the words itself.
        let mut said_by_heading = BTreeMap::new();
        if self.formula.is_none() && wanted.iter().any(|wanted| !wanted.word.is_everyday) {
            for (heading, has) in in_headings.iter().enumerate() {
                let heading = heading as u32;
                let title = note.title(heading);
                let says_all = wanted.iter().zip(has).all(|(wanted, has)| {
                    *has && (!wanted.word.is_number || wanted.word.stands_in(title))
                });
                if !says_all || plain_text(title) == plain_text(&note.name) {
                    continue;
                }
                let first = (0..note.pieces.len() as u32)
                    .find(|piece| note.headings_over(*piece).any(|over| over == heading));
                if let Some(first) = first {
                    // The outer of two such headings, which come in the order of the note.
                    said_by_heading.entry(first).or_insert(heading);
                    if !candidates.iter().any(|(piece, ..)| *piece == first) {
                        candidates.push((first, none(), 0.));
                    }
                }
            }
        }
        let is_all_everyday = wanted.iter().all(|wanted| wanted.word.is_everyday);
        'pieces: for (piece, has, mut score) in candidates {
            let is_said = said_by_heading.contains_key(&piece);
            let mut has_own = self.formula.is_some() || is_said;
            for (index, wanted) in wanted.iter().enumerate() {
                let is_over = || {
                    let mut headings = note.headings_over(piece);
                    in_name[index]
                        || headings.any(|heading| {
                            in_headings
                                .get(heading as usize)
                                .is_some_and(|has| has[index])
                        })
                };
                if has[index] {
                    let is_part_of_a_name =
                        wanted.word.is_number && !wanted.word.stands_in(note.source(piece));
                    score += wanted.worth * if is_part_of_a_name { 0.3 } else { 1. };
                    has_own |= is_all_everyday || !wanted.word.is_everyday;
                } else if is_over() {
                    score += wanted.worth * 0.6;
                } else if wanted.is_needed {
                    continue 'pieces;
                }
            }
            if !has_own {
                continue;
            }
            let asks = note
                .pieces
                .get(piece as usize)
                .is_some_and(|piece| piece.asks);
            score += f32::from(asks) * 0.8 + is_here * 0.2 + self.side_by_side(note, piece);
            if is_said {
                // Above a piece that has every word, twice over.
                score += wanted.iter().map(|wanted| wanted.worth).sum::<f32>() + 1.5;
            }
            let under = said_by_heading.get(&piece).and_then(|heading| {
                let heading = &note.headings.get(*heading as usize)?.range;
                let words = note.pieces.get(piece as usize)?.range.start;
                let between = note.text.get(heading.end..words)?;
                (!between.trim().is_empty()).then_some(heading.start)
            });
            lists.pieces.push(Scored {
                found: Found {
                    under,
                    ..found(FoundPlace::Piece(piece))
                },
                score,
            });
        }
    }

    /// Words that stand side by side as they were typed say the same thing, and not only the same
    /// words.
    fn side_by_side(&self, note: &Note, piece: u32) -> f32 {
        let asked = &self.asked.words;
        if asked.len() < 2 {
            return 0.;
        }
        let words = parts(note.source(piece))
            .into_iter()
            .flat_map(|part| match part {
                Part::Text(text) => words_of(text),
                Part::Formula(_) => Vec::new(),
            })
            .map(|(_, word)| word)
            .filter(|word| !is_empty(word))
            .collect::<Vec<_>>();
        let pairs = asked.windows(2).filter(|asked| {
            words
                .windows(2)
                .any(|words| asked[0].meets(&words[0]) && asked[1].meets(&words[1]))
        });
        pairs.count() as f32 * 0.7
    }
}

impl Asked {
    pub fn new(typed: &str, others: &OtherWords) -> Self {
        let typed = typed.replace('$', " ");
        let ends_in_letter = typed.ends_with(|letter: char| letter.is_alphanumeric());
        let (parts, formula_text) = told_apart(&typed);
        let part_count = typed.split_whitespace().count();
        let mut words = Vec::new();
        for (part, place) in &parts {
            let is_last = place + 1 == part_count;
            let own = match decimal(part) {
                Some(number) => vec![(0..part.len(), number)],
                None => words_of(part),
            };
            let count = own.len();
            for (index, (range, word)) in own.into_iter().enumerate() {
                if is_empty(&word) {
                    continue;
                }
                let mut roots = vec![root_key(&word)];
                roots.extend(others.of(&word).iter().map(|other| root_key(other)));
                words.push(Word {
                    is_number: count == 1
                        && word.chars().all(|sign| sign.is_numeric() || sign == '.'),
                    in_formulas: None,
                    typed: part
                        .get(range)
                        .unwrap_or_default()
                        .trim_end_matches([',', '.', '?'])
                        .to_string(),
                    roots,
                    is_everyday: is_everyday(&word),
                    is_begun: is_last && ends_in_letter && index + 1 == count,
                    sign: (count == 1)
                        .then(|| greek(part.trim_matches([',', '.', '?'])))
                        .flatten(),
                    word,
                });
            }
        }
        let formula = Formula::read(&formula_text, Reading::Typed);
        let formula = (!formula.is_empty()).then_some(formula);
        if formula.is_none() && words.iter().all(|word| word.is_everyday) {
            // By a single letter nothing is known.
            words.retain(|word| word.word.chars().count() > 1);
            for word in &mut words {
                word.is_everyday = false;
            }
        }
        let is_formula_begun = formula.is_some() && is_unfinished(formula_text.trim());
        Self {
            words,
            formula,
            formula_text,
            is_begun: is_formula_begun
                || !typed.is_empty() && !typed.ends_with(char::is_whitespace),
        }
    }

    /// The words of a number with its unit, as in `5 kN/m`, that was read as a formula.
    fn quantity(&self, others: &OtherWords) -> Option<Vec<Word>> {
        self.formula.as_ref()?;
        let text = self.formula_text.trim();
        let unit = text.trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | ','));
        let is_unit = |c: char| c.is_ascii_alphanumeric() || " /^-.·²³".contains(c);
        if unit.len() == text.len()
            || !unit
                .trim_start()
                .starts_with(|c: char| c.is_ascii_alphabetic())
            || !unit.chars().all(is_unit)
        {
            return None;
        }
        // The powers of a unit are no numbers.
        let letters = |c: char| if c.is_ascii_alphabetic() { c } else { ' ' };
        let unit = unit.chars().map(letters).collect::<String>();
        let number = &text[..text.find(|c: char| c.is_ascii_alphabetic() || c == ' ')?];
        let words = Asked::new(&format!("{number} {unit} "), others).words;
        words
            .iter()
            .any(|word| !word.is_number && !word.is_everyday)
            .then_some(words)
    }

    pub fn is_nothing(&self) -> bool {
        self.words.is_empty() && self.formula.is_none()
    }

    pub fn has_formula(&self) -> bool {
        self.formula.is_some()
    }

    /// Whether a word that stands in a note was asked for.
    pub fn lights_word(&self, word: &str) -> bool {
        let mut words = self.words.iter();
        words.any(|asked| {
            !(asked.is_everyday && asked.word.len() == 1)
                && (asked.meets(word) || asked.word.split('.').any(|digits| digits == word))
        })
    }

    /// Whether a formula that stands in a note was asked for.
    pub fn lights_formula(&self, latex: &str) -> bool {
        if self.words.iter().any(|word| word.is_number_of(latex)) {
            return true;
        }
        let mut signs = self.words.iter().filter_map(|word| word.sign).peekable();
        let is_in_formulas = |word: &Word| matches!(word.in_formulas, Some(InFormulas::Signs(_)));
        if self.formula.is_none()
            && signs.peek().is_none()
            && !self.words.iter().any(is_in_formulas)
        {
            return false;
        }
        let formula = Formula::read(latex, Reading::Note);
        let mut is_asked = self.formula.iter();
        is_asked.any(|asked| formula.meets(asked).is_some())
            || signs.any(|sign| formula.has(sign))
            || self.words.iter().any(|word| {
                matches!(&word.in_formulas, Some(InFormulas::Signs(signs)) if formula.has_all(signs))
            })
    }
}

/// A formula that ends in a sign which something has to follow, or in the middle of a bracket.
fn is_unfinished(formula: &str) -> bool {
    let count = |bracket: char| formula.matches(bracket).count();
    formula.ends_with(['=', '+', '-', '/', '^', '_', '<', '>', '*', '|', '\\'])
        || count('(') > count(')')
        || count('{') > count('}')
}

/// `omega0`, `lambda1`
fn is_name_with_index(part: &str) -> bool {
    let name = part.trim_end_matches(|letter: char| letter.is_ascii_digit());
    name.len() < part.len() && greek(name).is_some()
}

/// A number with a decimal mark, with a point.
fn decimal(part: &str) -> Option<String> {
    let part = part.trim_end_matches([',', '.', '?']);
    let is_number = part
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '.' | ','));
    let has_one_mark = part.matches(['.', ',']).count() == 1;
    (is_number && has_one_mark).then(|| decimals_of(part).next())?
}

/// Signs that no word has.
const SIGNS: &str = "=/^_+<>()|\\√∫∑*'≤≥≠≈²³";

/// What was typed as words, each with its place among the parts, and the formula among them. A
/// short word beside a formula is a part of it: `rho U D/mu`.
fn told_apart(typed: &str) -> (Vec<(String, usize)>, String) {
    let parts = typed.split_whitespace().collect::<Vec<_>>();
    let is_sign = |part: &str| {
        part.contains(|letter: char| SIGNS.contains(letter))
            // An apostrophe between letters is one of a word: l'effort.
            && !(part.contains('\'')
                && !part.contains(|letter: char| letter != '\'' && SIGNS.contains(letter))
                && part.chars().all(|letter| letter.is_alphabetic() || letter == '\'')
                && !part.ends_with('\''))
            // Words in brackets.
            && !(part.starts_with('(') || part.ends_with(')'))
                .then(|| part.trim_matches(['(', ')', ',', '.']))
                .is_some_and(|inner| {
                    inner.chars().count() > 3 && inner.chars().all(char::is_alphabetic)
                        && !is_name(inner)
                })
            || is_difference(part)
            || is_name_with_index(part)
    };
    let mut is_formula = parts.iter().map(|part| is_sign(part)).collect::<Vec<_>>();
    // `L3` is a power that was typed in a hurry, and `TD6` is a sheet: only beside signs.
    let may_join = |part: &str| {
        !is_empty(&plain_text(part))
            && (part.chars().count() <= 2 || is_name(part) || part.parse::<f32>().is_ok())
            || part.chars().count() == 1 && !matches!(part, "a" | "à" | "y" | "I")
    };
    for place in 1..parts.len() {
        is_formula[place] |= is_formula[place - 1] && may_join(parts[place]);
    }
    for place in (1..parts.len()).rev() {
        is_formula[place - 1] |= is_formula[place] && may_join(parts[place - 1]);
    }
    let mut words = Vec::new();
    let mut formula = String::new();
    for (place, (part, is_formula)) in parts.iter().zip(is_formula).enumerate() {
        if is_formula {
            formula += part;
            formula += " ";
        } else {
            words.push((part.to_string(), place));
        }
    }
    (words, formula)
}

/// `L-x` and `-E`, and not `free-body` or a dash.
fn is_difference(part: &str) -> bool {
    part.contains('-')
        && part.len() > 1
        && part
            .split('-')
            .all(|side| side.chars().count() <= 2 || is_name(side))
}

#[cfg(test)]
#[path = "course_tests.rs"]
mod tests;
