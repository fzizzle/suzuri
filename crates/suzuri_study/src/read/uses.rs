//! What a line of the note leans on: the list `uses` of the second file, with both ends of each
//! pointer found in the note. An end that is not found, or stands there more or less often than
//! the file says, takes its pointer with it.

#[cfg(test)]
mod tests;

use std::ops::Range;

use serde::Deserialize;

use super::{
    Formula, RowAt,
    tex::{self, TexRow},
};

/// One thing that a line leans on.
#[derive(Clone, Debug, PartialEq)]
pub struct Lean {
    pub line: Place,
    /// The words of the line that point to it, wherever they stand in it.
    pub cited: Vec<Range<usize>>,
    /// The names of the pieces of the row that it belongs to, without the `@`.
    pub pieces: Vec<String>,
    pub from: Place,
    pub shown: Shown,
    /// The number of the formula, without its brackets.
    pub number: Option<String>,
    /// What it is called; may hold `$…$`. A formula without a name has the heading above it.
    pub name: Option<String>,
    /// Where the part of the note begins that the line is in, at its heading, when the thing is a
    /// formula of a part before it.
    pub handed: Option<usize>,
}

impl Lean {
    /// What the thing is called where it is shown: its number and its name.
    pub fn called(&self) -> String {
        let number = self.number.as_ref().map(|number| format!("({number})"));
        let parts = number.into_iter().chain(self.name.clone());
        parts.collect::<Vec<_>>().join(" · ")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    /// A formula in `$$`: a place in [`Study::formulas`](super::Study::formulas).
    Formula(usize),
    /// A row of a formula that has several.
    Row(RowAt),
    /// A paragraph, a list item or a heading.
    Text(Range<usize>),
    /// Only some words of a paragraph or a list item.
    Words(Range<usize>),
}

/// What is drawn of a thing that a line leans on.
#[derive(Clone, Debug, PartialEq)]
pub enum Shown {
    /// LaTeX, without the number of the formula.
    Formula(String),
    /// Markdown on one line.
    Text(String),
}

impl Place {
    /// Where it stands in the note.
    pub fn range(&self, formulas: &[Formula]) -> Range<usize> {
        match self {
            Place::Formula(formula) => formulas
                .get(*formula)
                .map_or(0..0, |formula| formula.range.clone()),
            Place::Row(at) => formulas
                .get(at.formula)
                .and_then(|formula| formula.rows.get(at.row))
                .map_or(0..0, |row| row.range.clone()),
            Place::Text(range) | Place::Words(range) => range.clone(),
        }
    }
}

#[derive(Deserialize)]
struct Use {
    from: Option<String>,
    nth: Option<[usize; 2]>,
    name: Option<String>,
    #[serde(default)]
    at: Vec<At>,
}

#[derive(Deserialize)]
struct At {
    at: String,
    nth: Option<[usize; 2]>,
    by: Option<String>,
}

/// Text on one line, each run of white space being one space.
#[derive(Debug, Default)]
struct OneLine {
    text: String,
    /// Where each word starts, in `text` and in the note.
    words: Vec<(usize, usize)>,
}

impl OneLine {
    fn push(&mut self, note: &str, range: Range<usize>) {
        let line = note.get(range.clone()).unwrap_or_default();
        for word in line.split_whitespace() {
            if !self.text.is_empty() {
                self.text.push(' ');
            }
            // `word` is a piece of `line`.
            let start = range.start + (word.as_ptr() as usize - line.as_ptr() as usize);
            self.words.push((self.text.len(), start));
            self.text.push_str(word);
        }
    }

    /// Where in the note a place of the text is.
    fn in_note(&self, place: usize) -> usize {
        let word = self.words.partition_point(|(start, _)| *start <= place);
        let (start, there) = word
            .checked_sub(1)
            .and_then(|word| self.words.get(word))
            .copied()
            .unwrap_or_default();
        there + (place - start)
    }

    /// Every place where these words stand, also where two of them overlap.
    fn places_of(&self, words: &str) -> Vec<usize> {
        self.text
            .char_indices()
            .map(|(at, _)| at)
            .filter(|&at| self.text[at..].starts_with(words))
            .collect()
    }

