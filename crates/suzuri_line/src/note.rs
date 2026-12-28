//! A note in the pieces that it can be found by: a paragraph with the formulas that belong to it,
//! an item of a list, a row of a table. A piece keeps its Markdown, so that it can be drawn as it
//! stands on its own page.

use std::{borrow::Cow, collections::BTreeMap, ops::Range, path::Path, sync::Arc};

use markdown_live_preview::{answers_in_source, folded_in_source};

use crate::{
    signs::{Formula, Reading},
    words::{decimals_of, is_asking, plain_text, root_key, words_of},
};

/// Where a word stands: in a piece, in a heading, or in the name of the note or its folders.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    Piece(u32),
    Heading(u32),
    Name,
    Folder,
}

#[derive(Debug)]
pub struct Piece {
    /// In the text of the note.
    pub range: Range<usize>,
    /// The heading it stands under.
    pub heading: Option<u32>,
    /// Whether it asks something, as an exercise does.
    pub asks: bool,
}

#[derive(Debug)]
pub struct Heading {
    pub range: Range<usize>,
    /// Without its marks.
    pub title: Range<usize>,
    /// The one it is under.
    pub parent: Option<u32>,
    level: usize,
}

pub struct Note {
    pub path: Arc<Path>,
    /// The name without its ending.
    pub name: String,
    /// The folders it is in, from the one that is open.
    pub folder: String,
    pub text: Arc<str>,
    /// The hints and answers in it that are folded. No piece and no word of them is here.
    pub kept: Vec<Range<usize>>,
    pub pieces: Vec<Piece>,
    pub headings: Vec<Heading>,
    /// With the piece each belongs to.
    pub formulas: Vec<(u32, Formula)>,
    /// In the order of the alphabet.
    words: Vec<(Box<str>, Box<[Place]>)>,
    /// The same by their roots, each with its places in `words`.
    roots: Vec<(Box<str>, u32)>,
    /// The numbers of a single digit in the formulas, each with its piece. Every formula has some,
    /// so that they are no words.
    digits: Vec<(char, u32)>,
    /// Only what may be seen of it now is here, see [`Note::uncovered_headings`].
    pub is_in_part: bool,
}

/// More of one paragraph than anybody reads in a list.
const LONGEST_PIECE: usize = 4000;

pub fn headings(text: &str) -> Vec<Heading> {
    Reader::read(text, &[]).headings
}

pub fn is_hidden<'a>(
    hidden: impl IntoIterator<Item = &'a Range<usize>>,
    range: &Range<usize>,
) -> bool {
    hidden
        .into_iter()
        .any(|body| body.start < range.end && range.start < body.end)
}

/// What is in one of `these` and in one of `those`.
pub fn in_both(these: &[Range<usize>], those: &[Range<usize>]) -> Vec<Range<usize>> {
    let both = these.iter().flat_map(|this| {
        those
            .iter()
            .map(|that| this.start.max(that.start)..this.end.min(that.end))
    });
    both.filter(|both| !both.is_empty()).collect()
}

impl Note {
    /// `folder` is where the note is in the folder that is open.
    pub fn read(path: Arc<Path>, folder: String, text: Arc<str>) -> Self {
        let folded = folded_in_source(&text);
        Self::read_folded(path, folder, text, &folded)
    }

