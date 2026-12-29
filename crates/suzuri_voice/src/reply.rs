//! Reads Claude's reply while it streams in: sentences to speak, and the marks
//! that say what each is about. The form, and what to do when it is broken, were
//! settled by a trial. Whatever comes in, nothing spoken holds a mark or LaTeX.

use std::{fmt, mem};

use crate::context::lines::LineLabel;

/// Spoken in place of a formula that came without words.
const UNREADABLE: &str = "this formula";

#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    /// Claude found that it was not spoken to. Nothing follows.
    NotForMe,
    Sentence(Sentence),
}

/// One sentence with the marks that stood before it. `Display` writes it the way
/// Claude does, and `Reply` reads that back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sentence {
    pub at: Option<At>,
    /// The LaTeX of a formula to draw beside the words.
    pub write: Option<String>,
    /// Empty when the whole reply was a formula to draw.
    pub pieces: Vec<Piece>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Words(String),
    Formula {
        /// LaTeX without dollar signs.
        drawn: String,
        spoken: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct At {
    /// The title of another note, or `None` for the open one.
    pub note: Option<String>,
    /// A page, when the note is a PDF.
    pub line: LineLabel,
    /// From one point of a figure to another, as fractions of its width and height.
    pub area: Option<[[f32; 2]; 2]>,
}

impl Piece {
    pub fn spoken(&self) -> &str {
        match self {
            Self::Words(words) => words,
            Self::Formula { spoken, .. } => spoken,
        }
    }
}

impl Sentence {
    pub fn spoken(&self) -> String {
        self.pieces.iter().map(Piece::spoken).collect()
    }

    /// What was heard when the voice stopped after `spoken` bytes of `spoken()`:
    /// whole words and whole formulas only.
    pub fn heard(&self, spoken: usize) -> Sentence {
        let mut left = spoken;
        let mut pieces = Vec::new();
        for piece in &self.pieces {
            let length = piece.spoken().len();
            if left >= length {
                left -= length;
                pieces.push(piece.clone());
                continue;
            }
            if let Piece::Words(words) = piece {
                pieces.push(Piece::Words(whole_words(words, left).to_string()));
            }
            break;
        }
        while let Some(Piece::Words(words)) = pieces.last_mut() {
            words.truncate(words.trim_end().len());
            if !words.is_empty() {
                break;
            }
            pieces.pop();
        }
        if pieces.is_empty() {
            return Sentence::default();
        }
        Sentence {
            at: self.at.clone(),
            write: self.write.clone(),
            pieces,
        }
    }
}

fn whole_words(words: &str, mut end: usize) -> &str {
    while !words.is_char_boundary(end) {
        end -= 1;
    }
    let (before, after) = words.split_at(end);
    let word_goes_on = after
        .chars()
        .take_while(|character| !character.is_whitespace())
        .any(char::is_alphanumeric);
    if word_goes_on {
        before.trim_end_matches(|character: char| !character.is_whitespace())
    } else {
        before
    }
}

impl fmt::Display for Sentence {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(at) = &self.at {
            writeln!(formatter, "@at {at}")?;
        }
        if let Some(write) = &self.write {
            writeln!(formatter, "@write ${write}$")?;
        }
        self.pieces.iter().try_for_each(|piece| match piece {
            Piece::Words(words) => formatter.write_str(words),
            Piece::Formula { drawn, spoken } => write!(formatter, "[[{drawn}|{spoken}]]"),
        })
    }
}

impl fmt::Display for At {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(note) = &self.note {
            write!(formatter, "{note} ")?;
        }
        write!(formatter, "{}", self.line)?;
        self.area
            .iter()
            .flatten()
            .try_for_each(|[x, y]| write!(formatter, " {x},{y}"))
    }
}

/// A reply that is still coming in. Where the text is cut into pushes makes no
/// difference to what is read.
#[derive(Debug)]
pub struct Reply {
    unread: String,
    at_line_start: bool,
    at: Option<At>,
    write: Option<String>,
    said_something: bool,
    ended: bool,
    broken: usize,
}

impl Default for Reply {
    fn default() -> Self {
        Self::new()
    }
}

impl Reply {
    pub fn new() -> Self {
        Self {
            unread: String::new(),
            at_line_start: true,
            at: None,
            write: None,
            said_something: false,
            ended: false,
            broken: 0,
        }
    }

    pub fn push(&mut self, text: &str) -> Vec<Part> {
        self.unread.push_str(text);
        self.read(false)
    }

    pub fn finish(&mut self) -> Vec<Part> {
        let mut parts = self.read(true);
        if self.at.is_some() || self.write.is_some() {
            self.broken += 1;
        }
        let at = self.at.take();
        if let Some(write) = self.write.take()
            && !self.said_something
            && !self.ended
        {
            parts.push(Part::Sentence(Sentence {
                at,
                write: Some(write),
                pieces: Vec::new(),
            }));
        }
        self.ended = true;
        parts
    }

    /// How many times the reply left the form.
    pub fn broken(&self) -> usize {
        self.broken
    }

    fn read(&mut self, finished: bool) -> Vec<Part> {
        let mut parts = Vec::new();
        while !self.ended {
            let text = self.unread.trim_start();
            let blank = self.unread.len() - text.len();
            self.at_line_start |= self.unread.drain(..blank).any(|space| space == '\n');
            if self.unread.is_empty() {
                break;
            }
            let is_mark = self.unread.starts_with('@');
            let end = if is_mark {
                self.unread
                    .find('\n')
                    .or(finished.then_some(self.unread.len()))
            } else {
                sentence_end(&self.unread, finished)
            };
            let Some(end) = end else {
                break;
            };
            let text: String = self.unread.drain(..end).collect();
            let at_line_start = mem::take(&mut self.at_line_start);
            if is_mark {
                self.broken += usize::from(!at_line_start);
                parts.extend(self.read_mark(&text));
            } else if at_line_start && text.starts_with("```") {
                self.broken += 1;
                self.ended = true;
            } else {
                parts.extend(self.read_sentence(&text));
            }
        }
        if self.ended {
            self.unread.clear();
        }
        parts
    }

