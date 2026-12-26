//! Tells sentence by sentence what of the text below a question still belongs to it, where no word
//! such as "Answer" stands before the answer.
//!
//! What asks, what gives something and what goes on with a sentence is shown. All the rest is
//! covered: a line that is missing can be looked up after the exam, an answer that shows cannot be
//! taken back.

use std::ops::Range;

use collections::HashSet;
use markdown_live_preview::question_text::{asks, names_solution};

use crate::questions::{Block, BlockKind, fold, points};

/// Names of what is given. What follows one of them is no answer.
const GIVENS: &[&str] = &[
    "given",
    "data",
    "hint",
    "recall",
    "reminder",
    "remember",
    "notation",
    "notations",
    "assumption",
    "assumptions",
    "hypothesis",
    "hypotheses",
    "hypothese",
    "donnee",
    "donnees",
    "on donne",
    "on prendra",
    "on rappelle",
    "on suppose",
    "on supposera",
    "on neglige",
    "on negligera",
    "on admet",
    "indication",
    "rappel",
];
/// What a sentence opens with that settles something for the question.
const SUPPOSALS: &[&str] = &[
    "assume",
    "suppose",
    "neglect",
    "ignore",
    "consider",
    "let",
    "treat",
    "round",
    "see",
    "supposer",
    "supposez",
    "negliger",
    "negligez",
    "considerer",
    "considerez",
    "arrondir",
    "arrondissez",
    "soit",
    "voir",
];
/// These give a value, or tell how to go about it.
const TAKES: &[&str] = &[
    "take",
    "use",
    "prendre",
    "prenez",
    "utiliser",
    "utilisez",
    "on utilisera",
];
/// What a sentence opens with that goes on with the one before it, as in "with $E = 210$ GPa".
const GOING_ON: &[&str] = &[
    "with",
    "where",
    "for",
    "knowing",
    "assuming",
    "given",
    "neglecting",
    "using",
    "taking",
    "avec",
    "ou",
    "pour",
    "sachant",
    "en supposant",
    "en prenant",
    "en negligeant",
    "en utilisant",
];
/// What an answer often opens with.
const TELLING: &[&str] = &[
    "it",
    "its",
    "they",
    "this",
    "that",
    "these",
    "because",
    "yes",
    "no",
    "so",
    "hence",
    "thus",
    "therefore",
    "we",
    "il",
    "elle",
    "ils",
    "elles",
    "c'est",
    "cest",
    "ce",
    "cela",
    "ceci",
    "car",
    "parce",
    "oui",
    "non",
    "donc",
    "ainsi",
    "alors",
    "on obtient",
    "on trouve",
    "on a",
    "true",
    "false",
    "vrai",
    "faux",
];
/// What stands beside a claim to be judged.
const CHOICES: &[&str] = &[
    "true", "false", "right", "wrong", "or", "yes", "no", "vrai", "faux", "ou", "oui", "non",
];
/// These lead from the work to what comes out of it.
const RESULTS: &[&str] = &[
    ", which gives",
    ", which is",
    ", this gives",
    ", so ",
    ", then it ",
    ": it is",
    ", it is",
    ": they are",
    ", they are",
    ": we get",
    "we get ",
    "we find ",
    "we obtain ",
    " yields ",
    " vaut ",
    ", ce qui ",
    ": c'est",
    ", c'est",
    ": cest",
    ", cest",
    ": il ",
    ": elle ",
    ", il vaut",
    "on obtient ",
    "on trouve ",
    ", soit ",
    "=>",
    "\\rightarrow",
    "\\implies",
    "\\to ",
];
/// As [`RESULTS`], but a request can open with them too, as in "Hence find".
const THEREFORE: &[&str] = &["hence", "thus", "therefore", "donc", "d'ou", "dou"];
/// Who asks for this gives what comes out.
const PROOFS: &[&str] = &[
    "show",
    "prove",
    "demonstrate",
    "justify",
    "solve",
    "montrer",
    "montrez",
    "demontrer",
    "demontrez",
    "prouver",
    "prouvez",
    "justifier",
    "justifiez",
    "resoudre",
    "resolvez",
];
const CHECKS: &[&str] = &["check", "verify", "verifier", "verifiez"];
const DRAWINGS: &[&str] = &[
    "draw",
    "sketch",
    "plot",
    "dessiner",
    "dessinez",
    "tracer",
    "tracez",
    "representer",
    "representez",
];
const PROGRAMS: &[&str] = &["program", "programme", "code", "script", "function"];
/// A question that has one of these speaks of what stands below it.
const POINTING: &[&str] = &[
    "figure", "below", "shown", "this", "these", "picture", "diagram", "dessous", "schema",
    "cette", "ce",
];
/// Before a list or a formula they say that it is given.
const BEFORE_GIVENS: &[&str] = &[
    "with", "where", "values", "data", "given", "for", "if", "when", "avec", "valeurs", "donnees",
    "pour", "ou", "si", "quand",
];
const ABBREVIATIONS: &[&str] = &[
    "fig", "figs", "eq", "eqs", "no", "nos", "p", "pp", "ch", "sec", "cf", "vs", "etc", "resp",
    "approx", "e.g", "i.e", "ex", "vol", "ref", "tab", "st", "dr", "mr", "env", "max", "min",
];
const LONGEST_SIGN: usize = 24;