    /// The note while its page keeps the ranges of `folded` closed.
    pub fn read_folded(
        path: Arc<Path>,
        folder: String,
        text: Arc<str>,
        folded: &[Range<usize>],
    ) -> Self {
        let kept = in_both(folded, &answers_in_source(&text));
        let name = path
            .file_stem()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let Reader {
            pieces, headings, ..
        } = Reader::read(&text, &kept);

        let mut words = BTreeMap::<String, Vec<Place>>::new();
        let mut put = |text: &str, place: Place| {
            let own = words_of(text).into_iter().map(|(_, word)| word);
            for word in own.chain(decimals_of(text)) {
                let places = words.entry(word).or_default();
                if places.last() != Some(&place) {
                    places.push(place);
                }
            }
        };
        let mut formulas = Vec::new();
        let mut digits = Vec::new();
        for (index, piece) in pieces.iter().enumerate() {
            let source = text.get(piece.range.clone()).unwrap_or_default();
            for part in parts(source) {
                match part {
                    Part::Text(text) => put(text, Place::Piece(index as u32)),
                    Part::Formula(latex) => {
                        let formula = Formula::read(latex, Reading::Note);
                        if !formula.is_nothing() {
                            formulas.push((index as u32, formula));
                        }
                        for words in words_in_formula(latex) {
                            put(&words, Place::Piece(index as u32));
                        }
                        for number in numbers_in_formula(latex) {
                            let mut letters = number.chars();
                            match (letters.next(), letters.next()) {
                                (Some(digit), None) => digits.push((digit, index as u32)),
                                _ => put(&number, Place::Piece(index as u32)),
                            }
                        }
                    }
                }
            }
        }
        for (index, heading) in headings.iter().enumerate() {
            let title = text.get(heading.title.clone()).unwrap_or_default();
            put(title, Place::Heading(index as u32));
        }
        put(&name, Place::Name);
        put(&folder, Place::Folder);

        let words = words
            .into_iter()
            .map(|(word, mut places)| {
                places.sort_unstable();
                places.dedup();
                (word.into_boxed_str(), places.into_boxed_slice())
            })
            .collect::<Vec<_>>();
        let mut roots = words
            .iter()
            .enumerate()
            .map(|(index, (word, _))| (root_key(word).into_boxed_str(), index as u32))
            .collect::<Vec<_>>();
        roots.sort_unstable();
        digits.sort_unstable();
        digits.dedup();
        Self {
            path,
            name,
            folder,
            text,
            kept,
            pieces,
            headings,
            formulas,
            words,
            roots,
            digits,
            is_in_part: false,
        }
    }

    /// The note as if it had only the headings that no range of `covered` reaches into: its name
    /// and those headings, at their places, and not a byte of what stands under them.
    pub fn uncovered_headings(
        path: Arc<Path>,
        folder: String,
        text: &str,
        covered: &[Range<usize>],
    ) -> Self {
        let mut left = text
            .bytes()
            .map(|byte| if byte == b'\n' { b'\n' } else { b' ' })
            .collect::<Vec<_>>();
        for heading in headings(text) {
            let range = heading.range;
            if !is_hidden(covered, &range)
                && let Some(into) = left.get_mut(range.clone())
                && let Some(from) = text.as_bytes().get(range)
            {
                into.copy_from_slice(from);
            }
        }
        let text = String::from_utf8_lossy(&left).into_owned();
        Self {
            is_in_part: true,
            ..Self::read(path, folder, text.into())
        }
    }

    pub fn source(&self, piece: u32) -> &str {
        self.pieces
            .get(piece as usize)
            .and_then(|piece| self.text.get(piece.range.clone()))
            .unwrap_or_default()
            .trim_end()
    }

    pub fn title(&self, heading: u32) -> &str {
        self.headings
            .get(heading as usize)
            .and_then(|heading| self.text.get(heading.title.clone()))
            .unwrap_or_default()
    }

    /// The heading and all that it is under, the nearest first.
    pub fn headings_over(&self, piece: u32) -> impl Iterator<Item = u32> {
        let heading = self
            .pieces
            .get(piece as usize)
            .and_then(|piece| piece.heading);
        self.and_parents(heading)
    }

    pub fn and_parents(&self, heading: Option<u32>) -> impl Iterator<Item = u32> {
        std::iter::successors(heading, |heading| {
            self.headings.get(*heading as usize)?.parent
        })
    }

