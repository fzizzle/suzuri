//! What a line of a note needs from elsewhere: its question, its place in the formula book, and its
//! exercise on the sheet. The second file of the note speaks first, then the links that stand in
//! the note, then the formula itself. Where nothing fits, or two places do, there is nothing: a
//! wrong page is worse than none.

use std::{
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
};

use markdown_live_preview::only_picture;
use serde::Deserialize;
use suzuri_note_text::named_by_line;

use super::blocks::{Block, Blocks, ExerciseName, Kind, heading_key, letter, one_line, tokens};
use crate::{
    course::Course,
    note::{Note, Part, asks_something, parts},
    signs::{Formula, Reading},
    words::plain_text,
};

/// An entry of the list `beside` in the second file.
#[derive(Debug, Default, Deserialize)]
struct Beside {
    at: String,
    nth: Option<[usize; 2]>,
    question: Option<String>,
    book: Option<String>,
    formula: Option<String>,
    sheet: Option<String>,
    exercise: Option<String>,
}

#[derive(Debug, PartialEq)]
pub struct Question {
    /// Markdown on one line.
    pub text: String,
    /// The block of the note that it stands in.
    pub block: usize,
}

/// A place in a note about formulas.
#[derive(Debug, PartialEq)]
pub enum BookWish {
    /// "Formula Book#3b. Stress", with the formula there that is this one.
    Named {
        link: String,
        formula: Option<String>,
    },
    /// Wherever this one formula stands in the book of the course.
    Formula(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum SheetExercise {
    /// The words that name it, as they stand on the sheet. It has to be on the page that is named.
    Words(String),
    Named(ExerciseName),
    /// The page is all that is known.
    Unknown,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SheetWish {
    /// As a link names the file.
    pub file: String,
    /// Counted from 1.
    pub page: Option<usize>,
    pub exercise: SheetExercise,
}

/// What can be told from the note and its second file alone.
#[derive(Debug, Default, PartialEq)]
pub struct Wishes {
    pub question: Option<Question>,
    pub book: Option<BookWish>,
    pub sheet: Option<SheetWish>,
}

/// A note with its second file, cut into what they are compared by. Read it when they change, and
/// not for each line.
pub struct Reach {
    text: Arc<str>,
    /// Without the ending.
    name: String,
    pub blocks: Blocks,
    /// For a block the entry that speaks of it.
    beside: Vec<(usize, Beside)>,
    /// The name of a formula book in the properties of the note.
    book: Option<String>,
    sheets: Vec<SheetLink>,
}

/// A link to a PDF.
#[derive(Debug, PartialEq)]
struct SheetLink {
    file: String,
    page: Option<usize>,
    /// None for the properties, which hold for all of the note.
    block: Option<usize>,
}

/// For each entry of a study list that finds its line in `note`: that line, and the line of its
/// question. A change of a note's words must leave this as it is.
pub fn study_places(note: &str, list: &str) -> Vec<(usize, Option<usize>)> {
    let reach = Reach::new("", note.into(), Some(list));
    reach
        .beside
        .iter()
        .map(|(block, beside)| {
            let question = beside.question.as_deref();
            let asked = question.and_then(|words| reach.question_above(words, *block));
            (*block, asked.map(|question| question.block))
        })
        .collect()
}

/// Whether a link to a heading of the note that `link` names, standing in a note of these words,
/// is one into a formula book.
pub fn names_a_book(note: &str, link: &str) -> bool {
    is_a_book(property(note, "book").as_deref(), link)
}

/// Whether the Line finds a formula of the note in this book, where the note names no book itself.
pub fn finds_formulas(note: &str, book: &str) -> bool {
    let reach = Reach::new("", note.into(), None);
    let book = Blocks::read(book);
    reach.book.is_none()
        && (0..reach.blocks.all.len()).any(|block| match reach.wishes(block).book {
            Some(BookWish::Formula(latex)) => formula_place(&book, &latex).is_some(),
            _ => false,
        })
}

/// Whether the file at `path` is a formula book by its name.
pub fn is_book_file(path: &Path) -> bool {
    is_book(name_of(&path.to_string_lossy()))
}

/// Of these notes, the book that a formula of the note at `here` is looked up in, where the note
/// names none.
pub fn book_near_path(here: &Path, notes: &[&Path]) -> Option<PathBuf> {
    book_among(here, notes.iter().copied(), |note| note).map(Path::to_path_buf)
}

impl Reach {
    pub fn new(name: &str, text: Arc<str>, second_file: Option<&str>) -> Self {
        let blocks = Blocks::read(&text);
        let beside = second_file.map_or_else(Vec::new, |file| read_beside(file, &blocks));
        let mut sheets = Vec::new();
        if let Some((file, page)) = property(&text, "sheet").as_deref().and_then(sheet_link) {
            sheets.push(SheetLink {
                file,
                page,
                block: None,
            });
        }
        for (index, block) in blocks.all.iter().enumerate() {
            for link in links(&block.text) {
                if let Some((file, page)) = sheet_link(&link) {
                    sheets.push(SheetLink {
                        file,
                        page,
                        block: Some(index),
                    });
                }
            }
        }
        Self {
            name: name.to_string(),
            book: property(&text, "book"),
            blocks,
            beside,
            sheets,
            text,
        }
    }

    pub fn wishes(&self, block: usize) -> Wishes {
        let Some(line) = self.blocks.all.get(block) else {
            return Wishes::default();
        };
        if matches!(line.kind, Kind::Title | Kind::Other) {
            return Wishes::default();
        }
        let beside = self
            .beside
            .iter()
            .find_map(|(of, beside)| (*of == block).then_some(beside));
        let own = |field: fn(&Beside) -> &Option<String>| {
            beside
                .and_then(|beside| field(beside).as_deref())
                .filter(|text| !text.trim().is_empty())
        };
        let question = match own(|beside| &beside.question) {
            Some(question) => self.question_above(question, block),
            None => self.question_of(block),
        };
        let book = match own(|beside| &beside.book) {
            Some(link) => Some(BookWish::Named {
                link: link.to_string(),
                formula: own(|beside| &beside.formula).map(str::to_string),
            }),
            None => self.book_of(line),
        };
        let sheet = match own(|beside| &beside.sheet) {
            Some(link) => sheet_link(link).map(|(file, page)| SheetWish {
                file,
                page,
                exercise: own(|beside| &beside.exercise).map_or(SheetExercise::Unknown, |words| {
                    SheetExercise::Words(one_line(words))
                }),
            }),
            None => self.sheet_of(block),
        };
        // A page alone, without an exercise to look for, has to be named.
        let sheet =
            sheet.filter(|sheet| sheet.page.is_some() || sheet.exercise != SheetExercise::Unknown);
        Wishes {
            question,
            book,
            sheet,
        }
    }

    pub fn needs_something(&self, block: usize) -> bool {
        self.wishes(block) != Wishes::default()
    }

    /// The sheet of the first exercise that has one, to be had ready before any line is asked for.
    pub fn first_sheet(&self) -> Option<SheetWish> {
        (0..self.blocks.all.len()).find_map(|block| self.wishes(block).sheet)
    }

    /// The letter of the part that a line belongs to, or the number of the question that it stands
    /// under.
    pub fn question_name(&self, block: usize) -> Option<String> {
        let all = &self.blocks.all;
        let around = self.blocks.exercise_around(block)?;
        let mut headings = self.blocks.headings_over(block);
        let numbered = headings.find_map(|heading| {
            let (name, _) = ExerciseName::at_start(&all[heading].text)?;
            let is_part = heading != around.start && around.contains(&heading);
            (name.is_question && is_part).then_some(name.number)
        });
        let letter = all.get(block)?.part.map(|(letter, _)| letter.to_string());
        letter.or(numbered)
    }

    /// Where the words of a question stand above a line, if that is one place, in all of the note or
    /// in its exercise.
    fn question_above(&self, question: &str, block: usize) -> Option<Question> {
        let text = one_line(question);
        let places = |range: Range<usize>| {
            let mut places = range.flat_map(|index| {
                let count = self.blocks.all[index].text.matches(&text).count();
                std::iter::repeat_n(index, count)
            });
            places.next().filter(|_| places.next().is_none())
        };
        let start = self.blocks.exercise_around(block).map(|range| range.start);
        let block = places(0..block).or_else(|| places(start?..block))?;
        Some(Question { text, block })
    }

    /// The question that a line works on, by the letter of its part, or because it is the only one
    /// that is asked where the line stands.
    fn question_of(&self, block: usize) -> Option<Question> {
        let all = &self.blocks.all;
        let around = self.blocks.exercise_around(block)?;
        let prompt = |index: usize| {
            let block = &all[index];
            let (letter, text) = letter(&block.text).filter(|_| block.kind == Kind::Text)?;
            (!text.is_empty()).then(|| (letter, visible(text)))
        };
        let one = |mut found: Box<dyn Iterator<Item = Question> + '_>| {
            found.next().filter(|_| found.next().is_none())
        };
        if let Some((part, heading)) = all[block].part {
            let asked = (around.start..heading).filter_map(|index| {
                let (letter, text) = prompt(index)?;
                (letter == part).then_some(Question { text, block: index })
            });
            return one(Box::new(asked));
        }
        // "**b.** How thick is it?" with its answer right under it. Where several of them follow each
        // other, the answers are elsewhere.
        let nearest = (around.start..block)
            .rev()
            .take_while(|index| !matches!(all[*index].kind, Kind::Heading(_)))
            .find_map(|index| prompt(index).map(|(_, text)| (index, text)));
        if let Some((index, text)) = nearest {
            let is_listed = index
                .checked_sub(1)
                .is_some_and(|above| prompt(above).is_some())
                || prompt(index + 1).is_some();
            return (!is_listed && asks_something(&all[index].text))
                .then_some(Question { text, block: index });
        }
        if prompt(block).is_some() {
            return None;
        }
        // A callout that asks, if it is the only one above the line under the same heading.
        let over = self.blocks.headings_over(block).chain([around.start]);
        for start in over {
            let range = start.max(around.start)..block;
            let mut callouts = range.filter(|index| {
                all[*index].kind == Kind::Title
                    && all[*index].text.to_lowercase().starts_with("[!question]")
            });
            let Some(title) = callouts.next() else {
                continue;
            };
            if callouts.next().is_some() {
                return None;
            }
            let mut asked = (title + 1..block).take_while(|index| {
                all[*index].kind == Kind::Text && all[*index].is_beside(&all[title])
            });
            let first = asked.next()?;
            // One with several paragraphs is a whole exercise, and which of them is asked is not
            // known.
            return asked.next().is_none().then(|| Question {
                text: visible(&all[first].text),
                block: first,
            });
        }
        None
    }

    fn book_of(&self, line: &Block) -> Option<BookWish> {
        let source = self.text.get(line.range.clone()).unwrap_or_default();
        let mut named = links(source)
            .into_iter()
            .filter(|link| sheet_link(link).is_none())
            .filter(|link| {
                link.split_once('#').is_some_and(|(note, heading)| {
                    !heading.trim().is_empty() && is_a_book(self.book.as_deref(), note)
                })
            })
            .collect::<Vec<_>>();
        named.dedup();
        if let Some(link) = named.pop() {
            return named.is_empty().then_some(BookWish::Named {
                link,
                formula: None,
            });
        }
        let formula = match line.kind {
            Kind::Formula => line.text.clone(),
            Kind::Text => {
                let mut formulas = parts(&line.text).into_iter().filter_map(|part| match part {
                    Part::Formula(latex) if latex.contains('=') => Some(latex.to_string()),
                    _ => None,
                });
                formulas.next().filter(|_| formulas.next().is_none())?
            }
            _ => return None,
        };
        Some(BookWish::Formula(formula))
    }

    fn sheet_of(&self, block: usize) -> Option<SheetWish> {
        let around = self.blocks.exercise_around(block);
        let is_near = |link: &&SheetLink| match (link.block, &around) {
            (Some(of), Some(around)) => around.contains(&of),
            _ => false,
        };
        let one_file = |links: &[&SheetLink]| {
            let first = links.first()?;
            links
                .iter()
                .all(|link| plain_text(name_of(&link.file)) == plain_text(name_of(&first.file)))
                .then(|| first.file.clone())
        };
        let near = self.sheets.iter().filter(is_near).collect::<Vec<_>>();
        let all = self.sheets.iter().collect::<Vec<_>>();
        let file = match self.sheets.first().filter(|link| link.block.is_none()) {
            Some(own) => own.file.clone(),
            None => one_file(&all).or_else(|| one_file(&near))?,
        };
        let page = |links: &[&SheetLink]| {
            let mut pages = links
                .iter()
                .filter(|link| plain_text(name_of(&link.file)) == plain_text(name_of(&file)))
                .filter_map(|link| link.page)
                .collect::<Vec<_>>();
            pages.dedup();
            pages.pop().filter(|_| pages.is_empty())
        };
        let page = page(&near).or_else(|| page(&all));
        let exercise = self.exercise_of(block);
        if exercise.is_none() && !self.blocks.exercises.is_empty() {
            return None;
        }
        Some(SheetWish {
            file,
            page,
            exercise: exercise.map_or(SheetExercise::Unknown, SheetExercise::Named),
        })
    }

    /// The exercise that a line belongs to: by the headings, or by the name of the note.
    fn exercise_of(&self, block: usize) -> Option<ExerciseName> {
        if !self.blocks.exercises.is_empty() {
            let exercise = self.blocks.all.get(block)?.exercise?;
            return Some(self.blocks.exercises[exercise].name.clone());
        }
        let mut named = self
            .name
            .char_indices()
            .filter(|(at, _)| !self.name[..*at].ends_with(char::is_alphanumeric))
            .filter_map(|(at, _)| ExerciseName::at_start(&self.name[at..]))
            .map(|(name, _)| name);
        named.next().filter(|_| named.next().is_none())
    }

    /// The note of the course that the wish is about, and where in it.
    pub fn in_book(&self, wish: &BookWish, here: &Path, course: &Course) -> Option<BookPlace> {
        match wish {
            BookWish::Named { link, formula } => {
                let (note, heading) = link.split_once('#').unwrap_or((link, ""));
                let note = named_note(note, here, course).filter(|note| *note.path != *here)?;
                BookPlace::named(note, heading, formula.as_deref())
            }
            BookWish::Formula(latex) => {
                let note = match &self.book {
                    Some(name) => {
                        let name = name.trim_matches(['[', ']', '"', '\'']);
                        named_note(name.split(['#', '|']).next()?, here, course)
                    }
                    None => book_near(here, course),
                };
                BookPlace::of_formula(note.filter(|note| *note.path != *here)?, latex)
            }
        }
    }
}

/// A place in a formula book.
pub struct BookPlace {
    pub note: Arc<Note>,
    pub blocks: Blocks,
    /// The heading it stands under.
    pub heading: usize,
    /// The formula that is meant. Without one the heading is.
    pub formula: Option<usize>,
}

impl BookPlace {
    fn named(note: Arc<Note>, heading: &str, formula: Option<&str>) -> Option<Self> {
        let blocks = Blocks::read(&note.text);
        // In "Book#Chapter#Section" the last one is meant.
        let key = heading_key(heading.rsplit('#').next()?);
        let mut headings = blocks.all.iter().enumerate().filter(|(_, block)| {
            matches!(block.kind, Kind::Heading(_))
                && !key.is_empty()
                && heading_key(&block.text) == key
        });
        let (heading, _) = headings.next().filter(|_| headings.next().is_none())?;
        drop(headings);
        // A book may keep the formula under a heading as a picture, which is then the place.
        let picture = || {
            let under = blocks.under(heading);
            let first = blocks.all.get(under.start)?.range.start;
            let end = blocks.all.get(under.end.checked_sub(1)?)?.range.end;
            let name = only_picture(note.text.get(first..end)?)?;
            under.into_iter().find(|index| {
                let block = &blocks.all[*index];
                let source = note.text.get(block.range.clone()).unwrap_or_default();
                block.kind == Kind::Other && only_picture(source).as_ref() == Some(&name)
            })
        };
        let of_place = |is_it: &dyn Fn(&str) -> bool| {
            let mut found = blocks.under(heading).filter(|index| {
                let block = &blocks.all[*index];
                block.kind == Kind::Formula && is_it(&block.text)
            });
            (found.next(), found.next().is_some())
        };
        let formula = match formula {
            Some(formula) => {
                let wanted = tokens(formula);
                let read = Formula::read(formula, Reading::Exact);
                let found = match of_place(&|latex| tokens(latex) == wanted) {
                    (None, _) => {
                        of_place(&|latex| Formula::read(latex, Reading::Exact).is_same_as(&read))
                    }
                    found => found,
                };
                match found {
                    (Some(formula), false) => Some(formula),
                    _ => Some(picture()?),
                }
            }
            None => picture(),
        };
        let Some(formula) = formula else {
            return Some(Self {
                note,
                blocks,
                heading,
                formula: None,
            });
        };
        let heading = blocks.headings_over(formula).next()?;
        Some(Self {
            note,
            blocks,
            heading,
            formula: Some(formula),
        })
    }

    fn of_formula(note: Arc<Note>, latex: &str) -> Option<Self> {
        let blocks = Blocks::read(&note.text);
        let (formula, heading) = formula_place(&blocks, latex)?;
        Some(Self {
            note,
            blocks,
            heading,
            formula: Some(formula),
        })
    }
}

/// Where the one formula of a book that is this one stands, and the heading it is under.
fn formula_place(book: &Blocks, latex: &str) -> Option<(usize, usize)> {
    let wanted = Formula::read(latex, Reading::Exact);
    let mut found = book.all.iter().enumerate().filter(|(_, block)| {
        block.kind == Kind::Formula
            && Formula::read(&block.text, Reading::Exact).is_same_as(&wanted)
    });
    let (formula, _) = found.next().filter(|_| found.next().is_none())?;
    Some((formula, book.headings_over(formula).next()?))
}

fn read_beside(file: &str, blocks: &Blocks) -> Vec<(usize, Beside)> {
    #[derive(Deserialize)]
    struct File {
        /// Each is read by itself, so that one of another shape does no harm.
        #[serde(default)]
        beside: Vec<serde_json::Value>,
    }
    let file = file.strip_prefix('\u{feff}').unwrap_or(file);
    let Ok(file) = serde_json::from_str::<File>(file) else {
        return Vec::new();
    };
    let entries = file
        .beside
        .into_iter()
        .filter_map(|entry| serde_json::from_value::<Beside>(entry).ok());
    entries
        .filter_map(|entry| {
            let at = one_line(&entry.at);
            if at.is_empty() {
                return None;
            }
            let formula = tokens(at.trim_matches('$'));
            let places = blocks
                .all
                .iter()
                .enumerate()
                .filter(|(_, block)| match block.kind {
                    Kind::Formula => tokens(&block.text) == formula,
                    Kind::Text => block.text.starts_with(&at),
                    _ => false,
                })
                .map(|(index, _)| index)
                .collect::<Vec<_>>();
            let [nth, of] = entry.nth.unwrap_or([1, 1]);
            let place = *places.get(nth.checked_sub(1)?)?;
            (places.len() == of).then_some((place, entry))
        })
        .collect()
}

/// The names that a note about formulas goes by.
fn is_book(name: &str) -> bool {
    // "FormulaBook" in one word, or parted by a space, a hyphen or an underscore, with whatever
    // stands before and after it.
    let joined = name.to_lowercase().replace([' ', '-', '_'], "");
    if joined.contains("formulabook") {
        return true;
    }
    const BOOKS: [&str; 6] = [
        "formula book",
        "formula sheet",
        "formulary",
        "formulaire",
        "formulas",
        "formules",
    ];
    let name = format!(" {} ", plain_text(name));
    BOOKS.iter().any(|book| name.contains(&format!(" {book} ")))
}

/// The words of a name, parted at every sign that is no letter or digit.
fn words_in(name: &str) -> Vec<String> {
    let words = name.split(|sign: char| !sign.is_alphanumeric());
    let words = words.filter(|word| !word.is_empty());
    words.map(str::to_lowercase).collect()
}

/// Whether a word names a kind of work, with a number or without, and so no subject.
fn is_kind_of_work(word: &str) -> bool {
    const KINDS: [&str; 11] = [
        "td", "tp", "cm", "ds", "cc", "week", "exercise", "w", "l", "ex", "lab",
    ];
    let kind = word.trim_end_matches(|sign: char| sign.is_ascii_digit());
    KINDS.contains(&kind.to_lowercase().as_str())
}

/// Whether a word is a letter and a number, as "v2" or "S1".
fn is_numbered_letter(word: &str) -> bool {
    let mut signs = word.chars();
    signs.next().is_some_and(char::is_alphabetic)
        && !signs.as_str().is_empty()
        && signs.all(|sign| sign.is_ascii_digit())
}

/// The words of a book's name that say what it is the book of, as `FLM` in "FLM_FormulaBook":
/// those that are left without the ones that make it a book, the small ones, numbers, versions and
/// kinds of work.
fn subject_of(name: &str) -> Vec<String> {
    const OF_A_BOOK: [&str; 7] = [
        "formula",
        "formulas",
        "book",
        "sheet",
        "formulary",
        "formulaire",
        "formules",
    ];
    const SMALL: [&str; 12] = [
        "and", "de", "des", "du", "et", "final", "la", "le", "les", "my", "of", "the",
    ];
    let words = words_in(name);
    let after_the_book = words
        .iter()
        .rposition(|word| word.contains("formulabook") || OF_A_BOOK.contains(&word.as_str()))
        .map_or(words.len(), |at| at + 1);
    let mut subject = Vec::new();
    for (at, word) in words.iter().enumerate() {
        let word = word.replace("formulabook", "");
        // "v2" is always a version. "S1" after the book words is one where another word says the
        // subject, which "S08_FormulaBook" and "FormulaBook_M1" do not.
        let is_numbered = is_numbered_letter(&word);
        let is_version =
            is_numbered && (word.starts_with('v') || at >= after_the_book && !subject.is_empty());
        let is_number = word.chars().all(|sign| sign.is_ascii_digit());
        let says_nothing = OF_A_BOOK.contains(&word.as_str())
            || SMALL.contains(&word.as_str())
            || is_kind_of_work(&word)
            || is_number;
        if !says_nothing && !is_version {
            subject.push(word);
        }
    }
    subject
}

/// The code that a note's name begins with, or that follows the kinds of work it begins with, as
/// `FLM` in "FLM_Week1" and "TD3_FLM" and `S08` in "S08-3", and whether the name alone says that it
/// is the note's subject. Before a space it does where a number or a kind of work follows: "FLM 3"
/// and "FLM Week 1", but not "DC circuits". At the end of a name it does also where a "_" or "-"
/// stands after a kind of work before it: "TD3_FLM", "TD 3 - FLM".
fn code_of(name: &str) -> Option<(String, bool)> {
    const SIGNS: [char; 3] = [' ', '_', '-'];
    // Each word, and whether the sign after it is one that ties it to the next.
    let mut parts = name.split_inclusive(SIGNS).map(|part| {
        let word = part.trim_end_matches(SIGNS);
        (word, part[word.len()..].contains(['_', '-']))
    });
    let is_number = |word: &str| word.chars().all(|sign| sign.is_ascii_digit());
    let (mut is_after_a_kind, mut is_tied_to_a_kind) = (false, false);
    let (code, mut is_tied) = parts.find(|&(word, is_tied)| {
        let is_before = is_kind_of_work(word) || is_after_a_kind && is_number(word);
        is_after_a_kind |= is_before;
        is_tied_to_a_kind |= is_before && is_tied;
        !is_before
    })?;
    let is_capitals = (2..=6).contains(&code.chars().count())
        && code.starts_with(char::is_uppercase)
        && code
            .chars()
            .all(|sign| sign.is_uppercase() || sign.is_ascii_digit());
    if !is_capitals {
        return None;
    }
    let next = parts.find_map(|(word, is_tied_on)| {
        let next = words_in(word).into_iter().next();
        is_tied |= next.is_none() && is_tied_on;
        next
    });
    let says_subject = is_tied_to_a_kind && next.is_none()
        || next.is_some_and(|word| is_tied || is_number(&word) || is_kind_of_work(&word));
    Some((code.to_lowercase(), says_subject))
}

/// The formula book for a note: that of its folder, or of the nearest one above that has one. A
/// note with the code of a subject takes the books of that code and those that name no subject.
/// Without one, a note that shares a word with a book takes no book of another subject. Of the
/// books of a folder the one that shares the most words is it, and of two that are as good none is.
fn book_among<T: Copy>(
    here: &Path,
    notes: impl Iterator<Item = T>,
    path: fn(&T) -> &Path,
) -> Option<T> {
    let books = notes
        .filter(|note| is_book_file(path(note)))
        .filter(|note| {
            path(note)
                .parent()
                .is_some_and(|folder| here.starts_with(folder))
        })
        .map(|book| {
            let subject = subject_of(name_of(&path(&book).to_string_lossy()));
            (book, subject)
        })
        .collect::<Vec<_>>();
    let here_name = here.to_string_lossy();
    let name = name_of(&here_name);
    let words = words_in(name);
    // A code that the name does not make clear counts once a book in reach has it.
    let code = code_of(name).filter(|(code, says_subject)| {
        *says_subject || books.iter().any(|(_, subject)| subject.contains(code))
    });
    let shared = |subject: &[String]| subject.iter().filter(|word| words.contains(word)).count();
    let is_a_word_shared = books.iter().any(|(_, subject)| shared(subject) > 0);
    let is_its_own = |subject: &[String]| {
        subject.is_empty()
            || match &code {
                Some((code, _)) => subject.contains(code),
                None => !is_a_word_shared || shared(subject) > 0,
            }
    };
    here.ancestors().skip(1).find_map(|folder| {
        let near = books
            .iter()
            .filter(|(book, subject)| path(book).parent() == Some(folder) && is_its_own(subject));
        let most = near.clone().map(|(_, subject)| shared(subject)).max()?;
        let mut best = near.filter(|(_, subject)| shared(subject) == most);
        let (book, _) = best.next()?;
        Some(best.next().is_none().then_some(*book))
    })?
}

fn book_near(here: &Path, course: &Course) -> Option<Arc<Note>> {
    book_among(here, course.notes(), |note| &note.path).map(Arc::clone)
}

/// Whether the note that `link` names is a book: by its name, or because `own`, the property of the
/// note that links, says so.
fn is_a_book(own: Option<&str>, link: &str) -> bool {
    let own = own.and_then(|own| own.split('#').next());
    is_book(name_of(link))
        || own.is_some_and(|own| plain_text(name_of(own)) == plain_text(name_of(link)))
}

/// The note that a link names: the one beside it, or the only one of that name.
fn named_note(link: &str, here: &Path, course: &Course) -> Option<Arc<Note>> {
    named_by_line(link, here, course.notes(), |note| &note.path).map(Arc::clone)
}

/// The last part of a path, without the ending of a note.
fn name_of(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path).trim();
    match name.rsplit_once('.') {
        Some((title, ending)) if suzuri_note_text::is_note_ending(ending) => title,
        _ => name,
    }
}

/// Where the links of some Markdown lead, also those that are hidden in a comment.
fn links(text: &str) -> Vec<String> {
    let mut links = Vec::new();
    for link in text.split("[[").skip(1) {
        if let Some((link, _)) = link.split_once("]]") {
            links.push(link.split('|').next().unwrap_or(link).trim().to_string());
        }
    }
    for link in text.split("](").skip(1) {
        let link = match link.strip_prefix('<') {
            Some(link) => link.split('>').next(),
            None => link.split([')', ' ']).next(),
        };
        if let Some(link) = link.filter(|link| !link.contains("://")) {
            links.push(decoded(link));
        }
    }
    links
}

/// With `%20` as a space.
fn decoded(link: &str) -> String {
    let mut bytes = Vec::with_capacity(link.len());
    let mut rest = link.as_bytes();
    while let Some((first, after)) = rest.split_first() {
        let code = after
            .get(..2)
            .filter(|_| *first == b'%')
            .and_then(|code| std::str::from_utf8(code).ok())
            .and_then(|code| u8::from_str_radix(code, 16).ok());
        bytes.push(code.unwrap_or(*first));
        rest = if code.is_some() { &after[2..] } else { after };
    }
    String::from_utf8(bytes).unwrap_or_else(|_| link.to_string())
}

/// The file and the page of a link to a PDF.
fn sheet_link(link: &str) -> Option<(String, Option<usize>)> {
    let link = link.trim().trim_start_matches("[[");
    let link = link.split(['|', ']']).next().unwrap_or(link);
    let (file, place) = link.split_once('#').unwrap_or((link, ""));
    let file = file.trim();
    if !file.to_lowercase().ends_with(".pdf") {
        return None;
    }
    let page = place
        .split('&')
        .find_map(|word| word.trim().strip_prefix("page="))
        .and_then(|page| page.parse::<usize>().ok())
        .filter(|page| *page > 0);
    Some((file.to_string(), page))
}

/// One line of the properties at the top of a note.
fn property(note: &str, name: &str) -> Option<String> {
    let range = suzuri_note_text::properties(note)?;
    note[range].lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        let value = value.trim().trim_matches(['"', '\'']).trim();
        (key.trim().eq_ignore_ascii_case(name) && !value.is_empty()).then(|| value.to_string())
    })
}

/// Without the comments that a reader does not see.
pub fn visible(text: &str) -> String {
    let shown = text.split("%%").step_by(2).collect::<Vec<_>>().join(" ");
    one_line(&shown)
}

#[cfg(test)]
#[path = "find_tests.rs"]
mod tests;