/// What stands above an answer that the note marks as one.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Below {
    /// Nothing says where the answer starts.
    Unmarked,
    /// The answer is marked further down, so that only what plainly tells it is covered.
    Marked,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Leads {
    Nowhere,
    /// The sentence has no end, so that a formula may go on with it.
    ToFormula,
    /// It ends in a colon, or in a word that something has to follow.
    ToAnything,
}

/// Whether an answer opens with its name here: `**Answer**`, `*Solution.* It is` or
/// `Réponse : 4 N`, and not `The solution is unique`.
pub(crate) fn opens_answer(text: &str) -> bool {
    let text = text.trim_start_matches(['-', '+', ' ', '(', '[', '→']);
    let words = text.trim_start_matches(['*', '_']);
    let is_marked = words.len() < text.len();
    let mut rest = words;
    for word in ["Model ", "Worked ", "Final ", "La ", "Le "] {
        rest = rest.strip_prefix(word).unwrap_or(rest);
    }
    let end = rest
        .find(|character: char| !character.is_alphabetic())
        .unwrap_or(rest.len());
    let (word, after) = rest.split_at(end);
    let is_name = names_solution(word)
        || [
            "ans",
            "sol",
            "rep",
            "result",
            "results",
            "resultat",
            "resultats",
            "proof",
            "preuve",
            "demonstration",
        ]
        .contains(&fold(word).as_str());
    let after = after.trim_start_matches(['.', '*', '_', ' ', '\u{a0}', '\u{202f}']);
    is_name && (is_marked || after.is_empty() || after.starts_with(':'))
}

/// Where the sentences of a block are. A line that begins as an answer does starts one too.
pub(crate) fn sentences(text: &str) -> Vec<Range<usize>> {
    let mut ends: Vec<usize> = Vec::new();
    let mut at = 0;
    while let Some(character) = text.get(at..).and_then(|rest| rest.chars().next()) {
        let rest = text.get(at..).unwrap_or_default();
        let next = at + character.len_utf8();
        let start = ends.last().copied().unwrap_or(0);
        match character {
            '\\' => {
                let escaped = rest.chars().nth(1);
                at = next + escaped.map_or(0, char::len_utf8);
            }
            '$' | '`' => at += length_inside(rest, character),
            '.' | '?' | '!' | '…' => {
                let after = rest
                    .trim_start_matches(['.', '?', '!', '…'])
                    .trim_start_matches(['*', '_', ')', '"', '”', '»', '\'']);
                at = text.len() - after.len();
                let is_apart = after.is_empty() || after.starts_with(char::is_whitespace);
                let goes_on = after.trim_start().starts_with(char::is_lowercase);
                let is_end = character != '.'
                    || !goes_on && !is_name_before(text.get(start..next - 1).unwrap_or_default());
                if is_apart && is_end {
                    ends.push(at);
                }
            }
            '–' | '—' if opens_with(text.get(next..).unwrap_or_default(), TELLING) => {
                ends.push(at);
                at = next;
            }
            '\n' => {
                let line = without_marks(text.get(next..).unwrap_or_default());
                let above = text.get(start..at).unwrap_or_default();
                let is_broken = above.ends_with("  ");
                let tells = line.starts_with(char::is_uppercase) && opens_with(line, TELLING);
                if !above.trim().is_empty() && (is_broken || tells || opens_answer(line)) {
                    ends.push(next);
                }
                at = next;
            }
            _ => {
                // "What is it (answer: 4)?"
                let before = text.get(start..at).unwrap_or_default();
                let is_first = !before
                    .trim_end_matches([' ', '*', '_'])
                    .ends_with(char::is_alphanumeric);
                let says_more = before.contains(char::is_alphanumeric);
                let is_word = !before.ends_with(char::is_alphanumeric);
                if character.is_alphabetic()
                    && is_first
                    && is_word
                    && says_more
                    && !is_name_before(before.trim_end_matches([' ', '*', '_', '.', ')']))
                    && opens_answer(rest)
                {
                    let marks = before.len() - before.trim_end_matches(['*', '_']).len();
                    ends.push(at - marks);
                }
                at = next;
            }
        }
    }
    ends.push(text.len());
    let mut start = 0;
    ends.into_iter()
        .filter_map(|end| {
            let sentence = text.get(start..end)?;
            let from = start + (sentence.len() - sentence.trim_start().len());
            let until = start + sentence.trim_end().len();
            start = end;
            (from < until).then_some(from..until)
        })
        .collect()
}