    /// Where a word stands that is written whole, with any ending.
    pub fn places_of(&self, root: &str) -> impl Iterator<Item = Place> {
        let start = self.roots.partition_point(|(known, _)| &**known < root);
        self.roots
            .iter()
            .skip(start)
            .take_while(move |(known, _)| **known == *root)
            .filter_map(|(_, word)| self.words.get(*word as usize))
            .flat_map(|(_, places)| places.iter().copied())
    }

    /// Where the words stand that begin like this.
    pub fn places_beginning(&self, start: &str) -> impl Iterator<Item = Place> {
        let first = self.words.partition_point(|(known, _)| &**known < start);
        self.words
            .iter()
            .skip(first)
            .take_while(move |(known, _)| known.starts_with(start))
            .flat_map(|(_, places)| places.iter().copied())
    }

    /// The pieces with a formula that has this digit as a number.
    pub fn places_of_digit(&self, digit: char) -> impl Iterator<Item = Place> {
        let digits = self.digits.iter();
        digits
            .filter(move |(known, _)| *known == digit)
            .map(|(_, piece)| Place::Piece(*piece))
    }

    pub fn words(&self) -> impl Iterator<Item = &str> {
        self.words.iter().map(|(word, _)| &**word)
    }

    #[cfg(test)]
    pub fn bytes(&self) -> usize {
        let words = self
            .words
            .iter()
            .map(|(word, places)| word.len() + size_of_val(&**places));
        let roots = self.roots.iter().map(|(root, _)| root.len());
        let formulas = self.formulas.iter().map(|(_, formula)| formula.bytes() + 4);
        size_of::<Self>()
            + self.text.len()
            + size_of_val(&*self.kept)
            + size_of_val(&*self.pieces)
            + size_of_val(&*self.headings)
            + size_of_val(&*self.words)
            + size_of_val(&*self.roots)
            + size_of_val(&*self.digits)
            + words.sum::<usize>()
            + roots.sum::<usize>()
            + formulas.sum::<usize>()
    }
}

#[derive(Debug, PartialEq)]
pub enum Part<'a> {
    Text(&'a str),
    Formula(&'a str),
}

/// The words of some Markdown, and its formulas without their marks. Links give their words, and
/// not where they lead.
pub fn parts(source: &str) -> Vec<Part<'_>> {
    let mut parts = Vec::new();
    let mut rest = source;
    let mut offset = 0;
    while let Some(found) = rest.get(offset..).and_then(|rest| rest.find('$')) {
        let start = offset + found;
        if rest.as_bytes().get(start.wrapping_sub(1)) == Some(&b'\\') {
            offset = start + 1;
            continue;
        }
        let mark = if rest[start..].starts_with("$$") {
            "$$"
        } else {
            "$"
        };
        let inner = start + mark.len();
        let end = rest[inner..].find(mark).map(|end| inner + end);
        // A price is no formula: `$` stands right at the first and the last sign of one.
        let is_formula = end.filter(|end| {
            let source = &rest[inner..*end];
            mark == "$$"
                || !source.is_empty()
                    && !source.starts_with(char::is_whitespace)
                    && !source.ends_with(char::is_whitespace)
                    && !source.contains("\n\n")
        });
        let Some(end) = is_formula else {
            offset = inner;
            continue;
        };
        if start > 0 {
            parts.push(Part::Text(&rest[..start]));
        }
        parts.push(Part::Formula(&rest[inner..end]));
        rest = &rest[end + mark.len()..];
        offset = 0;
    }
    if !rest.is_empty() {
        parts.push(Part::Text(rest));
    }
    parts
}