    fn range_of(&self, start: usize, words: &str) -> Range<usize> {
        // The end is that of the last sign, not the start of what follows it.
        let last = words.chars().next_back().map_or(0, char::len_utf8);
        self.in_note(start)..self.in_note(start + words.len() - last) + last
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// A paragraph or a list item.
    Paragraph,
    Heading,
    /// The title of a callout, a row of a table or a rule.
    Other,
}

#[derive(Debug)]
struct Block {
    kind: Kind,
    text: OneLine,
}

impl Block {
    fn range(&self) -> Range<usize> {
        let first = self.text.words.first().map_or(0, |(_, start)| *start);
        let last = self.text.words.last().map_or(first, |(at, start)| {
            start + self.text.text.len().saturating_sub(*at)
        });
        first..last
    }
}

/// The length of the marks `>` at the start of a line, and how many there are.
fn quote_marks(line: &str) -> (usize, usize) {
    let (mut length, mut depth) = (0, 0);
    while let Some(after) = line[length..]
        .trim_start_matches([' ', '\t'])
        .strip_prefix('>')
    {
        length = line.len() - after.len();
        depth += 1;
    }
    (length, depth)
}

/// The length of the dash or the number that a list item begins with.
fn item_mark(words: &str) -> Option<usize> {
    let after = words.strip_prefix(['-', '*', '+']).or_else(|| {
        let after = words.trim_start_matches(|character: char| character.is_ascii_digit());
        (after.len() < words.len())
            .then(|| after.strip_prefix(['.', ')']))
            .flatten()
    })?;
    let text = after.trim_start_matches([' ', '\t']);
    (text.len() < after.len()).then(|| words.len() - text.len())
}

fn heading_mark(words: &str) -> Option<usize> {
    let after = words.trim_start_matches('#');
    let hashes = words.len() - after.len();
    let text = after.trim_start_matches([' ', '\t']);
    ((1..=6).contains(&hashes) && text.len() < after.len()).then(|| words.len() - text.len())
}

/// A line that is no part of a paragraph, and no heading.
fn stands_alone(words: &str) -> bool {
    let is_rule = |sign: char| words.len() >= 3 && words.chars().all(|other| other == sign);
    let is_title = words.strip_prefix("[!").is_some_and(|kind| {
        kind.split_once(']').is_some_and(|(kind, _)| {
            !kind.is_empty()
                && kind
                    .chars()
                    .all(|character| character.is_alphanumeric() || matches!(character, '_' | '-'))
        })
    });
    let is_embed = words
        .strip_prefix("![[")
        .and_then(|name| name.strip_suffix("]]"))
        .is_some_and(|name| !name.contains(']'));
    words.starts_with('|') || is_title || is_embed || is_rule('-') || is_rule('*')
}

/// The text of the note, cut as the tool that writes the file cuts it.
fn blocks(note: &str, no_text: &[Range<usize>]) -> Vec<Block> {
    let mut blocks: Vec<Block> = Vec::new();
    // How deep in quotes the paragraph is that the next line may go on with.
    let mut open = None;
    let mut no_text = no_text.iter().peekable();
    let mut start = 0;
    for line in note.split_inclusive('\n') {
        let end = start + line.len();
        // What of the line is text, around formulas in `$$` and code.
        let mut left = vec![start..end];
        while let Some(gap) = no_text.peek() {
            if gap.start >= end {
                break;
            }
            if let Some(last) = left.pop() {
                left.push(last.start..gap.start.clamp(last.start, last.end));
                left.push(gap.end.clamp(last.start, last.end)..last.end);
            }
            if gap.end > end {
                break;
            }
            no_text.next();
        }
        start = end;

        // Quote marks inside a formula or a block of code are gone with it.
        let mut depth = 0;
        if let Some(first) = left.first_mut() {
            let (length, count) = quote_marks(&note[first.clone()]);
            first.start += length;
            depth = count;
        }
        let Some(first) = left
            .iter()
            .position(|part| !note[part.clone()].trim().is_empty())
        else {
            open = None;
            continue;
        };
        left.drain(..first);
        let words = note[left[0].clone()].trim_start_matches([' ', '\t']);
        left[0].start = left[0].end - words.len();
        let item = item_mark(words);
        left[0].start += item.unwrap_or(0);
        let words = note[left[0].start..end].trim();
        let kind = if let Some(length) = heading_mark(words) {
            left[0].start += length;
            Kind::Heading
        } else if stands_alone(words) {
            Kind::Other
        } else {
            Kind::Paragraph
        };
        let goes_on = kind == Kind::Paragraph && item.is_none() && open == Some(depth);
        if !goes_on {
            blocks.push(Block {
                kind,
                text: OneLine::default(),
            });
        }
        open = (kind == Kind::Paragraph).then_some(depth);
        if let Some(block) = blocks.last_mut() {
            for part in left {
                block.text.push(note, part);
            }
        }
    }
    blocks.retain(|block| !block.text.text.is_empty());
    blocks
}

/// A formula in `$$`, or a row of one that has several.
struct Sum<'a> {
    place: Place,
    start: usize,
    key: Vec<&'a str>,
    /// The names that its row carries.
    names: Vec<&'a str>,
    range: Range<usize>,
}

struct Places<'a> {
    note: &'a str,
    formulas: &'a [Formula],
    sums: Vec<Sum<'a>>,
    blocks: Vec<Block>,
}

