//! What is drawn of a note and of its formula book beside a line, cut into pieces that are ready to
//! be laid out in another measure.

use std::{
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
};

use gpui::SharedString;
use markdown_live_preview::{
    FormulaOnPage, FormulaText, FoundPiece, Lights, TextPart, folded_in_source, only_picture,
};
use suzuri_study::Study;

use super::{
    blocks::{Block, Blocks, Kind},
    find::{BookPlace, visible},
    typeset::{Marked, Part, Typeset},
};
use crate::note;

/// How many blocks are typeset on each side of the one that matters. A window has no room for more.
const MOST_BLOCKS: usize = 16;
const MOST_ROWS_OF_CODE: usize = 24;

pub fn is_hidden(hidden: &[Range<usize>], range: &Range<usize>) -> bool {
    let mut hidden = hidden.iter();
    hidden.any(|hidden| hidden.start < range.end && range.start < hidden.end)
}

/// A block of a page.
pub struct Piece {
    pub piece: FoundPiece,
    /// Where it is written.
    pub range: Range<usize>,
    pub kind: PieceKind,
    /// Whether it belongs to the place that is shown, and is not only around it.
    pub is_lit: bool,
    pub callout: Option<Callout>,
}

/// The callout that a piece stands in.
#[derive(Clone, Debug, PartialEq)]
pub struct Callout {
    /// Another number for each of a page.
    title: usize,
    /// Such as `abstract`.
    pub kind: SharedString,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PieceKind {
    /// With the number of a chapter, which stands before its name.
    Heading(u8, Option<SharedString>),
    /// An item or a row, which stands close to the one above.
    Item,
    Formula,
    /// Of a callout.
    Title,
    Text,
}

/// A line that is lit: a formula that can be broken, or anything else as it stands in its note.
pub enum Line {
    Formula(Typeset),
    Piece(FoundPiece),
}

/// The line of the note, and what is around it.
pub struct NotePage {
    pub above: Vec<Piece>,
    pub line: Line,
    /// The callout that the line stands in.
    pub callout: Option<Callout>,
    pub below: Vec<Piece>,
}

pub struct BookPage {
    /// The file of the book, and the place in it.
    pub path: Arc<Path>,
    pub start: usize,
    pub source: String,
    /// "Formula Book, 3b".
    pub whence: SharedString,
    pub above: Vec<Piece>,
    pub place: Line,
    /// The picture that the book keeps the formula as, by its name there. `place` is empty then.
    pub picture: Option<String>,
    /// The file of that picture, once it has been found.
    pub drawing: Option<PathBuf>,
    pub callout: Option<Callout>,
    /// What the parts of the formula are called.
    pub parts: Vec<FormulaText>,
    /// The same, to have the formulas in them typeset.
    names: Vec<FoundPiece>,
    /// The line of the note in the same parts, if it is a formula.
    pub line: Option<Typeset>,
    pub below: Vec<Piece>,
}

impl Line {
    pub fn piece(&self) -> Option<&FoundPiece> {
        match self {
            Line::Formula(_) => None,
            Line::Piece(piece) => Some(piece),
        }
    }

    fn new(note: &str, block: &Block, marked: Option<&Marked>, parts: &[Part]) -> Self {
        let typeset = marked.and_then(|marked| marked.typeset(parts));
        match typeset {
            Some(typeset) => Line::Formula(typeset),
            None => Line::Piece(found_piece(note, block).unwrap_or_else(|| words(&block.text))),
        }
    }
}

impl NotePage {
    /// `drawn` is the line as the page has it, if it is a formula.
    pub fn new(
        note: &str,
        blocks: &Blocks,
        study: &Study,
        line: usize,
        drawn: Option<&FormulaOnPage>,
        folded: &[Range<usize>],
    ) -> Option<Self> {
        let block = blocks.all.get(line)?;
        let marked = marked(study, block, drawn);
        Some(Self {
            above: above(note, blocks, folded, 0, line, |_| false),
            line: Line::new(note, block, marked.as_ref(), &[]),
            callout: callout(blocks, block),
            below: below(note, blocks, folded, line, |_| false),
        })
    }