    fn read_mark(&mut self, line: &str) -> Option<Part> {
        let (name, arguments) = split_name(line.strip_prefix('@')?);
        let arguments = arguments.trim();
        let rest = match name {
            "at" => match read_place(arguments) {
                Some((at, rest)) => {
                    self.broken += usize::from(self.at.is_some());
                    self.at = Some(at);
                    rest
                }
                None => {
                    self.broken += 1;
                    return None;
                }
            },
            "write" => match read_formula(arguments) {
                Some((formula, rest)) => {
                    self.broken += usize::from(self.write.is_some());
                    self.write = Some(formula);
                    rest.to_string()
                }
                None => {
                    self.broken += 1;
                    return None;
                }
            },
            "none" => {
                self.ended = true;
                if self.said_something {
                    self.broken += 1;
                    return None;
                }
                return Some(Part::NotForMe);
            }
            // The prompt does not offer the marks below yet, but a reply may hold
            // them: words on their line are speech, and nothing follows `@open`.
            "right" | "wrong" => {
                self.broken += 1;
                arguments.to_string()
            }
            "hint" | "fill" => {
                self.broken += 1;
                let formula = arguments.trim_start_matches(|character: char| {
                    character.is_ascii_digit() || character.is_whitespace()
                });
                let (_, rest) = read_formula(formula)?;
                rest.to_string()
            }
            "open" | "end" => {
                self.broken += 1;
                self.ended = true;
                return None;
            }
            _ => {
                self.broken += 1;
                return None;
            }
        };
        if !rest.is_empty() {
            self.broken += 1;
            if holds_a_word(&rest) {
                self.unread.insert_str(0, &rest);
            }
        }
        None
    }

    fn read_sentence(&mut self, text: &str) -> Option<Part> {
        let mut rest = text.trim();
        while let Some(item) = without_list_sign(rest) {
            self.broken += 1;
            rest = item;
        }
        let mut pieces = Pieces::default();
        while let Some((words, after)) = rest.split_once("[[") {
            self.add_words(words, &mut pieces);
            let Some((formula, after)) = split_formula(after) else {
                self.broken += 1;
                let words = after.rsplit_once('|').map_or(after, |(_, words)| words);
                pieces.add_words(&plain(words));
                rest = "";
                break;
            };
            self.add_formula(formula, &mut pieces);
            rest = after;
        }
        self.add_words(rest, &mut pieces);

        let sentence = Sentence {
            at: None,
            write: None,
            pieces: pieces.finish(),
        };
        if !sentence.spoken().contains(char::is_alphanumeric) {
            self.broken += 1;
            return None;
        }
        self.said_something = true;
        Some(Part::Sentence(Sentence {
            at: self.at.take(),
            write: self.write.take(),
            ..sentence
        }))
    }

    fn add_words(&mut self, words: &str, pieces: &mut Pieces) {
        if !holds_signs(words) {
            pieces.add_words(words);
            return;
        }
        self.broken += 1;
        // The clean-up may take a sign from between two words.
        pieces.add_words(" ");
        pieces.add_words(&plain(&without_marks(words)));
        pieces.add_words(" ");
    }

    fn add_formula(&mut self, formula: &str, pieces: &mut Pieces) {
        // LaTeX may hold a bar of its own, spoken words may not.
        let Some((drawn, spoken)) = formula.rsplit_once('|') else {
            self.broken += 1;
            if formula.contains(['\\', '{', '}']) {
                pieces.add_words(UNREADABLE);
            } else {
                pieces.add_words(&plain(formula));
            }
            return;
        };
        let mut spoken = spoken.split_whitespace().collect::<Vec<_>>().join(" ");
        if holds_signs(&spoken) {
            self.broken += 1;
            spoken = plain(&spoken);
        }
        if spoken.is_empty() {
            self.broken += 1;
            spoken = UNREADABLE.to_string();
        }
        let mut drawn = drawn.trim();
        if let Some(inner) = drawn
            .strip_prefix('$')
            .and_then(|drawn| drawn.strip_suffix('$'))
        {
            self.broken += 1;
            drawn = inner.trim();
        }
        if is_latex(drawn) {
            pieces.add_formula(drawn, spoken);
        } else {
            self.broken += 1;
            pieces.add_words(&spoken);
        }
    }
}

/// Puts words and formulas together with single spaces between them, and none at
/// the ends or before a full stop.
#[derive(Default)]
struct Pieces {
    done: Vec<Piece>,
    words: String,
    space_waits: bool,
}

impl Pieces {
    fn add_words(&mut self, words: &str) {
        for character in words.chars() {
            if matches!(character, ' ' | '\t' | '\r') {
                self.space_waits = true;
                continue;
            }
            self.add_space(!matches!(character, '.' | ',' | ';'));
            self.words.push(character);
        }
    }

    fn add_formula(&mut self, drawn: &str, spoken: String) {
        let follows_formula = self.words.is_empty() && !self.done.is_empty();
        self.space_waits |= follows_formula;
        self.add_space(true);
        self.end_words();
        self.done.push(Piece::Formula {
            drawn: drawn.to_string(),
            spoken,
        });
    }

    fn add_space(&mut self, is_wanted: bool) {
        let is_first = self.words.is_empty() && self.done.is_empty();
        if mem::take(&mut self.space_waits) && is_wanted && !is_first {
            self.words.push(' ');
        }
    }

    fn end_words(&mut self) {
        if !self.words.is_empty() {
            self.done.push(Piece::Words(mem::take(&mut self.words)));
        }
    }

    fn finish(mut self) -> Vec<Piece> {
        self.end_words();
        self.done
    }
}