/// What stands in `\text{…}`, and the units and names in upright letters.
fn words_in_formula(latex: &str) -> Vec<Cow<'_, str>> {
    let inner = |command: &'static str| {
        let groups = latex.split(command).skip(1);
        groups.filter_map(|rest| rest.get(..rest.find('}')?))
    };
    let mut words = inner("\\text{").map(Cow::Borrowed).collect::<Vec<_>>();
    for command in ["\\mathrm{", "\\operatorname{", "\\textrm{"] {
        for group in inner(command) {
            // A single letter is a sign, and a digit in it a power.
            let mut is_command = false;
            let own = group.split_inclusive(|letter: char| !letter.is_alphabetic());
            let own = own.filter_map(|word| {
                let is_name = std::mem::replace(&mut is_command, word.ends_with('\\'));
                let word = word.trim_end_matches(|letter: char| !letter.is_alphabetic());
                (!is_name).then_some(word)
            });
            let own = own.filter(|word| word.chars().count() > 1);
            words.extend(own.map(Cow::Borrowed));
        }
    }
    words
}

/// The numbers that a formula says, without those of an index or a power: of `9{,}3` the whole
/// with a point, and the digits on both sides of its mark.
pub fn numbers_in_formula(latex: &str) -> Vec<String> {
    let mut numbers = Vec::new();
    let mut rest = latex;
    while let Some(next) = rest.chars().next() {
        if next == '\\' {
            rest = after_command(rest);
        } else if next == '%' {
            rest = rest.split_once('\n').map_or("", |(_, after)| after);
        } else if matches!(next, '^' | '_') {
            rest = after_argument(&rest[1..]);
        } else if next.is_ascii_digit() {
            rest = number(rest, &mut numbers);
        } else {
            rest = &rest[next.len_utf8()..];
        }
    }
    numbers
}

/// Reads the number at the start of `latex` and gives what comes after it.
fn number<'a>(latex: &'a str, numbers: &mut Vec<String>) -> &'a str {
    let digits = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
    let mut parts = 1;
    let (first, mut rest) = latex.split_at(digits(latex));
    let mut whole = first.to_string();
    numbers.push(whole.clone());
    // `10\,000` is one number.
    while whole.len() <= 3 * parts
        && let Some(next) = ["\\,", "\\ ", "~", "{,}", " "]
            .iter()
            .find_map(|gap| rest.strip_prefix(gap))
        && digits(next) == 3
        // One with three decimals, where the comma is the mark.
        && !rest.starts_with("{,}")
    {
        let (more, after) = next.split_at(3);
        whole += more;
        numbers.push(more.to_string());
        parts += 1;
        rest = after;
    }
    let decimals = ["{,}", "{.}", ".", ","]
        .iter()
        .find_map(|mark| rest.strip_prefix(mark))
        .filter(|next| digits(next) > 0);
    if let Some(next) = decimals {
        let (more, after) = next.split_at(digits(next));
        numbers.push(more.to_string());
        if parts > 1 {
            numbers.push(whole.clone());
        }
        whole = format!("{whole}.{more}");
        parts += 1;
        rest = after;
    }
    if parts > 1 {
        numbers.push(whole);
    }
    rest
}

/// After the command at the start of `latex`, and after what it has in braces if that is no part of
/// the formula.
fn after_command(latex: &str) -> &str {
    let name = latex.get(1..).unwrap_or_default();
    let letters = name
        .find(|letter: char| !letter.is_ascii_alphabetic())
        .unwrap_or(name.len());
    let (name, rest) = name.split_at(letters);
    match name {
        "" => {
            let after = rest.chars().next().map_or(0, char::len_utf8);
            let after = &rest[after..];
            // Room between two rows, as in `\\\\[4pt]`.
            let room = after.strip_prefix('[').filter(|_| rest.starts_with('\\'));
            room.and_then(|room| room.split_once(']'))
                .filter(|(room, _)| room.ends_with(['t', 'm', 'x']))
                .map_or(after, |(_, after)| after)
        }
        // The words of a formula are read as words.
        "text" | "textrm" | "textbf" | "textit" | "mathrm" | "operatorname" | "tag" | "label"
        | "ref" | "begin" | "end" | "color" | "textcolor" | "hspace" | "vspace" | "class"
        | "htmlClass" => after_group(rest.trim_start_matches('*')),
        _ => rest,
    }
}