    pub fn pieces(&self) -> impl Iterator<Item = &FoundPiece> {
        pieces(&self.above, &self.line, &self.below)
    }
}

impl BookPage {
    /// `own` is the formula of the note that the place was found for.
    pub fn new(place: &BookPlace, study: &Study, own: Option<&Marked>) -> Option<Self> {
        let BookPlace {
            note,
            blocks,
            heading,
            formula,
        } = place;
        let at = formula.unwrap_or(*heading);
        let block = blocks.all.get(at)?;
        let folded = folded_in_source(&note.text);
        if is_hidden(&folded, &block.range) {
            return None;
        }
        // The headings over it, without the title of the book.
        let mut over = blocks.headings_over(at).collect::<Vec<_>>();
        let is_title = |index: usize| {
            let level = blocks.all[index].kind;
            index == 0
                && blocks
                    .all
                    .iter()
                    .filter(|block| block.kind == level)
                    .count()
                    == 1
        };
        if over.len() > 1 && over.last().is_some_and(|index| is_title(*index)) {
            over.pop();
        }
        let chapter = over.last().copied().unwrap_or(at);
        let number = numbered(&blocks.all[chapter].text).map(|(number, _)| number);
        let whence = match number {
            Some(number) => format!("{}, {number}", note.name),
            None => note.name.clone(),
        };
        let source = note.text.get(block.range.clone())?;
        let picture = (block.kind == Kind::Other)
            .then(|| only_picture(source))
            .flatten();
        let marked = marked(study, block, None);
        let parts = marked.as_ref().map(Marked::parts).unwrap_or_default();
        // A place that is a heading goes on to the end of its section.
        let section = blocks.under(*heading);
        let is_below_lit = |index: usize| formula.is_none() && section.contains(&index);
        Some(Self {
            path: note.path.clone(),
            start: block.range.start,
            source: source.to_string(),
            whence: whence.into(),
            above: above(&note.text, blocks, &folded, chapter, at, |index| {
                over.contains(&index)
            }),
            place: match picture {
                Some(_) => Line::Piece(words("")),
                None => Line::new(&note.text, block, marked.as_ref(), &parts),
            },
            picture,
            drawing: None,
            callout: callout(blocks, block),
            line: own.and_then(|own| own.typeset(&parts)),
            parts: parts.iter().map(|part| text(&part.means)).collect(),
            names: parts.iter().map(|part| words(&part.means)).collect(),
            below: below(&note.text, blocks, &folded, at, is_below_lit),
        })
    }

    pub fn pieces(&self) -> impl Iterator<Item = &FoundPiece> {
        pieces(&self.above, &self.place, &self.below).chain(&self.names)
    }
}

pub fn marked(study: &Study, block: &Block, drawn: Option<&FormulaOnPage>) -> Option<Marked> {
    (block.kind == Kind::Formula).then(|| Marked::of(study, &block.range, drawn))?
}

/// Words with formulas in them, without the marks of bold ones.
pub fn text(markdown: &str) -> FormulaText {
    let parts = note::parts(markdown).into_iter().map(|part| match part {
        note::Part::Text(text) => TextPart::Text(text.replace("**", "").into()),
        note::Part::Formula(latex) => TextPart::Formula(latex.to_string().into()),
    });
    FormulaText::new(&parts.collect::<Vec<_>>())
}

pub fn words(markdown: &str) -> FoundPiece {
    FoundPiece::new(markdown, &Lights::NONE)
}

fn pieces<'a>(
    above: &'a [Piece],
    line: &'a Line,
    below: &'a [Piece],
) -> impl Iterator<Item = &'a FoundPiece> {
    let around = above.iter().chain(below).map(|piece| &piece.piece);
    around.chain(line.piece())
}

fn above(
    note: &str,
    blocks: &Blocks,
    folded: &[Range<usize>],
    first: usize,
    line: usize,
    is_lit: impl Fn(usize) -> bool,
) -> Vec<Piece> {
    let near = near(blocks, folded, (first..line).rev());
    (near.into_iter().rev())
        .filter_map(|index| piece(note, blocks, index, is_lit(index)))
        .collect()
}

fn below(
    note: &str,
    blocks: &Blocks,
    folded: &[Range<usize>],
    line: usize,
    is_lit: impl Fn(usize) -> bool,
) -> Vec<Piece> {
    let near = near(blocks, folded, line + 1..blocks.all.len());
    (near.into_iter())
        .filter_map(|index| piece(note, blocks, index, is_lit(index)))
        .collect()
}