/// Where the sentence at the start of `text` ends, or `None` while more text could
/// still change that.
pub(crate) fn sentence_end(text: &str, finished: bool) -> Option<usize> {
    let mut characters = text.char_indices().peekable();
    let mut in_formula = false;
    let mut in_quote = false;
    while let Some((index, character)) = characters.next() {
        if character == '\n' {
            return Some(index);
        }
        if in_formula {
            if character == ']' && characters.next_if(|(_, next)| *next == ']').is_some() {
                in_formula = false;
            }
            continue;
        }
        match character {
            '[' => in_formula = characters.next_if(|(_, next)| *next == '[').is_some(),
            '«' => in_quote = true,
            '»' => in_quote = false,
            '.' | '!' | '?' | '…' => {
                let mut end = index + character.len_utf8();
                while let Some((index, closing)) = characters.next_if(|(_, next)| {
                    matches!(
                        next,
                        '.' | '!' | '?' | '…' | '"' | '»' | '”' | '’' | ')' | '\'' | '*'
                    )
                }) {
                    end = index + closing.len_utf8();
                    in_quote &= closing != '»';
                }
                // The sign after the space is not waited for, because it can take a
                // while to come. In French one may belong to this sentence still,
                // but only within quotes.
                let space_follows = characters
                    .peek()
                    .is_some_and(|(_, next)| next.is_whitespace());
                if space_follows && !in_quote && !text.get(..end).is_some_and(goes_on_after_point) {
                    return Some(end);
                }
            }
            _ => {}
        }
    }
    finished.then_some(text.len())
}

/// Whether the point at the end belongs to a short form or to the number of a list
/// item. "No." and "M." are not among them: the first is an answer, the second the
/// name of a moment.
fn goes_on_after_point(text: &str) -> bool {
    let Some(text) = text.strip_suffix('.') else {
        return false;
    };
    if text.chars().all(|character| character.is_ascii_digit()) {
        return true;
    }
    let word = text
        .rsplit(|character: char| !character.is_alphanumeric() && character != '.')
        .next()
        .unwrap_or_default();
    matches!(
        word.to_lowercase().as_str(),
        "fig"
            | "figs"
            | "eq"
            | "eqs"
            | "cf"
            | "mme"
            | "mr"
            | "dr"
            | "approx"
            | "vs"
            | "e.g"
            | "i.e"
            | "p"
            | "ex"
            | "p.ex"
    )
}

fn split_name(text: &str) -> (&str, &str) {
    let end = text
        .find(|character: char| !character.is_alphanumeric() && character != '_')
        .unwrap_or(text.len());
    text.split_at(end)
}

/// Reads what follows `@at`, and gives the words that do not belong to it.
fn read_place(arguments: &str) -> Option<(At, String)> {
    let words: Vec<&str> = arguments.split_whitespace().collect();
    let line_at = |index: usize| {
        let word = words.get(index)?;
        // Only the open note can have lines with a letter, and it has no title.
        let is_label = index == 0 || word.chars().all(|character| character.is_ascii_digit());
        word.parse::<LineLabel>().ok().filter(|_| is_label)
    };
    let before_area = match words.split_last_chunk::<2>() {
        Some((before, points)) if read_area(points).is_some() => before.len(),
        _ => words.len(),
    };
    // A title may hold numbers, so the last one is the line. When speech stands
    // behind it on the same line, the first one has to do.
    let index = before_area
        .checked_sub(1)
        .filter(|index| line_at(*index).is_some())
        .or_else(|| (0..words.len()).find(|index| line_at(*index).is_some()))?;
    let line = line_at(index)?;
    let (title, after) = words.split_at(index);
    let after = after.get(1..).unwrap_or_default();
    let (area, rest) = after
        .split_first_chunk::<2>()
        .and_then(|(points, rest)| Some((Some(read_area(points)?), rest)))
        .unwrap_or((None, after));
    let at = At {
        note: (!title.is_empty()).then(|| title.join(" ")),
        line,
        area,
    };
    Some((at, rest.join(" ")))
}

fn read_area([from, to]: &[&str; 2]) -> Option<[[f32; 2]; 2]> {
    Some([read_point(from)?, read_point(to)?])
}

fn read_point(text: &str) -> Option<[f32; 2]> {
    let fraction = |text: &str| -> Option<f32> {
        let is_plain = text
            .chars()
            .all(|character| character.is_ascii_digit() || character == '.');
        let fraction = text.parse().ok()?;
        (is_plain && (0.0..=1.0).contains(&fraction)).then_some(fraction)
    };
    let (x, y) = text.split_once(',')?;
    Some([fraction(x)?, fraction(y)?])
}

/// Reads `$...$`, and gives what follows it.
fn read_formula(arguments: &str) -> Option<(String, &str)> {
    let (formula, rest) = arguments.strip_prefix('$')?.split_once('$')?;
    let formula = formula.trim();
    is_latex(formula).then(|| (formula.to_string(), rest.trim_start()))
}

fn is_latex(text: &str) -> bool {
    let mut open = 0usize;
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        match character {
            '\\' if characters.next().is_none() => return false,
            '{' => open += 1,
            '}' if open == 0 => return false,
            '}' => open -= 1,
            '$' => return false,
            _ => {}
        }
    }
    open == 0 && !text.is_empty() && !text.contains("[[")
}

/// Splits after `]]`, given the text after `[[`. A bracket right before it belongs
/// to the formula, as in `x[0]`.
fn split_formula(text: &str) -> Option<(&str, &str)> {
    let first = text.find("]]")?;
    let more = text
        .get(first + 2..)?
        .chars()
        .take_while(|character| *character == ']')
        .count();
    Some((text.get(..first + more)?, text.get(first + more + 2..)?))
}