/// After what hangs on a sign: a group, a command or a single sign.
fn after_argument(latex: &str) -> &str {
    let latex = latex.trim_start();
    match latex.chars().next() {
        Some('{') => after_group(latex),
        Some('\\') => after_command(latex),
        Some(sign) => &latex[sign.len_utf8()..],
        None => latex,
    }
}

fn after_group(latex: &str) -> &str {
    let group = latex.trim_start();
    if !group.starts_with('{') {
        return latex;
    }
    let mut depth = 0usize;
    let mut is_escaped = false;
    for (at, letter) in group.char_indices() {
        match letter {
            _ if is_escaped => is_escaped = false,
            '\\' => is_escaped = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return &group[at + 1..];
                }
            }
            _ => {}
        }
    }
    ""
}

struct Reader<'a> {
    text: &'a str,
    kept: &'a [Range<usize>],
    pieces: Vec<Piece>,
    headings: Vec<Heading>,
    /// Whether a formula on lines of its own, or the rest of the sentence after it, still belongs
    /// to the last piece.
    is_open: bool,
}

struct Line<'a> {
    start: usize,
    text: &'a str,
}

impl Line<'_> {
    fn end(&self) -> usize {
        self.start + self.text.len()
    }

    /// Whether it is the title of a callout.
    fn is_title(&self) -> bool {
        let text = self.text.trim_start_matches(['>', ' ']);
        text.starts_with("[!")
    }
}

impl<'a> Reader<'a> {
    fn read(text: &'a str, kept: &'a [Range<usize>]) -> Self {
        let mut reader = Self {
            text,
            kept,
            pieces: Vec::new(),
            headings: Vec::new(),
            is_open: false,
        };
        reader.read_lines();
        reader
    }

    fn read_lines(&mut self) {
        let body = suzuri_note_text::without_properties(self.text);
        let mut start = self.text.len() - body.len();
        let mut lines = Vec::new();
        for line in body.split_inclusive('\n') {
            lines.push(Line {
                start,
                text: line.trim_end_matches(['\n', '\r']),
            });
            start += line.len();
        }
        let mut lines = lines.as_slice();
        while let Some((line, rest)) = lines.split_first() {
            let trimmed = line.text.trim();
            if trimmed.is_empty() {
                lines = rest;
                continue;
            }
            if let Some(end) = hidden_until(trimmed) {
                let count = rest
                    .iter()
                    .position(|line| line.text.contains(end))
                    .map_or(lines.len(), |position| position + 2);
                lines = &lines[count..];
                self.is_open = false;
                continue;
            }
            if let Some(level) = heading_level(line.text) {
                self.heading(line, level);
                lines = rest;
                continue;
            }
            let count = self.block(lines);
            lines = &lines[count.max(1).min(lines.len())..];
        }
    }

    fn heading(&mut self, line: &Line, level: usize) {
        self.is_open = false;
        let title = line.text.trim_start_matches(['#', ' ']);
        let start = line.end() - title.len();
        let title = title.trim_end_matches(['#', ' ']);
        if title.is_empty() {
            return;
        }
        let parent = self
            .headings
            .iter()
            .rposition(|heading| heading.level < level)
            .map(|parent| parent as u32);
        self.headings.push(Heading {
            range: line.start..line.end(),
            title: start..start + title.len(),
            parent,
            level,
        });
    }