/// The one that is meant, if there are as many as the file says.
fn pick<T>(found: Vec<T>, nth: Option<[usize; 2]>) -> Option<T> {
    let [nth, of] = nth.unwrap_or([1, 1]);
    let index = nth.checked_sub(1)?;
    (found.len() == of)
        .then(|| found.into_iter().nth(index))
        .flatten()
}

/// Where a pointer starts or ends, with the words that are meant if they are not all of it.
struct End<'a> {
    place: Place,
    text: Option<(&'a Block, Option<String>)>,
}

impl<'a> Places<'a> {
    fn new(
        note: &'a str,
        no_text: &[Range<usize>],
        written: &'a [Vec<TexRow<'a>>],
        formulas: &'a [Formula],
    ) -> Self {
        let mut sums = Vec::new();
        for (index, (formula, rows)) in formulas.iter().zip(written).enumerate() {
            if !formula.display {
                continue;
            }
            let source = &note[formula.range.clone()];
            let names_of = |row: usize| {
                let marks = formula.rows.get(row).map_or(&[][..], |row| &row.marks);
                let given = marks.iter().filter(|mark| !mark.found);
                given.map(|mark| mark.name.as_str()).collect::<Vec<_>>()
            };
            sums.push(Sum {
                place: Place::Formula(index),
                start: formula.range.start,
                key: tex::plain(source),
                names: if rows.len() == 1 {
                    names_of(0)
                } else {
                    Vec::new()
                },
                range: formula.range.clone(),
            });
            if rows.len() < 2 {
                continue;
            }
            for (row, read) in rows.iter().enumerate() {
                let range = formula.range.start + read.start..formula.range.start + read.end;
                sums.push(Sum {
                    place: Place::Row(RowAt {
                        formula: index,
                        row,
                    }),
                    start: range.start,
                    key: read.key(source),
                    names: names_of(row),
                    range,
                });
            }
        }
        Self {
            note,
            formulas,
            sums,
            blocks: blocks(note, no_text),
        }
    }

    fn named(&self, words: &str) -> Option<Option<End<'_>>> {
        let name = words.strip_prefix('@')?;
        let found = self.sums.iter().filter(|sum| sum.names.contains(&name));
        Some(pick(found.collect(), None).map(|sum| End {
            place: sum.place.clone(),
            text: None,
        }))
    }

    fn sums_like(&self, words: &str) -> Vec<&Sum<'a>> {
        let key = tex::plain(words);
        self.sums.iter().filter(|sum| sum.key == key).collect()
    }

    fn source(&self, words: &str, nth: Option<[usize; 2]>) -> Option<End<'_>> {
        let words = &words.split_whitespace().collect::<Vec<_>>().join(" ");
        if words.is_empty() {
            return None;
        }
        if let Some(named) = self.named(words) {
            return named;
        }
        let sums = self.sums_like(words);
        if !sums.is_empty() {
            return pick(sums, nth).map(|sum| End {
                place: sum.place.clone(),
                text: None,
            });
        }
        let said = self
            .blocks
            .iter()
            .filter(|block| block.kind == Kind::Paragraph)
            .flat_map(|block| {
                let places = block.text.places_of(words);
                places.into_iter().map(move |at| (block, at))
            })
            .collect::<Vec<_>>();
        let (block, at) = pick(said, nth)?;
        Some(if at == 0 {
            End {
                place: Place::Text(block.range()),
                text: Some((block, None)),
            }
        } else {
            End {
                place: Place::Words(block.text.range_of(at, words)),
                text: Some((block, Some(words.clone()))),
            }
        })
    }

    fn line(&self, words: &str, nth: Option<[usize; 2]>) -> Option<End<'_>> {
        let words = &words.split_whitespace().collect::<Vec<_>>().join(" ");
        if words.is_empty() {
            return None;
        }
        if let Some(named) = self.named(words) {
            return named;
        }
        let sums = self.sums_like(words).into_iter().map(|sum| {
            let end = End {
                place: sum.place.clone(),
                text: None,
            };
            (sum.start, end)
        });
        let texts = self
            .blocks
            .iter()
            .filter(|block| block.kind != Kind::Other && block.text.text.starts_with(words))
            .map(|block| {
                let range = block.range();
                let end = End {
                    place: Place::Text(range.clone()),
                    text: Some((block, None)),
                };
                (range.start, end)
            });
        let mut found = sums.chain(texts).collect::<Vec<_>>();
        found.sort_by_key(|(start, _)| *start);
        pick(found, nth).map(|(_, end)| end)
    }

    /// Where the words that point stand in their line; none when they are gone from it.
    fn cited(&self, line: &End, by: &str) -> Vec<Range<usize>> {
        let by = &by.split_whitespace().collect::<Vec<_>>().join(" ");
        if by.is_empty() {
            return Vec::new();
        }
        let ranges = |text: &OneLine| {
            let places = text.places_of(by).into_iter();
            places.map(|at| text.range_of(at, by)).collect()
        };
        if let Some((block, _)) = &line.text {
            return ranges(&block.text);
        }
        let Some(sum) = self.sums.iter().find(|sum| sum.place == line.place) else {
            return Vec::new();
        };
        let mut text = OneLine::default();
        let mut start = sum.range.start;
        for piece in self.note[sum.range.clone()].split_inclusive('\n') {
            let quote = if start == sum.range.start {
                0
            } else {
                quote_marks(piece).0
            };
            text.push(self.note, start + quote..start + piece.len());
            start += piece.len();
        }
        ranges(&text)
    }

    fn heading_above(&self, start: usize) -> Option<String> {
        self.blocks
            .iter()
            .take_while(|block| block.range().start < start)
            .filter(|block| block.kind == Kind::Heading)
            .last()
            .map(|block| block.text.text.clone())
    }

    /// The thing itself, with its number and the heading above it when it is a formula.
    fn shown(&self, end: &End) -> Option<(Shown, Option<String>, Option<String>)> {
        if let Some((block, only)) = &end.text {
            let text = only.as_ref().unwrap_or(&block.text.text).clone();
            return Some((Shown::Text(text), None, None));
        }
        let (formula, range) = match end.place {
            Place::Formula(formula) => {
                let formula = self.formulas.get(formula)?;
                let range = match formula.rows.as_slice() {
                    // Without what only sets it in rows.
                    [row] => row_without_reason(row),
                    _ => formula.range.clone(),
                };
                (formula, range)
            }
            Place::Row(at) => {
                let formula = self.formulas.get(at.formula)?;
                (formula, row_without_reason(formula.rows.get(at.row)?))
            }
            Place::Text(_) | Place::Words(_) => return None,
        };
        let source = formula.source.get(formula.in_source(&range))?;
        let (source, mut number) = take_number(source);
        if matches!(end.place, Place::Formula(_)) {
            // The number can stand behind the rows.
            number = number.or_else(|| take_number(&formula.source).1);
        }
        let source = if range == formula.range {
            source
        } else {
            without_columns(&source)
        };
        let above = self.heading_above(range.start);
        Some((Shown::Formula(source), number, above))
    }
}