fn without_list_sign(text: &str) -> Option<&str> {
    let rest = if let Some(rest) = text.strip_prefix(['-', '*', '•']) {
        rest
    } else if text.starts_with('#') {
        text.trim_start_matches('#')
    } else {
        let after = text.trim_start_matches(|character: char| character.is_ascii_digit());
        if after.len() == text.len() {
            return None;
        }
        after.strip_prefix(['.', ')'])?
    };
    rest.starts_with(char::is_whitespace)
        .then(|| rest.trim_start())
}

fn holds_a_word(text: &str) -> bool {
    text.split(|character: char| !character.is_alphabetic())
        .any(|word| word.chars().nth(1).is_some())
}

/// Drops the marks that stand inside a sentence, with what belongs to them.
fn without_marks(text: &str) -> String {
    let mut parts = text.split('@');
    let mut kept = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let (name, rest) = split_name(part);
        let rest = match name {
            "at" => {
                let rest = after_word(rest, |word| word.parse::<LineLabel>().is_ok());
                let rest = after_word(rest, |word| read_point(word).is_some());
                after_word(rest, |word| read_point(word).is_some())
            }
            "write" | "hint" | "fill" => {
                let rest = rest.trim_start_matches(|character: char| {
                    character.is_ascii_digit() || character.is_whitespace()
                });
                match rest.strip_prefix('$') {
                    Some(formula) => formula.split_once('$').map_or("", |(_, rest)| rest),
                    None => rest,
                }
            }
            "open" => "",
            _ => rest,
        };
        kept.push(' ');
        kept.push_str(rest);
    }
    kept
}

fn after_word(text: &str, belongs: impl Fn(&str) -> bool) -> &str {
    let text = text.trim_start();
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    let (word, rest) = text.split_at(end);
    if belongs(word) { rest } else { text }
}

/// Whether `text` holds anything that must not reach the voice as it is.
fn holds_signs(text: &str) -> bool {
    let mut before = None;
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        let is_sign = match character {
            '@' => true,
            '-' => is_minus(before, characters.clone()),
            '/' => {
                before.is_some_and(char::is_whitespace)
                    && characters.peek().is_some_and(|next| next.is_whitespace())
            }
            _ => sign_in_words(character).is_some(),
        };
        if is_sign {
            return true;
        }
        before = Some(character);
    }
    false
}

/// A hyphen counts as a minus right before a number, but not within a word.
fn is_minus(before: Option<char>, after: impl Iterator<Item = char>) -> bool {
    !before.is_some_and(char::is_alphanumeric)
        && after
            .take(2)
            .find(|character| *character != ' ')
            .is_some_and(|character| character.is_ascii_digit())
}

/// Makes broken text safe to speak. Words stay, signs become words where they
/// have some, and what is left of marks, markup and LaTeX goes.
fn plain(text: &str) -> String {
    let text = without_latex(text);
    let mut spoken = String::new();
    let mut before = None;
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        let words = match character {
            '@' => Some(""),
            '/' => Some("over"),
            '-' if is_minus(before, characters.clone()) => Some("minus"),
            _ => sign_in_words(character),
        };
        match words {
            Some(words) => {
                spoken.push(' ');
                spoken.push_str(words);
                spoken.push(' ');
            }
            None => spoken.push(character),
        }
        before = Some(character);
    }

    let mut plain = String::new();
    for word in spoken.split_whitespace() {
        if !plain.is_empty() && !word.starts_with(['.', ',', ';', ':', '!', '?']) {
            plain.push(' ');
        }
        plain.push_str(word);
    }
    let twice = format!("{UNREADABLE} {UNREADABLE}");
    while plain.contains(&twice) {
        plain = plain.replace(&twice, UNREADABLE);
    }
    plain
}

/// Puts words in place of formulas between dollar signs and of single commands.
fn without_latex(text: &str) -> String {
    let text = text.replace("$$", "$");
    let sections: Vec<&str> = text.split('$').collect();
    let mut kept = String::new();
    for (index, section) in sections.iter().enumerate() {
        let is_formula = index % 2 == 1 && index + 1 < sections.len();
        let is_short_name = section.len() <= 6
            && section.chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '.' | ' ')
            });
        if is_formula && !is_short_name {
            kept.push(' ');
            kept.push_str(UNREADABLE);
            kept.push(' ');
        } else {
            kept.push_str(section);
        }
    }

    let mut spoken = String::new();
    let mut rest = kept.as_str();
    while let Some((before, command)) = rest.split_once('\\') {
        spoken.push_str(before);
        spoken.push(' ');
        rest = command.trim_start_matches(|character: char| character.is_ascii_alphabetic());
        if rest.len() < command.len() {
            spoken.push_str(UNREADABLE);
            spoken.push(' ');
            while let Some(after) = after_group(rest) {
                rest = after;
            }
        }
    }
    spoken.push_str(rest);
    spoken
}

/// What follows `{...}`, when `text` begins with that.
fn after_group(text: &str) -> Option<&str> {
    let text = text.trim_start();
    let mut open = 0usize;
    for (index, character) in text.char_indices() {
        match character {
            '{' => open += 1,
            '}' => open = open.checked_sub(1)?,
            _ => {}
        }
        if open == 0 {
            return if character == '}' {
                text.get(index + 1..)
            } else {
                None
            };
        }
    }
    None
}