    /// Reads one block and gives how many lines it has.
    fn block(&mut self, lines: &[Line]) -> usize {
        let first = &lines[0];
        let trimmed = first.text.trim_start();
        if let Some(fence) = ["```", "~~~"]
            .into_iter()
            .find(|fence| trimmed.starts_with(fence))
        {
            let end = lines
                .iter()
                .skip(1)
                .position(|line| line.text.trim_start().starts_with(fence));
            let count = end.map_or(lines.len(), |end| end + 2);
            self.is_open = false;
            self.piece(&lines[..count], false);
            return count;
        }
        if let Some(formula) = trimmed.strip_prefix("$$") {
            let is_closed = formula.contains("$$");
            let end = lines
                .iter()
                .skip(1)
                .position(|line| line.text.contains("$$"));
            let count = if is_closed {
                1
            } else {
                end.map_or(lines.len(), |end| end + 2)
            };
            if self.is_open
                && let Some(piece) = self.pieces.last_mut()
                && let Some(last) = lines.get(count - 1)
                && last.end() - piece.range.start < LONGEST_PIECE
            {
                piece.range.end = last.end();
            } else {
                self.piece(&lines[..count], false);
                self.is_open = true;
            }
            return count;
        }
        if trimmed.starts_with('>') {
            let count = lines
                .iter()
                .take_while(|line| line.text.trim_start().starts_with('>'))
                .count();
            self.is_open = false;
            let is_question = trimmed
                .trim_start_matches(['>', ' '])
                .to_lowercase()
                .starts_with("[!question]");
            self.quote(&lines[..count], is_question);
            return count;
        }
        if trimmed.starts_with('|') {
            let count = lines
                .iter()
                .take_while(|line| line.text.trim_start().starts_with('|'))
                .count();
            self.is_open = false;
            for line in &lines[..count] {
                if line.text.contains(char::is_alphanumeric) {
                    self.piece(std::slice::from_ref(line), false);
                }
            }
            return count;
        }
        let is_item = is_list_item(trimmed);
        let count = 1 + lines[1..]
            .iter()
            .take_while(|line| {
                let text = line.text.trim_start();
                !text.is_empty()
                    && !is_list_item(text)
                    && heading_level(line.text).is_none()
                    && !["$$", ">", "|", "```", "~~~"]
                        .iter()
                        .any(|start| text.starts_with(start))
            })
            .count();
        let lines = &lines[..count];
        // "is a martingale" after its formula goes on with the sentence before that.
        let goes_on = self.is_open
            && !is_item
            && trimmed.starts_with(char::is_lowercase)
            && self.pieces.last().is_some_and(|piece| {
                self.text
                    .get(piece.range.clone())
                    .is_some_and(|source| source.trim_end().ends_with("$$"))
            });
        if goes_on
            && let Some(piece) = self.pieces.last_mut()
            && let Some(last) = lines.last()
            && last.end() - piece.range.start < LONGEST_PIECE
        {
            piece.range.end = last.end();
            return count;
        }
        let is_picture = trimmed.starts_with("![") && trimmed.ends_with([')', ']']) && count == 1;
        let is_rule = !trimmed.contains(char::is_alphanumeric) && !trimmed.contains('$');
        self.is_open = !is_picture && !is_rule;
        if self.is_open {
            self.piece(lines, false);
        }
        count
    }

    /// The paragraphs of a quote or a callout, each a piece with its marks. The title of a callout
    /// inside it ends one too.
    fn quote(&mut self, lines: &[Line], is_question: bool) {
        let paragraphs = lines.split(|line| {
            line.text
                .trim_start_matches(['>', ' '])
                .trim_end()
                .is_empty()
        });
        for lines in paragraphs.flat_map(|lines| lines.chunk_by(|_, next| !next.is_title())) {
            let skipped = lines
                .first()
                .filter(|line| line.is_title())
                .filter(|_| lines.len() > 1)
                .map_or(0, |_| 1);
            let is_whole = lines.iter().any(|line| line.text.contains("$$"));
            if let Some(lines) = lines.get(skipped..).filter(|lines| !lines.is_empty()) {
                if is_whole
                    && !is_hidden(self.kept, &(lines[0].start..lines[lines.len() - 1].end()))
                    && lines[0]
                        .text
                        .trim_start_matches(['>', ' '])
                        .starts_with("$$")
                {
                    let end = lines[lines.len() - 1].end();
                    if let Some(piece) = self
                        .pieces
                        .last_mut()
                        .filter(|piece| end - piece.range.start < LONGEST_PIECE)
                        .filter(|piece| {
                            self.text
                                .get(piece.range.end..lines[0].start)
                                .is_some_and(|between| {
                                    between.trim_matches(['>', ' ', '\n', '\r']).is_empty()
                                })
                        })
                    {
                        piece.range.end = end;
                        continue;
                    }
                }
                self.piece(lines, is_question);
            }
        }
    }