fn row_without_reason(row: &super::Row) -> Range<usize> {
    let end = row.reason.as_ref().map_or(row.range.end, |why| why.start);
    row.range.start..end
}

/// The number of a formula is digits, maybe with points between them and a letter behind.
fn is_number(text: &str) -> bool {
    let digits = text.trim_end_matches('\'');
    let digits = digits
        .strip_suffix(|character: char| character.is_ascii_lowercase())
        .unwrap_or(digits);
    !digits.is_empty()
        && digits.split('.').all(|part| {
            (1..=3).contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_digit())
        })
}

/// A formula without its number, which is a `\tag` or stands in brackets far to its right.
fn take_number(source: &str) -> (String, Option<String>) {
    let mut left = source.to_string();
    let mut number = None;
    while let Some(at) = left.find(r"\tag") {
        let after = left[at + r"\tag".len()..]
            .trim_start_matches('*')
            .trim_start();
        let Some((said, rest)) = after
            .strip_prefix('{')
            .and_then(|after| after.split_once('}'))
        else {
            break;
        };
        let said = said.trim();
        let said = said
            .strip_prefix('(')
            .and_then(|said| said.strip_suffix(')'))
            .unwrap_or(said);
        if number.is_none() && !said.is_empty() {
            number = Some(said.to_string());
        }
        left = format!("{}{rest}", left[..at].trim_end());
    }
    if number.is_none()
        && let Some(at) = left.rfind(r"\quad").max(left.rfind(r"\qquad"))
    {
        let after = left[at..].trim_start_matches(r"\qquad");
        let after = after.trim_start_matches(r"\quad").trim();
        let after = after.trim_end_matches(['.', ',']).trim_end();
        let inside = after
            .strip_prefix(r"\text")
            .and_then(|text| text.trim_start().strip_prefix('{')?.strip_suffix('}'))
            .unwrap_or(after)
            .trim();
        let said = inside
            .strip_prefix('(')
            .and_then(|said| said.strip_suffix(')'));
        if let Some(said) = said.filter(|said| is_number(said)) {
            number = Some(said.to_string());
            left.truncate(at);
        }
    }
    (left.trim().to_string(), number)
}