/// Which blocks, from beside the line and away from it, are typeset: the first that can be seen.
fn near(blocks: &Blocks, folded: &[Range<usize>], away: impl Iterator<Item = usize>) -> Vec<usize> {
    let seen = away.filter(|index| !is_hidden(folded, &blocks.all[*index].range));
    seen.take(MOST_BLOCKS).collect()
}

fn piece(note: &str, blocks: &Blocks, index: usize, is_lit: bool) -> Option<Piece> {
    let block = blocks.all.get(index)?;
    let is_item = |block: &Block| {
        let source = note.get(block.range.clone()).unwrap_or_default();
        block.is_item(source)
    };
    let kind = match block.kind {
        Kind::Heading(level) => {
            let number = numbered(&block.text).map(|(number, _)| number.to_string().into());
            PieceKind::Heading(level.min(6) as u8, number)
        }
        Kind::Formula => PieceKind::Formula,
        Kind::Title => PieceKind::Title,
        _ if is_item(block)
            && index
                .checked_sub(1)
                .and_then(|above| blocks.all.get(above))
                .is_some_and(is_item) =>
        {
            PieceKind::Item
        }
        _ => PieceKind::Text,
    };
    Some(Piece {
        piece: found_piece(note, block)?,
        range: block.range.clone(),
        kind,
        is_lit,
        callout: callout(blocks, block),
    })
}

fn callout(blocks: &Blocks, block: &Block) -> Option<Callout> {
    let title = block.callout?;
    let (kind, _) = blocks.all.get(title)?.title()?;
    Some(Callout {
        title,
        kind: kind.to_string().into(),
    })
}

/// None for what cannot be drawn outside of its note, such as a picture.
fn found_piece(note: &str, block: &Block) -> Option<FoundPiece> {
    let source = note.get(block.range.clone())?;
    let piece = match block.kind {
        Kind::Heading(level) => {
            let title = numbered(&block.text).map_or(block.text.as_str(), |(_, title)| title);
            words(&format!("{} {title}", "#".repeat(level)))
        }
        Kind::Title => {
            let (kind, title) = block.title()?;
            if title.is_empty() {
                let mut letters = kind.chars();
                let first = letters.next()?.to_uppercase();
                words(&format!("**{first}{}**", letters.as_str()))
            } else {
                words(&format!("**{title}**"))
            }
        }
        Kind::Other if block.text.starts_with('|') => {
            let is_rule = block.text.chars().all(|sign| "|-: ".contains(sign));
            words(if is_rule { "" } else { source })
        }
        // Code has no text of its own there.
        Kind::Other if block.text.is_empty() && source.lines().count() <= MOST_ROWS_OF_CODE => {
            words(source)
        }
        Kind::Other => return None,
        Kind::Formula => words(source),
        Kind::Text if source.contains("%%") => words(&visible(source)),
        Kind::Text => words(source),
    };
    (!piece.is_empty()).then_some(piece)
}

/// "3b" and "Stress" of the heading "3b. Stress".
fn numbered(heading: &str) -> Option<(&str, &str)> {
    let (number, title) = heading.split_once(' ')?;
    let digits = number.trim_end_matches(['.', ')', ':']);
    let is_number = digits.starts_with(|first: char| first.is_ascii_digit())
        && digits.len() <= 5
        && digits
            .chars()
            .all(|sign| sign.is_ascii_alphanumeric() || sign == '.');
    let title = title.trim_start_matches(['-', '–', '—', ' ']);
    (is_number && !title.is_empty()).then_some((digits, title))
}

/// What was read of a note, so that it is not read again for each of its lines.
pub struct ReadNote {
    pub text: Arc<str>,
    pub second_file: Option<String>,
    pub reach: super::find::Reach,
    pub study: Study,
}

impl ReadNote {
    pub fn new(name: &str, text: Arc<str>, second_file: Option<String>) -> Self {
        let file = second_file.as_deref();
        Self {
            reach: super::find::Reach::new(name, text.clone(), file),
            study: suzuri_study::read(&text, file.unwrap_or("{}")),
            second_file,
            text,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_the_number_of_a_chapter_is_told_from_its_name() {
        assert_eq!(numbered("3b. Stress"), Some(("3b", "Stress")));
        assert_eq!(numbered("2.1 – Pipes"), Some(("2.1", "Pipes")));
        assert_eq!(numbered("Stress in 3b"), None);
        assert_eq!(numbered("3b"), None);
    }
}