    fn piece(&mut self, lines: &[Line], is_question: bool) {
        let (Some(first), Some(last)) = (lines.first(), lines.last()) else {
            return;
        };
        let start = first.end() - first.text.trim_start().len();
        let mut end = last.end();
        if end - start > LONGEST_PIECE {
            end = lines
                .iter()
                .map(Line::end)
                .take_while(|end| end - start <= LONGEST_PIECE)
                .last()
                .unwrap_or_else(|| self.text.floor_char_boundary(start + LONGEST_PIECE));
        }
        if is_hidden(self.kept, &(start..end)) {
            return;
        }
        let asks = is_question || self.text.get(start..end).is_some_and(asks_something);
        self.pieces.push(Piece {
            range: start..end,
            heading: self.headings.len().checked_sub(1).map(|last| last as u32),
            asks,
        });
    }
}

/// The mark that ends what a reader does not see.
fn hidden_until(line: &str) -> Option<&'static str> {
    if line.starts_with("<!--") && !line.contains("-->") {
        Some("-->")
    } else if line.starts_with("%%") && !line[2..].contains("%%") {
        Some("%%")
    } else {
        None
    }
}

fn heading_level(line: &str) -> Option<usize> {
    let level = line.bytes().take_while(|byte| *byte == b'#').count();
    ((1..=6).contains(&level) && line[level..].starts_with([' ', '\t'])).then_some(level)
}