/// A row without the `&` of its columns.
fn without_columns(row: &str) -> String {
    let mut left = String::with_capacity(row.len());
    let mut depth = 0;
    let mut at = 0;
    while let Some(character) = row[at..].chars().next() {
        let rest = &row[at..];
        let mut length = character.len_utf8();
        if character == '\\' {
            length += rest[1..].chars().next().map_or(0, char::len_utf8);
            if rest.starts_with(r"\begin") {
                depth += 1;
            } else if rest.starts_with(r"\end") {
                depth -= 1;
            }
        }
        match character {
            '{' => depth += 1,
            '}' => depth -= 1,
            '&' if depth == 0 => {
                at += length;
                continue;
            }
            _ => {}
        }
        left.push_str(&rest[..length]);
        at += length;
    }
    left.trim().to_string()
}

pub(super) fn read(
    uses: Vec<serde_json::Value>,
    note: &str,
    no_text: &[Range<usize>],
    written: &[Vec<TexRow>],
    formulas: &[Formula],
) -> Vec<Lean> {
    let places = Places::new(note, no_text, written, formulas);
    let mut leans: Vec<Lean> = Vec::new();
    for entry in uses {
        let Ok(entry) = serde_json::from_value::<Use>(entry) else {
            continue;
        };
        let Some(from) = entry
            .from
            .as_deref()
            .and_then(|words| places.source(words, entry.nth))
        else {
            continue;
        };
        let Some((shown, number, above)) = places.shown(&from) else {
            continue;
        };
        let name = entry.name.filter(|name| !name.trim().is_empty()).or(above);
        for at in &entry.at {
            let Some(line) = places.line(&at.at, at.nth) else {
                continue;
            };
            if line.place == from.place {
                continue;
            }
            let cited = match &at.by {
                Some(by) => {
                    let cited = places.cited(&line, by);
                    if cited.is_empty() {
                        continue;
                    }
                    cited
                }
                None => Vec::new(),
            };
            let piece = at.at.trim().strip_prefix('@').map(str::to_string);
            // Two places of a line that point to one thing.
            if let Some(same) = leans
                .iter_mut()
                .find(|lean| lean.line == line.place && lean.from == from.place)
            {
                same.cited.extend(cited);
                same.cited.sort_by_key(|range| range.start);
                same.cited.dedup();
                if let Some(piece) = piece
                    && !same.pieces.contains(&piece)
                {
                    same.pieces.push(piece);
                }
                continue;
            }
            leans.push(Lean {
                line: line.place,
                cited,
                pieces: piece.into_iter().collect(),
                from: from.place.clone(),
                shown: shown.clone(),
                number: number.clone(),
                name: name.clone(),
                handed: None,
            });
        }
    }
    let headings = places.blocks.iter();
    let headings = headings
        .filter(|block| block.kind == Kind::Heading)
        .map(|block| block.range().start)
        .collect::<Vec<_>>();
    for lean in &mut leans {
        if matches!(lean.from, Place::Text(_) | Place::Words(_)) {
            continue;
        }
        let (from, line) = (lean.from.range(formulas), lean.line.range(formulas));
        let above = headings.partition_point(|heading| *heading <= line.start);
        let part = above.checked_sub(1).and_then(|part| headings.get(part));
        lean.handed = part.copied().filter(|part| from.end <= *part);
    }
    leans.sort_by_key(|lean| {
        let line = lean.line.range(formulas);
        let cited = lean.cited.first().map_or(usize::MAX, |range| range.start);
        (line.start, line.end, cited)
    });
    leans
}