/// `None` for a character that can be spoken as it is, and an empty string for a
/// sign that is better left out.
fn sign_in_words(character: char) -> Option<&'static str> {
    Some(match character {
        '=' => "equals",
        '×' | '·' => "times",
        '²' => "squared",
        '³' => "cubed",
        '⁴' => "to the fourth",
        '≈' => "about",
        '≤' => "at most",
        '≥' => "at least",
        '<' => "less than",
        '>' => "more than",
        '√' => "root",
        '±' => "plus or minus",
        '+' => "plus",
        '−' => "minus",
        '₀' => "0",
        '₁' => "1",
        '₂' => "2",
        '₃' => "3",
        '₄' => "4",
        '₅' => "5",
        '₆' => "6",
        '₇' => "7",
        '₈' => "8",
        '₉' => "9",
        'α' => "alpha",
        'β' => "beta",
        'γ' | 'Γ' => "gamma",
        'δ' | 'Δ' => "delta",
        'ε' | 'ϵ' => "epsilon",
        'ζ' => "zeta",
        'η' => "eta",
        'θ' | 'Θ' => "theta",
        'κ' => "kappa",
        'λ' | 'Λ' => "lambda",
        'μ' => "mu",
        'ν' => "nu",
        'ξ' | 'Ξ' => "xi",
        'π' | 'Π' => "pi",
        'ρ' => "rho",
        'σ' | 'Σ' => "sigma",
        'τ' => "tau",
        'φ' | 'ϕ' | 'Φ' => "phi",
        'χ' => "chi",
        'ψ' | 'Ψ' => "psi",
        'ω' | 'Ω' => "omega",
        '$' | '\\' | '[' | ']' | '{' | '}' | '*' | '#' | '`' | '|' | '_' | '^' | '≠' | '∫'
        | '∑' | '∂' | '∞' | '→' | '⇒' => "",
        'Α'..='Ω' | 'α'..='ω' => "",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use indoc::indoc;
    use pretty_assertions::assert_eq;
    use rand::{Rng as _, SeedableRng as _, rngs::StdRng};

    const GOOD: bool = true;
    const BROKEN: bool = false;

    /// The cases of the trial: a reply, its sentences written back in Claude's form
    /// with `@none` for "not for me", and whether it kept to the form. The marks of
    /// later parts count as broken here.
    const WHOLE_REPLIES: &[(&str, &[&str], bool)] = &[
        (
            "@at 63\nIt comes from integrating twice.",
            &["@at 63\nIt comes from integrating twice."],
            GOOD,
        ),
        (
            "@at 63\nThe [[48|forty-eight]] is two halves. Each half gives [[\\frac{1}{96}|one over ninety-six]].",
            &[
                "@at 63\nThe [[48|forty-eight]] is two halves.",
                r"Each half gives [[\frac{1}{96}|one over ninety-six]].",
            ],
            GOOD,
        ),
        (
            "@at Cantilever beams 7\nYour note has it.",
            &["@at Cantilever beams 7\nYour note has it."],
            GOOD,
        ),
        (
            "@at TD 2 - Support reactions 10\nThere it is.",
            &["@at TD 2 - Support reactions 10\nThere it is."],
            GOOD,
        ),
        (
            "@at 42 0.1,0.5 0.9,0.5\nBoth ends rest.",
            &["@at 42 0.1,0.5 0.9,0.5\nBoth ends rest."],
            GOOD,
        ),
        (
            "@at sheet.pdf 2 0.1,0.2 0.9,0.25\nIt asks for the reaction.",
            &["@at sheet.pdf 2 0.1,0.2 0.9,0.25\nIt asks for the reaction."],
            GOOD,
        ),
        (
            "@at 177a\nThat is a new line.",
            &["@at 177a\nThat is a new line."],
            GOOD,
        ),
        (
            "@write $\\delta = \\frac{P L^3}{3 E I}$\nIt should end like this.",
            &["@write $\\delta = \\frac{P L^3}{3 E I}$\nIt should end like this."],
            GOOD,
        ),
        (
            "@hint $R = \\frac{\\square}{\\square}\\, q L$\nWhich fraction?",
            &["Which fraction?"],
            BROKEN,
        ),
        ("@fill 1 $5$\n@right\nYes, five.", &["Yes, five."], BROKEN),
        (
            "@fill 2 $6$\n@wrong\nNot that one.",
            &["Not that one."],
            BROKEN,
        ),
        ("@none", &["@none"], GOOD),
        ("@none\n", &["@none"], GOOD),
        (
            "Let me look at your lab note.\n@open Lab - three-point bending",
            &["Let me look at your lab note."],
            BROKEN,
        ),
        (
            "Let me look at the sheet.\n@open TD3 sheet.pdf 2\n",
            &["Let me look at the sheet."],
            BROKEN,
        ),
        (
            "It is 17.6 millimetres, e.g. too much. Then stop.",
            &["It is 17.6 millimetres, e.g. too much.", "Then stop."],
            GOOD,
        ),
        (
            "Pourquoi ? Parce que « la pente est nulle ». Voilà !",
            &["Pourquoi ?", "Parce que « la pente est nulle ».", "Voilà !"],
            GOOD,
        ),
        ("One.\n\n@at 5\n\nTwo.", &["One.", "@at 5\nTwo."], GOOD),
        (
            "The size [[|M_0||the size of M nought]] counts.",
            &["The size [[|M_0||the size of M nought]] counts."],
            GOOD,
        ),
        (
            "Look at [[x[0]|x at zero]].",
            &["Look at [[x[0]|x at zero]]."],
            GOOD,
        ),
        (
            "No full stop at the end",
            &["No full stop at the end"],
            GOOD,
        ),
        ("It is there.\n@at 63", &["It is there."], BROKEN),
        (
            "It is there. @at 63\nNext.",
            &["It is there.", "@at 63\nNext."],
            BROKEN,
        ),
        (
            "Your line @at 63 is wrong.",
            &["Your line is wrong."],
            BROKEN,
        ),
        ("@at the slope\nHere.", &["Here."], BROKEN),
        (
            "@at 63 It is wrong here.",
            &["@at 63\nIt is wrong here."],
            BROKEN,
        ),
        ("@right Yes, exactly.", &["Yes, exactly."], BROKEN),
        ("@point 42\nHere.", &["Here."], BROKEN),
        ("@write \\frac{1}{2}\nHalf.", &["Half."], BROKEN),
        ("@write $\\frac{1}{2$\nHalf.", &["Half."], BROKEN),
        ("@hint $R = q L$\nNow?", &["Now?"], BROKEN),
        ("@fill $5$\nFive.", &["Five."], BROKEN),
        (
            r"It is $\frac{PL^3}{48EI}$ here.",
            &["It is this formula here."],
            BROKEN,
        ),
        ("It is [[L^3|L cubed", &["It is L cubed"], BROKEN),
        (
            "It is [[L^3 here.\nNext.",
            &["It is L 3 here.", "Next."],
            BROKEN,
        ),
        (
            r"It is [[\frac{1}{2}]] here.",
            &["It is this formula here."],
            BROKEN,
        ),
        ("It is [[L]] here.", &["It is L here."], BROKEN),
        (
            "It is [[L^3|L³]] here.",
            &["It is [[L^3|L cubed]] here."],
            BROKEN,
        ),
        (
            "It is [[$L^3$|L cubed]] here.",
            &["It is [[L^3|L cubed]] here."],
            BROKEN,
        ),
        (
            r"It is [[\frac{1}{2|a half]] here.",
            &["It is a half here."],
            BROKEN,
        ),
        ("So δ = 3 mm.", &["So delta equals 3 mm."], BROKEN),
        ("**Yes.** It is.", &["Yes.", "It is."], BROKEN),
        (
            "- First thing.\n- Second thing.",
            &["First thing.", "Second thing."],
            BROKEN,
        ),
        ("@none\nThat was not for me.", &["@none"], GOOD),
        ("Hm.\n@none", &["Hm."], BROKEN),
        (
            "I look.\n@open Lab\nThe lab says nine.",
            &["I look."],
            BROKEN,
        ),
        ("I look.\n@open sheet.pdf", &["I look."], BROKEN),
        ("I look.\n@open [[Lab]]", &["I look."], BROKEN),
        ("@at 5\n@at 7\nHere.", &["@at 7\nHere."], BROKEN),
        ("@right\n@wrong\nHm.", &["Hm."], BROKEN),
        (
            "It is there.\n@end\n```\nCorrection: again.\nIt is there.",
            &["It is there."],
            BROKEN,
        ),
        ("It is there.\n```\nIt is there.", &["It is there."], BROKEN),
        (
            "$EI$ s'appelle la rigidité.",
            &["EI s'appelle la rigidité."],
            BROKEN,
        ),
        ("", &[], GOOD),
    ];

    /// What is certain before the rest of the reply has come.
    const HALF_REPLIES: &[(&str, &[&str])] = &[
        ("@at 6", &[]),
        ("@at 63\nIt com", &[]),
        ("It is 17.", &[]),
        ("It is there. ", &["It is there."]),
        ("It is [[L^3|L cubed. Th", &[]),
        ("One. Two is [[x|e", &["One."]),
        ("@non", &[]),
        ("Yes, e.g. ", &[]),
    ];

    /// Made up in the way of real replies.
    const SAMPLES: &[&str] = &[
        "@at 31\nThe [[4|four]] is there because all four sides lose heat.\n",
        "@at 31\nThe [[4|four]] is there because all four sides lose heat.\nAt the top the note leaves the lid out on purpose.\n",
        "@at 18\nYour sign is the wrong way round.\n@write $Q = m c\\, (T_2 - T_1)$\nHeat going in counts as positive, so the final temperature comes first.\n",
        "@at 12 0.1,0.5 0.9,0.5\nThe wall is the thick line. It is about twelve centimetres.\n",
        "@at 7\nNo. That is wrong.\nSee Fig. 3, i.e. the lid.",
        "@at 5\nPourquoi ? Parce que [[\\dot Q|Q point]] est nul au milieu.\nC'est tout\u{202f}!\n",
        "Le flux vaut « zéro. Rien ne passe ! » d'après la note.\n@at 9\nRegarde l'écart de température.\n",
        "It doubles [[T^4|T to the fourth]][[A|A]], so it grows… Sixteen times!\n",
        "@at Heat pumps 7\nYour other note has it (eq. 4).\n@at 3\nThis one does not.\n",
        "@none\n",
        "I hear you.\r\n@at 2\r\nIt begins there.\r\n",
        "@at 177a\nThe size [[|q|_{max}|q max]] is new, approx. three times the old one.",
    ];

    fn read_in(pushes: impl IntoIterator<Item = impl AsRef<str>>) -> (Vec<Part>, usize) {
        let mut reply = Reply::new();
        let mut parts = Vec::new();
        for push in pushes {
            parts.extend(reply.push(push.as_ref()));
        }
        parts.extend(reply.finish());
        (parts, reply.broken())
    }

    fn read(text: &str) -> Vec<Part> {
        read_in([text]).0
    }

    fn read_one(text: &str) -> Sentence {
        match read(text).as_slice() {
            [Part::Sentence(sentence)] => sentence.clone(),
            parts => panic!("{text:?} is not one sentence: {parts:?}"),
        }
    }

    fn written(parts: &[Part]) -> Vec<String> {
        parts
            .iter()
            .map(|part| match part {
                Part::NotForMe => "@none".to_string(),
                Part::Sentence(sentence) => sentence.to_string(),
            })
            .collect()
    }

    fn all_replies() -> impl Iterator<Item = &'static str> {
        let whole = WHOLE_REPLIES.iter().map(|(reply, ..)| *reply);
        let half = HALF_REPLIES.iter().map(|(reply, _)| *reply);
        whole.chain(half).chain(SAMPLES.iter().copied())
    }

    #[track_caller]
    fn assert_safe_to_speak(reply: &str, parts: &[Part]) {
        for part in parts {
            let Part::Sentence(sentence) = part else {
                continue;
            };
            let spoken = sentence.spoken();
            assert!(
                !spoken.contains([
                    '@', '[', ']', '$', '\\', '{', '}', '*', '#', '`', '|', '^', '_'
                ]),
                "{reply:?} is spoken as {spoken:?}"
            );
        }
    }

    fn words(text: &str) -> Piece {
        Piece::Words(text.to_string())
    }

    fn formula(drawn: &str, spoken: &str) -> Piece {
        Piece::Formula {
            drawn: drawn.to_string(),
            spoken: spoken.to_string(),
        }
    }

    fn at(note: Option<&str>, line: &str, area: Option<[[f32; 2]; 2]>) -> At {
        At {
            note: note.map(str::to_string),
            line: line.parse().expect("a label"),
            area,
        }
    }

    #[test]
    fn a_whole_reply_is_read() {
        let sentence =
            read_one("@at 31\nThe [[4|four]] is there because all four sides lose heat.\n");
        assert_eq!(
            sentence,
            Sentence {
                at: Some(at(None, "31", None)),
                write: None,
                pieces: vec![
                    words("The "),
                    formula("4", "four"),
                    words(" is there because all four sides lose heat."),
                ],
            }
        );
        assert_eq!(
            sentence.spoken(),
            "The four is there because all four sides lose heat."
        );
    }

    #[test]
    fn the_cases_of_the_trial() {
        for (reply, sentences, form) in WHOLE_REPLIES {
            let (parts, broken) = read_in([reply]);
            assert_eq!(written(&parts), *sentences, "{reply:?}");
            assert_eq!(broken == 0, *form, "{reply:?} has {broken} breaks");
            assert_safe_to_speak(reply, &parts);
        }
        for (reply, sentences) in HALF_REPLIES {
            assert_eq!(written(&Reply::new().push(reply)), *sentences, "{reply:?}");
        }
        assert_eq!(WHOLE_REPLIES.len() + HALF_REPLIES.len(), 62);
    }

    #[test]
    fn every_split_gives_the_same() {
        let mut random = StdRng::seed_from_u64(23);
        for reply in all_replies() {
            let whole = read_in([reply]);
            let characters = reply.chars().map(String::from);
            assert_eq!(read_in(characters), whole, "{reply:?} letter by letter");
            for (index, _) in reply.char_indices() {
                let (first, second) = reply.split_at(index);
                assert_eq!(read_in([first, second]), whole, "{first:?} {second:?}");
            }
            for _ in 0..40 {
                let mut pushes = vec![String::new()];
                for character in reply.chars() {
                    if random.random_bool(0.2) {
                        pushes.push(String::new());
                    }
                    if let Some(push) = pushes.last_mut() {
                        push.push(character);
                    }
                }
                assert_eq!(read_in(&pushes), whole, "{pushes:?}");
            }
        }
    }

    #[test]
    fn a_reply_cut_short_or_damaged_is_safe_to_speak() {
        let mut random = StdRng::seed_from_u64(12);
        let damage: Vec<char> = "@[]$\\{}*#`|.!?» \n-1é".chars().collect();
        for reply in all_replies() {
            for (index, character) in reply.char_indices() {
                let (before, rest) = reply.split_at(index);
                assert_safe_to_speak(before, &read(before));

                let after = rest.strip_prefix(character).expect("the same character");
                let missing = format!("{before}{after}");
                assert_safe_to_speak(&missing, &read(&missing));

                let sign = damage[random.random_range(0..damage.len())];
                let added = format!("{before}{sign}{rest}");
                assert_safe_to_speak(&added, &read(&added));
            }
        }
    }

    #[test]
    fn the_first_sentence_does_not_wait_for_the_end() {
        let mut reply = Reply::new();
        assert_eq!(written(&reply.push("It doubles")), [""; 0]);
        assert_eq!(written(&reply.push(". Beca")), ["It doubles."]);
        assert_eq!(written(&reply.push("use")), [""; 0]);
        assert_eq!(written(&reply.finish()), ["Because"]);
    }

    #[test]
    fn sentences_are_not_cut_at() {
        for reply in [
            "Take a metal, e.g. steel.",
            "It stands in Fig. 3 of your note.",
            "It is 2.5 metres long.",
            "Il faut 0,5 mètre.",
            "Look at [[x.y|x dot y]] again.",
            "Look at [[x. y|x. Then y]] again.",
            "Prends un métal, p.ex. le cuivre.",
            "Il dit « Non. Jamais. » à la fin.",
        ] {
            assert_eq!(written(&read(reply)), [reply]);
        }
    }

    #[test]
    fn sentences_are_cut_at() {
        for (reply, sentences) in [
            ("No. That is wrong.", ["No.", "That is wrong."]),
            ("It is M. Then it falls.", ["It is M.", "Then it falls."]),
            (
                "Pourquoi ? Parce que oui.",
                ["Pourquoi ?", "Parce que oui."],
            ),
            (
                "Pourquoi\u{202f}? Parce que oui.",
                ["Pourquoi\u{202f}?", "Parce que oui."],
            ),
            ("No full stop\nHere it is", ["No full stop", "Here it is"]),
            ("It grows… Look.", ["It grows…", "Look."]),
            ("He says \"no.\" Look.", ["He says \"no.\"", "Look."]),
        ] {
            assert_eq!(written(&read(reply)), sentences, "{reply:?}");
        }
    }

    #[test]
    fn none_alone_is_not_for_me() {
        for reply in [
            "@none",
            "@none\n",
            "@none.",
            "@none\nI only heard counting.",
        ] {
            assert_eq!(read(reply), [Part::NotForMe], "{reply:?}");
        }
        assert_eq!(written(&read("It is zero.\n@none")), ["It is zero."]);
    }

    #[test]
    fn places() {
        let along = Some([[0.1, 0.5], [0.9, 0.5]]);
        for (mark, place) in [
            ("@at 42", at(None, "42", None)),
            ("@at Method 17", at(Some("Method"), "17", None)),
            ("@at TD 2 7", at(Some("TD 2"), "7", None)),
            ("@at sheet.pdf 2", at(Some("sheet.pdf"), "2", None)),
            ("@at 12 0.1,0.5 0.9,0.5", at(None, "12", along)),
            ("@at TD 2 12 0.1,0.5 0.9,0.5", at(Some("TD 2"), "12", along)),
        ] {
            let sentence = read_one(&format!("{mark}\nIt is there."));
            assert_eq!(sentence.at, Some(place), "{mark}");
        }
    }

    #[test]
    fn a_new_line_can_be_named() {
        let place = read_one("@at 177a\nThat one is new.").at;
        assert_eq!(place, Some(at(None, "177a", None)));
    }

    #[test]
    fn marks_go_with_the_next_sentence() {
        let reply = indoc! {"
            The first has no mark.
            @at 4
            @write $a = b$
            The second has two.
            The third has none.
            @at 9
        "};
        assert_eq!(
            written(&read(reply)),
            [
                "The first has no mark.",
                "@at 4\n@write $a = b$\nThe second has two.",
                "The third has none.",
            ]
        );
        assert_eq!(
            written(&read("It is this.\n@write $a = b$")),
            ["It is this."]
        );
    }

    #[test]
    fn a_reply_can_be_a_formula_alone() {
        assert_eq!(
            read_one("@at 4\n@write $a = b$"),
            Sentence {
                at: Some(at(None, "4", None)),
                write: Some("a = b".to_string()),
                pieces: Vec::new(),
            }
        );
    }

    #[test]
    fn unknown_marks_are_silent() {
        for mark in ["@hint $\\square$", "@open Lab", "@blah 4", "@ 42"] {
            let (parts, broken) = read_in([mark]);
            assert_eq!(parts, [], "{mark}");
            assert!(broken > 0, "{mark}");
        }
        assert_eq!(written(&read("@blah 4\nIt is zero.")), ["It is zero."]);
    }

    #[test]
    fn a_broken_form_is_never_spoken_as_marks() {
        for (reply, spoken) in [
            ("The [[L^3|L cubed is large.", "The L cubed is large."),
            ("The [[L]] is large.", "The L is large."),
            ("The $x$ is large.", "The x is large."),
            ("The $$x$$ is large.", "The x is large."),
            ("The $x is large.", "The x is large."),
            ("The **slope** is large.", "The slope is large."),
            ("The `slope` is large.", "The slope is large."),
            ("- The slope is large.", "The slope is large."),
            ("1. The slope is large.", "The slope is large."),
            ("## The slope", "The slope"),
            ("@at 42 The slope", "The slope"),
            ("@write $a$ The slope is large.", "The slope is large."),
            ("@right @at 42\nThe slope is large.", "The slope is large."),
            ("The slope @at 42 is large.", "The slope is large."),
            (
                "The slope @write $\\frac{a}{b}$ is large.",
                "The slope is large.",
            ),
            ("The slope is large @hint $a", "The slope is large"),
            (
                "The slope is large @at 12 0.1,0.5 0.9,0.5.",
                "The slope is large 0.9,0.5.",
            ),
            (
                "The \\frac{\\sqrt{a}}{b} is large.",
                "The this formula is large.",
            ),
            ("The [[\\delta]] is large.", "The this formula is large."),
            ("The [[a|]] is large.", "The this formula is large."),
            ("The [[a|$b$ @at 4]] is large.", "The b at 4 is large."),
            ("The L² is −3 / 4.", "The L squared is minus 3 over 4."),
            ("The slope is -3 at x₀.", "The slope is minus 3 at x 0."),
            ("[The slope] {is} |large|.", "The slope is large."),
        ] {
            let sentence = read_one(reply);
            assert_eq!(sentence.spoken(), spoken, "{reply:?}");
            assert_safe_to_speak(reply, &[Part::Sentence(sentence)]);
        }
    }

    #[test]
    fn heard_stops_after_a_whole_word() {
        let sentence = read_one("@at 4\nThe [[L^3|L cubed]] is 17.6 for l'été, nothing more.");
        let spoken = sentence.spoken();
        assert_eq!(spoken, "The L cubed is 17.6 for l'été, nothing more.");
        let heard = |until: &str| {
            let end = spoken.find(until).expect(until) + until.len();
            sentence.heard(end).to_string()
        };
        assert_eq!(heard("The"), "@at 4\nThe");
        assert_eq!(heard("The L cu"), "@at 4\nThe");
        assert_eq!(heard("The L cubed"), "@at 4\nThe [[L^3|L cubed]]");
        assert_eq!(heard("cubed i"), "@at 4\nThe [[L^3|L cubed]]");
        assert_eq!(heard("17"), "@at 4\nThe [[L^3|L cubed]] is");
        assert_eq!(heard("fo"), "@at 4\nThe [[L^3|L cubed]] is 17.6");
        assert_eq!(
            heard("l'été"),
            "@at 4\nThe [[L^3|L cubed]] is 17.6 for l'été"
        );
        assert_eq!(sentence.heard(0), Sentence::default());
        assert_eq!(sentence.heard(spoken.len()), sentence);
        assert_eq!(sentence.heard(usize::MAX), sentence);
        for end in 0..=spoken.len() {
            let heard = sentence.heard(end).spoken();
            assert!(spoken.starts_with(&heard) && heard.len() <= end, "{end}");
        }
        let sentence_with_write = read_one("@write $a = bc$\nThe slope falls slowly.");
        let heard_end = sentence_with_write.spoken().find("fa").expect("falls") + "fa".len();
        assert_eq!(
            sentence_with_write.heard(heard_end),
            Sentence {
                at: None,
                write: Some("a = bc".to_string()),
                pieces: vec![words("The slope")],
            }
        );
    }

    #[test]
    fn written_out_and_read_again() {
        let whole = WHOLE_REPLIES.iter().map(|(reply, ..)| *reply);
        for reply in whole.chain(SAMPLES.iter().copied()) {
            for part in read(reply) {
                if let Part::Sentence(sentence) = part {
                    assert_eq!(read_one(&sentence.to_string()), sentence, "{reply:?}");
                }
            }
        }
    }
}