/// How long a formula or a piece of code is that starts here. A lone mark is only a mark.
fn length_inside(rest: &str, mark: char) -> usize {
    let run = rest.len() - rest.trim_start_matches(mark).len();
    let marks = rest.get(..run).unwrap_or_default();
    let inside = rest.get(run..).unwrap_or_default();
    inside.find(marks).map_or(run, |end| run + end + run)
}

/// Whether a full stop after this belongs to a short word or to the name of a question.
fn is_name_before(text: &str) -> bool {
    let word = text
        .rsplit(|character: char| character.is_whitespace() || "*_(".contains(character))
        .next()
        .unwrap_or_default();
    let own = without_marks(text);
    let own = own.trim_matches(|character: char| "*_( ".contains(character));
    ABBREVIATIONS.contains(&word.to_lowercase().as_str())
        || own.len() == 1
        || (!own.is_empty() && own.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Without the marks of a quote or a list before it.
fn without_marks(text: &str) -> &str {
    let text = text.trim_start_matches(['>', ' ', '\t']);
    ["- ", "* ", "+ "]
        .iter()
        .find_map(|mark| text.strip_prefix(mark))
        .unwrap_or(text)
        .trim_start()
}

/// On one line, without quote marks, emphasis, and the number or letter of an item.
fn plain(sentence: &str) -> String {
    let lines = sentence.lines().map(without_marks).collect::<Vec<_>>();
    let line = lines.join(" ");
    let mut text = line.trim_start_matches(['*', '_', ' ', '(']);
    let label = text.trim_start_matches(|character: char| character.is_ascii_digit());
    let label = if label.len() < text.len() {
        label
    } else {
        text.trim_start_matches(|character: char| character.is_ascii_alphabetic())
    };
    let is_short = (1..=2).contains(&(text.len() - label.len()));
    if is_short && let Some(rest) = label.strip_prefix([')', '.']) {
        text = rest;
    } else {
        text = &line;
    }
    text.trim_matches(['*', '_', ' ']).to_string()
}

/// The formulas of a sentence, and its words without them.
fn formulas(text: &str) -> (Vec<&str>, String) {
    let mut found = Vec::new();
    let mut words = String::new();
    let mut at = 0;
    while let Some(start) = text.get(at..).and_then(|rest| rest.find('$')) {
        let start = at + start;
        let end = start + length_inside(&text[start..], '$');
        words.push_str(&text[at..start]);
        words.push('\u{1}');
        found.push(text[start..end].trim_matches('$').trim());
        at = end;
    }
    words.push_str(&text[at..]);
    (found, words)
}

fn words(text: &str) -> Vec<String> {
    let folded = fold(text);
    let words =
        folded.split(|character: char| !character.is_ascii_alphanumeric() && character != '\'');
    words
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

fn opens_with(text: &str, openings: &[&str]) -> bool {
    let words = words(&formulas(text).1);
    openings.iter().any(|opening| {
        let mut opening = opening.split(' ');
        let mut own = words.iter();
        opening.all(|word| own.next().is_some_and(|own| own == word))
    })
}

fn has_digit(text: &str) -> bool {
    text.contains(|character: char| character.is_ascii_digit())
}

/// The sign that a formula gives a value, if it does nothing else.
fn named_sign(formula: &str) -> Option<(String, &str)> {
    let formula = formula.trim().trim_matches('$');
    let (sign, value) = formula
        .split_once('=')
        .or_else(|| formula.split_once("\\approx"))?;
    let sign = one_sign(sign.trim_end_matches('&'))?;
    Some((sign, value.trim()))
}

fn one_sign(formula: &str) -> Option<String> {
    let sign: String = formula.chars().filter(|it| !it.is_whitespace()).collect();
    let is_sum = sign.contains(['+', '-', '/', '=', '<', '>', ',', '&'])
        || ["\\frac", "\\int", "\\sum", "\\cdot", "\\times", "\\sqrt"]
            .iter()
            .any(|command| sign.contains(command));
    (!sign.is_empty() && sign.len() <= LONGEST_SIGN && !is_sum).then_some(sign)
}

/// `F = 2 \cdot 3 = 6`, which works something out.
fn is_worked_out(formula: &str) -> bool {
    let steps = formula.split(',').map(|part| part.matches('=').count());
    steps.max().unwrap_or(0) > 1
}

/// Whether nothing but values stands here: how many, as in "$E = 210$ GPa and $L = 2$ m".
fn values(text: &str) -> usize {
    let (formulas, words) = formulas(text);
    let count = formulas
        .iter()
        .flat_map(|formula| formula.split(','))
        .filter(|formula| named_sign(formula).is_some_and(|(_, value)| has_digit(value)))
        .count();
    let others = words
        .split(|character: char| character.is_whitespace() || character == '\u{1}')
        .map(|word| word.trim_matches(|character: char| ".,;:*_".contains(character)))
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>();
    let is_unit = |word: &&str| word.chars().count() <= 5;
    if others.iter().all(is_unit)
        && others.len() <= count * 2
        && !formulas.iter().any(|it| is_worked_out(it))
    {
        count
    } else {
        0
    }
}

/// Reads what stands below a question, or below the title that names it.
pub(crate) struct Reader<'a> {
    text: &'a str,
    below: Below,
    pub shown: Vec<Range<usize>>,
    /// What was covered so far.
    covered: String,
    has_asked: bool,
    has_answer: bool,
    leads: Leads,
    /// Whether what it leads to is given.
    leads_to_givens: bool,
    list_goes_on: bool,
    /// The list that the question itself is an item of: whether letters name its items, and how
    /// far it is moved in.
    list: Option<(bool, usize)>,
    /// What is asked for, as `F` in "Find $F$".
    signs: HashSet<String>,
    words: HashSet<String>,
    is_proof: bool,
    after_formula: bool,
}

impl<'a> Reader<'a> {
    /// `title` can ask something itself.
    pub fn read(text: &'a str, title: &str, blocks: &[Block], below: Below) -> Vec<Range<usize>> {
        let mut reader = Self {
            text,
            below,
            shown: Vec::new(),
            covered: String::new(),
            has_asked: false,
            has_answer: false,
            leads: Leads::Nowhere,
            leads_to_givens: false,
            list_goes_on: false,
            list: None,
            signs: HashSet::default(),
            words: HashSet::default(),
            is_proof: false,
            after_formula: false,
        };
        if asks(title) && !reader.asks_later(blocks) {
            reader.note_question(title);
        }
        for (index, block) in blocks.iter().enumerate() {
            match block.kind {
                BlockKind::Text => reader.read_text(blocks, index),
                kind => {
                    let shows = reader.shows_drawn(kind, block);
                    reader.put(block.range.clone(), shows);
                    reader.after_formula = shows && kind == BlockKind::Formula;
                    if !(reader.leads_to_givens && reader.after_formula) {
                        reader.leads = Leads::Nowhere;
                    }
                }
            }
        }
        if !reader.has_asked && below == Below::Unmarked {
            reader.shown = reader.first_words(blocks);
        }
        reader.shown
    }

    fn get(&self, range: &Range<usize>) -> &'a str {
        self.text.get(range.clone()).unwrap_or_default()
    }

    fn sentences(&self, block: &Block) -> Vec<Range<usize>> {
        let start = block.range.start;
        let sentences = sentences(self.get(&block.range)).into_iter();
        sentences
            .map(|range| start + range.start..start + range.end)
            .collect()
    }

    fn put(&mut self, range: Range<usize>, shows: bool) {
        if shows {
            self.shown.push(range);
        } else {
            self.covered.push_str(self.get(&range));
            self.covered.push('\n');
            self.has_answer = true;
        }
    }

    /// Where nothing asks in a way that is known, the first paragraph is the question.
    fn first_words(&self, blocks: &[Block]) -> Vec<Range<usize>> {
        let Some(first) = blocks.first() else {
            return Vec::new();
        };
        if first.kind != BlockKind::Text {
            return vec![first.range.clone()];
        }
        let sentences = self.sentences(first).into_iter().enumerate();
        sentences
            .take_while(|(index, range)| {
                let sentence = self.get(range);
                let tells = opens_answer(sentence) || self.tells(&plain(sentence));
                *index == 0 || !tells
            })
            .map(|(_, range)| range)
            .collect()
    }

    /// Whether the text goes on to ask before it tells anything, so that what comes first is
    /// about the question, as it is below a title that asks already.
    fn asks_later(&self, blocks: &[Block]) -> bool {
        for block in blocks {
            if block.kind != BlockKind::Text {
                let is_worked_out =
                    block.kind == BlockKind::Formula && is_worked_out(self.get(&block.range));
                if is_worked_out || block.kind == BlockKind::Callout {
                    return false;
                }
                continue;
            }
            for sentence in self.sentences(block) {
                let own = plain(self.get(&sentence));
                if self.asks_here(&own) {
                    return true;
                }
                if opens_answer(self.get(&sentence)) || self.tells(&own) {
                    return false;
                }
            }
        }
        false
    }

    /// Remembers what a question asks for.
    fn note_question(&mut self, question: &str) {
        self.has_asked = true;
        let question = plain(question);
        self.is_proof = opens_with(&question, PROOFS);
        self.words = words(&formulas(&question).1).into_iter().collect();
        if self.is_proof {
            return;
        }
        // In "Find $u$ and $v$ for $x = 2$" it is the first two.
        let mut rest = question.as_str();
        while let Some(start) = rest.find('$') {
            let before = words(&rest[..start]);
            let is_next = self.signs.is_empty()
                || before
                    .iter()
                    .all(|word| ["and", "et"].contains(&word.as_str()));
            let end = start + length_inside(&rest[start..], '$');
            let sign = one_sign(rest[start..end].trim_matches('$'));
            let Some(sign) = sign.filter(|_| is_next) else {
                break;
            };
            self.signs.insert(sign);
            rest = &rest[end..];
        }
    }

    fn is_question(sentence: &str) -> bool {
        let end = sentence.trim_end_matches(['*', '_', ')', '"', '”', '»', '\'', ' ']);
        end.ends_with('?')
    }

    /// Whether a sentence asks, and not only sounds like it, as a step of the work does.
    fn asks_here(&self, sentence: &str) -> bool {
        if Self::is_question(sentence) {
            return true;
        }
        if !asks(sentence) {
            return false;
        }
        let (formulas, words) = formulas(sentence);
        if opens_with(sentence, CHECKS) {
            let second = sentence.split_whitespace().next().unwrap_or_default();
            return !second.ends_with(':');
        }
        opens_with(sentence, PROOFS)
            || !(leads_to_result(&words, &formulas)
                || (self.has_asked && self.gives_what_is_asked(sentence)))
    }

    /// Whether a sentence says what comes out.
    fn tells(&self, sentence: &str) -> bool {
        let (formulas, words) = formulas(sentence);
        let folded = fold(&words);
        opens_with(sentence, TELLING)
            || leads_to_result(&words, &formulas)
            || self.gives_what_is_asked(sentence)
            || THEREFORE.iter().any(|word| {
                folded
                    .split(|character: char| {
                        !character.is_ascii_alphanumeric() && character != '\''
                    })
                    .any(|own| own == *word)
            })
    }

    /// `F = 3` where `F` was asked for. What is zero is a condition.
    fn gives_what_is_asked(&self, text: &str) -> bool {
        let (formulas, _) = formulas(text);
        let formulas = formulas
            .iter()
            .flat_map(|formula| formula.split([',', ';']));
        self.is_any_asked(formulas)
    }

    fn is_any_asked<'b>(&self, mut formulas: impl Iterator<Item = &'b str>) -> bool {
        !self.is_proof
            && formulas.any(|formula| {
                named_sign(formula)
                    .is_some_and(|(sign, value)| self.signs.contains(&sign) && value != "0")
            })
    }

    fn gives(&self, sentence: &str, is_right_after: bool) -> bool {
        if self.tells_more_than_it_gives(sentence) {
            return false;
        }
        let (formulas, words) = formulas(sentence);
        let has_value = has_digit(&words) || formulas.iter().any(|formula| formula.contains('='));
        opens_with(sentence, GIVENS)
            || opens_with(sentence, SUPPOSALS)
            || (opens_with(sentence, TAKES) && (has_value || is_right_after))
            || opens_with(sentence, GOING_ON) && !self.has_main_clause(sentence)
            || (values(sentence) > 1)
    }

    fn tells_more_than_it_gives(&self, sentence: &str) -> bool {
        let (formulas, words) = formulas(sentence);
        leads_to_result(&words, &formulas)
            || self.gives_what_is_asked(sentence)
            || words
                .split_whitespace()
                .any(|word| THEREFORE.contains(&fold(word).as_str()))
    }

    /// "Using the balance, $F = 3$" says something, and "using $E = 210$ GPa, $L = 2$ m" gives.
    fn has_main_clause(&self, sentence: &str) -> bool {
        let words = formulas(sentence).1;
        let Some((opening, rest)) = words.split_once(',') else {
            return false;
        };
        let has_verb = [
            " is ",
            " are ",
            " est ",
            " sont ",
            " becomes ",
            " gives ",
            " donne ",
        ]
        .iter()
        .any(|verb| format!("{rest} ").contains(verb));
        has_verb && !opens_with(sentence, &["where", "ou"])
            || (!opening.contains('\u{1}') && !has_digit(opening) && rest.contains('\u{1}'))
    }

    /// `(2 points)`, `(see figure 3)` or `[4 pts]`.
    fn is_aside(sentence: &str) -> bool {
        let sentence = sentence
            .trim()
            .trim_matches(['*', '_'])
            .trim_end_matches('.');
        let is_short = sentence.split_whitespace().count() <= 4;
        if is_short && points(sentence).is_some() {
            return true;
        }
        let inside = sentence
            .strip_prefix('(')
            .and_then(|it| it.strip_suffix(')'));
        inside.is_some_and(|inside| {
            let is_empty = !has_digit(inside) && !inside.contains(['=', '$']);
            is_empty || opens_with(inside, &["see", "voir", "cf", "fig", "figure"])
        }) && !opens_answer(sentence)
    }

    fn read_text(&mut self, blocks: &[Block], index: usize) {
        let Some(block) = blocks.get(index) else {
            return;
        };
        let is_introduced = if block.is_item {
            self.list_goes_on
        } else {
            self.leads == Leads::ToAnything
        };
        let is_of_list = block.label.is_some() && block.label == self.list;
        let mut is_given = self.leads_to_givens && is_introduced;
        let mut is_marked = false;
        let mut last_shown = "";
        let mut is_choice = false;
        for (place, range) in self.sentences(block).into_iter().enumerate() {
            let sentence = self.get(&range);
            let own = plain(sentence);
            let asks = self.asks_here(&own);
            let shows = if !self.has_asked {
                true
            } else if is_marked || opens_answer(sentence) {
                is_marked = true;
                false
            } else if is_choice && !self.tells(&own) {
                true
            } else if Self::is_question(&own) {
                !self.has_answer || !self.repeats_covered(&own)
            } else if asks
                && (!self.has_answer
                    || is_of_list && place == 0
                    || opens_with(
                        &own,
                        &[
                            "compute",
                            "find",
                            "determine",
                            "calculate",
                            "calculer",
                            "calculez",
                            "determiner",
                            "determinez",
                        ],
                    ) && !self.tells(&own)
                        && !self.repeats_covered(&own))
            {
                true
            } else if is_introduced && place == 0 && !self.tells(&own) {
                !(block.is_item && !is_given && self.has_label_that_is_asked(&own))
            } else if self.has_answer {
                false
            } else {
                is_given && !self.tells_more_than_it_gives(&own) && !(tells_value(&own))
                    || self.gives(&own, place > 0)
                    || Self::is_aside(sentence)
                    || self.after_formula
                        && place == 0
                        && own.starts_with(char::is_lowercase)
                        && !self.tells(&own)
                    || block.is_item && self.is_list_of_values(blocks, index)
                    || self.below == Below::Marked && !tells_value(&own)
            };
            is_choice = shows && {
                let words = words(&own);
                words.len() > 1 && words.iter().all(|word| CHOICES.contains(&word.as_str()))
            };
            if shows {
                last_shown = sentence;
                if place == 0 && (is_of_list || is_introduced && block.is_item) {
                    self.has_answer = false;
                }
                if asks {
                    if !self.has_asked {
                        self.list = block.label;
                    }
                    self.note_question(sentence);
                }
                is_given |= place == 0 && opens_with(&own, GIVENS) && names_givens(&own);
            } else {
                last_shown = "";
            }
            self.put(range, shows);
        }
        self.after_formula = false;
        let ends = last_shown.trim_end_matches([' ', '*', '_']);
        let last_word = words(&formulas(ends).1).last().cloned().unwrap_or_default();
        let ends_in_word = ends.ends_with(char::is_alphabetic);
        self.leads = if ends.ends_with([':', ','])
            || (ends_in_word && BEFORE_GIVENS.contains(&last_word.as_str()))
        {
            Leads::ToAnything
        } else if ends.is_empty() || ends.trim_end_matches('$').ends_with(['.', '?', '!']) {
            Leads::Nowhere
        } else {
            Leads::ToFormula
        };
        self.leads_to_givens = self.leads != Leads::Nowhere
            && (is_given
                || words(ends)
                    .iter()
                    .rev()
                    .take(4)
                    .any(|word| BEFORE_GIVENS.contains(&word.as_str())));
        // A list that is led to goes on to its end.
        if self.leads == Leads::ToAnything {
            self.list_goes_on = true;
        } else if block.is_item {
            self.leads_to_givens |= is_given;
        } else if block.indent == 0 {
            self.list_goes_on = false;
        }
    }

    /// Whether a question in the middle of an answer has a number that was covered.
    fn repeats_covered(&self, sentence: &str) -> bool {
        let numbers = |text: &str| {
            let words = text.split(|character: char| !character.is_ascii_digit());
            let numbers = words.filter(|word| !word.is_empty()).map(str::to_string);
            numbers.collect::<HashSet<_>>()
        };
        !numbers(sentence).is_disjoint(&numbers(&self.covered))
    }

    fn asks_for_label(&self, label: &str) -> bool {
        let label = label.trim().trim_matches(['*', '$', '_']);
        self.signs.contains(label)
            || words(label)
                .iter()
                .any(|word| word.len() > 3 && self.words.contains(word))
    }

    /// "inlet: 3 bar" where the pressure at the inlet was asked for.
    fn has_label_that_is_asked(&self, item: &str) -> bool {
        let label = item.split([':', '=']).next().unwrap_or_default();
        label.len() < item.len() && has_digit(&item[label.len()..]) && self.asks_for_label(label)
    }

    /// Whether the item is one of several that each give a value, none of which is asked for.
    fn is_list_of_values(&self, blocks: &[Block], index: usize) -> bool {
        let (above, below) = blocks.split_at(index);
        let indent = below.first().map(|block| block.indent);
        let is_item = |block: &&Block| block.is_item && Some(block.indent) == indent;
        let above = above.iter().rev().take_while(is_item);
        let items = above.chain(below.iter().take_while(is_item));
        let items = items
            .map(|block| plain(self.get(&block.range)))
            .collect::<Vec<_>>();
        items.len() > 1
            && items.iter().all(|item| {
                let (formulas, _) = formulas(item);
                let names_value = formulas
                    .iter()
                    .any(|formula| named_sign(formula).is_some_and(|(_, value)| has_digit(value)));
                let is_labelled = item.split_once(':').is_some_and(|(label, value)| {
                    let value = value.trim_start_matches([' ', '*', '_', '$', '-']);
                    label.split_whitespace().count() <= 6
                        && value.split_whitespace().count() <= 4
                        && value.starts_with(|first: char| first.is_ascii_digit())
                });
                (names_value || is_labelled)
                    && !self.tells(item)
                    && !self.has_label_that_is_asked(item)
            })
    }

    fn shows_drawn(&self, kind: BlockKind, block: &Block) -> bool {
        if !self.has_asked {
            return true;
        }
        if self.has_answer {
            return false;
        }
        let points_below =
            self.leads != Leads::Nowhere || POINTING.iter().any(|word| self.words.contains(*word));
        let asks_for = |words: &[&str]| words.iter().any(|word| self.words.contains(*word));
        match kind {
            BlockKind::Formula => self.shows_formula(self.get(&block.range)),
            BlockKind::Picture => {
                !names_solution(self.get(&block.range)) && (points_below || !asks_for(DRAWINGS))
            }
            BlockKind::Code => {
                let writes = asks_for(PROGRAMS)
                    && asks_for(&["write", "implement", "give", "ecrire", "ecrivez", "donner"]);
                points_below || !writes
            }
            BlockKind::Callout => self.shows_callout(self.get(&block.range)),
            BlockKind::Table => {
                self.below == Below::Marked
                    || self.leads_to_givens
                    || asks_for(&["table", "tableau"])
                    || !self.table_answers(self.get(&block.range))
            }
            BlockKind::Text => true,
        }
    }

    /// A table of lengths may be given to find a force. A table with
    /// the requested force already filled in answers the question.
    fn table_answers(&self, table: &str) -> bool {
        let named = |cell: &str| {
            let cell = cell.trim().trim_matches(['*', '$', '_']);
            self.asks_for_label(cell)
                || opens_with(
                    cell,
                    &["answer", "result", "solution", "reponse", "resultat"],
                )
        };
        let mut lines = table.lines().map(without_marks);
        let header = lines.next().unwrap_or_default();
        let columns = header.split('|').map(named).collect::<Vec<_>>();
        lines.any(|row| {
            let mut row_names_it = false;
            let mut has_value = false;
            for (column, cell) in row.split('|').enumerate() {
                row_names_it |= named(cell);
                if has_digit(cell) {
                    if columns.get(column) == Some(&true) {
                        return true;
                    }
                    has_value = true;
                }
            }
            row_names_it && has_value
        })
    }

    fn shows_formula(&self, formula: &str) -> bool {
        let source = formula.lines().map(without_marks).collect::<Vec<_>>();
        let source = source.join(" ").replace("$$", "");
        if self.is_any_asked(source.split([',', ';']).flat_map(|part| part.split("\\\\"))) {
            return false;
        }
        if self.below == Below::Marked {
            return true;
        }
        if self.leads == Leads::Nowhere {
            return false;
        }
        if self.leads_to_givens || self.is_proof {
            return true;
        }
        let Some((_, value)) = named_sign(&source) else {
            return !is_worked_out(&source);
        };
        let ends_in_number = {
            let end = value.trim_end_matches(['.', ' ', '}']);
            let last = end.rsplit([' ', '~', ',', '{', '=']).next().unwrap_or(end);
            let is_calculation = has_digit(value) && !value.contains('(');
            is_calculation
                && (has_digit(last) || value.contains("\\text") || value.contains("\\mathrm"))
        };
        let is_left_to_do = ["\\int", "\\sum", "\\lim", "\\begin", "\\prod", "\\det"]
            .iter()
            .any(|command| value.contains(command));
        !is_worked_out(&source)
            && (is_left_to_do || !ends_in_number && self.leads == Leads::ToAnything)
    }

    /// A callout is given when it says so. "Result" is none.
    fn shows_callout(&self, callout: &str) -> bool {
        let mut lines = callout.lines().map(without_marks);
        let first = lines.next().unwrap_or_default();
        let Some((kind, title)) = first.strip_prefix("[!").and_then(|it| it.split_once(']')) else {
            return false;
        };
        let title = title.trim_start_matches(['+', '-']).trim();
        let body = lines.collect::<Vec<_>>().join("\n");
        let kind = kind.to_ascii_lowercase();
        let names = [
            GIVENS,
            &[
                "tip",
                "help",
                "figure",
                "units",
                "unites",
                "rappels",
                "formulas",
                "formulaire",
            ],
        ];
        let says_given = names.iter().any(|names| opens_with(title, names));
        let begins_given = || {
            let first = sentences(&body).into_iter().next();
            first.is_some_and(|range| self.gives(&plain(&body[range]), false))
        };
        let is_kind = ["hint", "tip", "help", "question", "important", "data"].contains(&&*kind);
        let is_named = !title.is_empty() && !says_given;
        !opens_answer(title)
            && (says_given
                || (is_kind && !(is_named && kind != "question"))
                || !is_named && begins_given()
                || self.below == Below::Marked)
            && !self.gives_what_is_asked(&body)
    }
}

/// Whether a line only names what comes: "Given:" or "**Data**".
fn names_givens(sentence: &str) -> bool {
    sentence.contains(':') || words(sentence).len() <= 3
}

/// "It is 3 bar" or "So $F = 2$": what is told and has a value.
fn tells_value(sentence: &str) -> bool {
    let (formulas, words) = formulas(sentence);
    let has_value = has_digit(sentence) || sentence.contains('=');
    opens_answer(sentence)
        || has_value && (opens_with(sentence, TELLING) || leads_to_result(&words, &formulas))
}

fn leads_to_result(words: &str, formulas: &[&str]) -> bool {
    let folded = format!("{} ", fold(words));
    RESULTS.iter().any(|result| folded.contains(result))
        || formulas.iter().any(|formula| {
            is_worked_out(formula)
                || ["\\Rightarrow", "\\implies", "\\therefore"]
                    .iter()
                    .any(|mark| formula.contains(mark))
        })
}