fn is_list_item(line: &str) -> bool {
    if let Some(rest) = line.strip_prefix(['-', '*', '+']) {
        return rest.starts_with(' ');
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    digits > 0
        && line
            .get(digits..)
            .and_then(|rest| rest.strip_prefix(['.', ')']))
            .is_some_and(|rest| rest.starts_with(' '))
}

/// `**a.** Show that …`, `3) Calculer …`, `Is the flow turbulent?`
pub fn asks_something(source: &str) -> bool {
    let words = parts(source)
        .into_iter()
        .map_while(|part| match part {
            Part::Text(text) => Some(text),
            Part::Formula(_) => None,
        })
        .next()
        .map(words_of)
        .unwrap_or_default();
    let first = words
        .iter()
        .take(3)
        .find(|(_, word)| word.chars().count() > 1 && !word.starts_with(|c: char| c.is_numeric()));
    let has_question_mark = source.trim_end().ends_with('?');
    has_question_mark || first.is_some_and(|(_, word)| is_asking(word))
}

/// Headings that every exercise has, which say nothing of where a thing comes from.
pub fn is_common_heading(title: &str) -> bool {
    const COMMON: [&str; 16] = [
        "problem statement",
        "statement",
        "problem",
        "question",
        "questions",
        "approach",
        "solution",
        "answer",
        "definitions",
        "enonce",
        "corrige",
        "reponse",
        "donnees",
        "given",
        "notes",
        "exercise",
    ];
    let title = plain_text(title);
    let title = title.trim_start_matches(|c: char| c.is_numeric() || c == ' ');
    COMMON.contains(&title)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Note {
        let path = Arc::from(Path::new("/course/Heat/Exercise 3.md"));
        Note::read(path, "Heat".into(), text.into())
    }

    fn sources(note: &Note) -> Vec<&str> {
        (0..note.pieces.len())
            .map(|piece| note.source(piece as u32))
            .collect()
    }

    #[test]
    fn test_a_formula_belongs_to_the_sentence_around_it() {
        let note = read(
            "---\ntags: heat\n---\n# Wall\n\nThe flux is\n\n$$\nq = -k T'\n$$\n\nwhich is constant.\n\n\
             Another thought.\n\n## Two layers\n\n**a.** Show that it is half.\n- one\n- two\n  more\n",
        );
        assert_eq!(
            sources(&note),
            [
                "The flux is\n\n$$\nq = -k T'\n$$\n\nwhich is constant.",
                "Another thought.",
                "**a.** Show that it is half.",
                "- one",
                "- two\n  more",
            ]
        );
        assert_eq!(note.title(1), "Two layers");
        assert_eq!(note.headings_over(2).collect::<Vec<_>>(), [1, 0]);
        let asks = note.pieces.iter().map(|piece| piece.asks);
        assert_eq!(asks.collect::<Vec<_>>(), [false, false, true, false, false]);
        assert_eq!(note.formulas.len(), 1);
    }

    #[test]
    fn test_callouts_tables_and_what_is_hidden() {
        let note = read(
            "> [!question] Exercise 3\n> How warm is the wall?\n>\n> $$\n> q = k T\n> $$\n\n\
             | Wall | Depth |\n|---|---|\n| brick | 0.2 |\n\n<!-- not\nshown -->\n\n![[wall.svg]]\n\n---\n\n\
             ```\ncode = 1\n```\n",
        );
        assert_eq!(
            sources(&note),
            [
                "> How warm is the wall?\n>\n> $$\n> q = k T\n> $$",
                "| Wall | Depth |",
                "| brick | 0.2 |",
                "```\ncode = 1\n```",
            ]
        );
        assert!(note.pieces[0].asks);
    }

    #[test]
    fn test_words_have_their_places() {
        let note = read("# Walls\n\nThe costs are $5 and $6, and $x$ is a wall.\n");
        let places = |root: &str| note.places_of(root).collect::<Vec<_>>();
        assert_eq!(places("wall"), [Place::Piece(0), Place::Heading(0)]);
        assert_eq!(places("heat"), [Place::Folder]);
        assert_eq!(places("exercis"), [Place::Name]);
        assert_eq!(places("5"), [Place::Piece(0)]);
        assert_eq!(
            note.places_beginning("cos").collect::<Vec<_>>(),
            [Place::Piece(0)]
        );
        assert_eq!(note.formulas.len(), 1);
    }

    #[test]
    fn test_the_numbers_a_formula_says() {
        for (latex, numbers) in [
            (r"\frac{7 q L^4}{216\,E I}", &["7", "216"][..]),
            (r"x_{12} + y^{10} + z_3 = 4", &["4"]),
            (r"9{,}31\ \text{mm of 6}", &["9", "31", "9.31"]),
            (r"10\,000 + 5.2", &["10", "000", "10000", "5", "2", "5.2"]),
            (r"a = 1 \\[4pt] b = 2 \tag{8}", &["1", "2"]),
            (r"10^\alpha 3 \{5\}", &["10", "3", "5"]),
            (r"2^", &["2"]),
        ] {
            assert_eq!(numbers_in_formula(latex), numbers, "{latex}");
        }
        let words = |latex| words_in_formula(latex);
        assert_eq!(words(r"5\ \mathrm{kN\,m^2} + \mathrm{d}x"), ["kN"]);
        assert_eq!(words(r"\text{if } a, \mathrm{Re}"), ["if ", "Re"]);
    }

    #[test]
    fn test_no_note_is_too_strange_to_read() {
        for text in [
            "",
            "\n\n",
            "---\n",
            "$$",
            "$$\n",
            ">",
            "> [!question]",
            "#",
            "# ",
            "```",
            "|",
            "%%",
            "<!--",
            "é$",
            "$é$$",
            "- ",
            "\r\n# a\r\n\r\nb\r\n",
        ] {
            read(text);
        }
        read(&format!("${}$", "{(\\frac^_".repeat(3000)));
        read(&"é".repeat(9000));
        read(&"> x\n".repeat(3000));
    }
}
