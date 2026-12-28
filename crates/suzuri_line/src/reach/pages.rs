//! What is drawn of a note and of its formula book beside a line, cut into pieces that are ready to
//! be laid out in another measure.

use std::{
    cell::OnceCell,
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
};

use gpui::SharedString;
use markdown_live_preview::{
    Excerpt, FormulaOnPage, FormulaText, FoundPiece, Lights, PageExcerpt, TextPart, only_picture,
};
use suzuri_study::Study;

use super::{
    blocks::{Block, Blocks, Kind},
    find::{BookPlace, visible},
    typeset::{Marked, Part, Typeset},
};
use crate::note;
pub use crate::note::is_hidden;

/// How many blocks are typeset on each side of the one that matters. A window has no room for more.
const MOST_BLOCKS: usize = 16;
const MOST_ROWS_OF_CODE: usize = 24;

/// Consecutive visible blocks of a page with the same emphasis.
pub struct Piece {
    pub source: SharedString,
    pub body: OnceCell<Option<PageExcerpt>>,
    /// Where it is written.
    pub range: Range<usize>,
    pub excerpt: Excerpt,
}

/// A line that is lit: a formula that can be broken, or anything else as it stands in its note.
pub enum Line {
    Formula(Typeset),
    Piece(FoundPiece),
}

/// One quote level around a line, outer to inner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Around {
    Callout(SharedString),
    Quote,
}

/// The line of the note, and what is around it.
pub struct NotePage {
    pub above: Vec<Piece>,
    pub line: Line,
    /// The callouts and plain quotes that the line stands in, the outer one first.
    pub around: Vec<Around>,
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
    pub around: Vec<Around>,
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
        hidden: &[Range<usize>],
    ) -> Option<Self> {
        let block = blocks.all.get(line)?;
        let marked = marked(study, block, drawn);
        Some(Self {
            above: above(note, blocks, hidden, 0, line, |_| false),
            line: Line::new(note, block, marked.as_ref(), &[]),
            around: around(blocks, block),
            below: below(note, blocks, hidden, line, |_| false),
        })
    }

    pub fn pieces(&self) -> impl Iterator<Item = &FoundPiece> {
        self.line.piece().into_iter()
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
        let kept = &note.kept;
        if is_hidden(kept, &block.range) {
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
            above: above(&note.text, blocks, kept, chapter, at, |index| {
                over.contains(&index)
            }),
            place: match picture {
                Some(_) => Line::Piece(words("")),
                None => Line::new(&note.text, block, marked.as_ref(), &parts),
            },
            picture,
            drawing: None,
            around: around(blocks, block),
            line: own.and_then(|own| own.typeset(&parts)),
            parts: parts.iter().map(|part| text(&part.means)).collect(),
            names: parts.iter().map(|part| words(&part.means)).collect(),
            below: below(&note.text, blocks, kept, at, is_below_lit),
        })
    }

    pub fn pieces(&self) -> impl Iterator<Item = &FoundPiece> {
        self.place.piece().into_iter().chain(&self.names)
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

fn above(
    note: &str,
    blocks: &Blocks,
    hidden: &[Range<usize>],
    first: usize,
    line: usize,
    is_lit: impl Fn(usize) -> bool,
) -> Vec<Piece> {
    let mut near = near(blocks, hidden, (first..line).rev());
    near.reverse();
    let mut pieces = Vec::new();
    if first == 0
        && (line == 0 || near.first() == Some(&0))
        && let Some(range) = suzuri_note_text::properties(note)
        && !is_hidden(hidden, &range)
    {
        pieces.push(Piece::new(
            note[range.clone()].to_owned(),
            range,
            Excerpt::default(),
        ));
    }
    pieces.extend(runs(note, blocks, hidden, &near, line, is_lit));
    pieces
}

fn below(
    note: &str,
    blocks: &Blocks,
    hidden: &[Range<usize>],
    line: usize,
    is_lit: impl Fn(usize) -> bool,
) -> Vec<Piece> {
    let near = near(blocks, hidden, line + 1..blocks.all.len());
    runs(note, blocks, hidden, &near, line, is_lit)
}

fn near(blocks: &Blocks, hidden: &[Range<usize>], away: impl Iterator<Item = usize>) -> Vec<usize> {
    let seen = away.filter(|index| !is_hidden(hidden, &blocks.all[*index].range));
    seen.take(MOST_BLOCKS).collect()
}

/// Leave out a table cut by a cover or the edge of the page. A row without
/// its heading can put the numbers under a different name.
fn runs(
    note: &str,
    blocks: &Blocks,
    hidden: &[Range<usize>],
    near: &[usize],
    line: usize,
    is_lit: impl Fn(usize) -> bool,
) -> Vec<Piece> {
    let all = &blocks.all;
    let row = |i: usize| all[i].kind == Kind::Other && all[i].text.starts_with('|');
    let between = |a: usize, b: usize| all[a].range.end..all[b].range.start;
    let same_table = |a: usize, b: usize| {
        b < all.len()
            && row(a)
            && row(b)
            && all[a].is_beside(&all[b])
            && note[between(a, b)].matches('\n').count() == 1
    };
    let together = |a: usize, b: usize| {
        b == a + 1
            && is_lit(a) == is_lit(b)
            && !is_hidden(hidden, &between(a, b))
            && note[between(a, b)]
                .trim_matches([' ', '\n', '\t', '\r', '>'])
                .is_empty()
    };
    // Only a box in pieces needs a run of its own.
    let is_cut = |title: usize| {
        let is_in = |i: usize| all[i].callouts.contains(&title);
        is_in(line)
            || !near.contains(&title)
            || near.len() == MOST_BLOCKS && near.last().is_some_and(|&j| is_in(j))
            || near
                .windows(2)
                .any(|p| is_in(p[0]) && is_in(p[1]) && !together(p[0], p[1]))
    };
    // A box in another one is in pieces only if that one is too.
    let cut = |i: usize| {
        let boxes = &all[i].callouts;
        let count = boxes.iter().take_while(|&&title| is_cut(title)).count();
        &boxes[..count]
    };
    // The quote marks of a title, and its line up to the kind: without its mark of folding.
    let head = |title: usize| {
        let written = &note[all[title].range.clone()];
        let quote = &written[..written.find("[!").unwrap_or_default()];
        (
            quote,
            &written[..written.find(']').map_or(0, |end| end + 1)],
        )
    };
    near.chunk_by(|&a, &b| together(a, b) && cut(a) == cut(b))
        .filter_map(|mut group| {
            while let Some(&first) = group.first()
                && first > 0
                && same_table(first - 1, first)
            {
                group = &group[1..];
            }
            while let Some(&last) = group.last()
                && same_table(last, last + 1)
            {
                group = &group[..group.len() - 1];
            }
            let (&start, &end) = (group.first()?, group.last()?);
            let range = all[start].range.start..all[end].range.end;
            let mut source = note[range.clone()].to_string();
            // A rule at the start of an excerpt cannot open a properties card.
            if source.lines().next().map(str::trim_end) == Some("---") {
                source.replace_range(..3, "***");
            }
            // The marks in the file give only the initial state of a box.
            for &i in group.iter().filter(|&&i| all[i].kind == Kind::Title) {
                let at = all[i].range.start - range.start;
                if let Some((header, rest)) = source[at..].split_once(']')
                    && rest.starts_with(['+', '-'])
                {
                    let mark = at + header.len() + 1;
                    let closed = all
                        .get(i + 1)
                        .is_some_and(|next| is_hidden(hidden, &next.range));
                    source.replace_range(mark..mark + 1, if closed { "-" } else { "+" });
                }
            }
            // How many boxes go on from one block to another, counted from the outer one.
            let shared = |a: usize, b: usize| {
                let other = all.get(b).filter(|other| !is_hidden(hidden, &other.range));
                other.map_or(0, |other| {
                    let pairs = all[a].callouts.iter().zip(&other.callouts);
                    pairs.take_while(|(a, b)| a == b).count()
                })
            };
            let next = near
                .iter()
                .copied()
                .find(|&i| i > end)
                .or((end < line).then_some(line));
            let titles = &all[start].callouts;
            let mut excerpt = Excerpt {
                lit: is_lit(start),
                open_top: titles.iter().take_while(|&&title| title < start).count(),
                open_bottom: next.map_or(0, |i| shared(end, i)),
            };
            let open_above = &titles[..excerpt.open_top];
            if near.len() == MOST_BLOCKS {
                if end < line
                    && near.first() == Some(&start)
                    && let Some(&title) = open_above.last()
                {
                    let (quote, _) = head(title);
                    source.insert_str(0, &format!("{quote}…\n{quote}\n"));
                } else if start > line && near.last() == Some(&end) && shared(end, end + 1) > 0 {
                    excerpt.open_bottom = shared(end, end + 1);
                    let (quote, _) = head(all[end].callouts[excerpt.open_bottom - 1]);
                    source.push_str(&format!("\n{quote}\n{quote}…"));
                }
            }
            for &title in open_above.iter().rev() {
                source.insert_str(0, &format!("{}\n", head(title).1));
            }
            Some(Piece::new(source, range, excerpt))
        })
        .collect()
}

impl Piece {
    fn new(source: String, range: Range<usize>, excerpt: Excerpt) -> Self {
        Self {
            body: OnceCell::new(),
            source: source.into(),
            range,
            excerpt,
        }
    }
}

fn around(blocks: &Blocks, block: &Block) -> Vec<Around> {
    let mut titles = block.callouts.iter().peekable();
    (1..=block.depth)
        .map(|depth| {
            let callout =
                titles.next_if(|&&title| blocks.all.get(title).is_some_and(|t| t.depth == depth));
            match callout.and_then(|&title| blocks.all[title].title()) {
                Some((kind, _)) => Around::Callout(kind.to_owned().into()),
                None => Around::Quote,
            }
        })
        .collect()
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
    fn the_page_beside_a_line_keeps_columns_and_never_joins_across_a_cover() {
        let table = "| Wall | Heat |\n| --- | ---: |\n| Brick | 63 |\n| Wool | 12 |";
        let note = format!("Line\n\n{table}\n\nUnder cover\n\n## 3. Stress\n\n- [x] Read");
        let blocks = Blocks::read(&note);
        let covered = note.find("cover").unwrap();
        let hidden = [covered..covered + 1];
        let seen = |hidden: &[Range<usize>]| {
            below(&note, &blocks, hidden, 0, |_| false)
                .into_iter()
                .map(|piece| &note[piece.range])
                .collect::<Vec<_>>()
        };
        let rest = "## 3. Stress\n\n- [x] Read";
        assert_eq!(seen(&hidden), [table, rest]);
        let heat = note.find("63").unwrap();
        assert_eq!(seen(&[heat..heat + 1, hidden[0].clone()]), [rest]);
    }

    #[test]
    fn the_top_of_the_note_includes_its_properties_and_keeps_the_lit_title_apart() {
        let note = "---\nauthor: Ada\n---\n\n# 1. Heat\n\nLine";
        let blocks = Blocks::read(note);
        let seen = above(note, &blocks, &[], 0, 1, |_| true);
        let words = seen
            .iter()
            .map(|piece| (note[piece.range.clone()].trim(), piece.excerpt.lit));
        assert_eq!(
            words.collect::<Vec<_>>(),
            [("---\nauthor: Ada\n---", false), ("# 1. Heat", true)]
        );
    }

    #[test]
    fn a_box_beside_the_line_follows_what_the_reader_opened_and_shows_where_it_was_cut() {
        let note = format!(
            "Line\n\n> [!hint]- Try\n> Answer.\n{}",
            ">\n> More.\n".repeat(18)
        );
        let blocks = Blocks::read(&note);
        let open = below(&note, &blocks, &[], 0, |_| false);
        assert!(open[0].source.starts_with("> [!hint]+ Try\n> Answer."));
        assert!(open.last().unwrap().source.ends_with("> …"));
        assert_eq!(open.last().unwrap().excerpt.open_bottom, 1);
        let folded = markdown_live_preview::callout_bodies(&note).folded;
        let closed = below(&note, &blocks, &folded, 0, |_| false);
        assert_eq!(closed.len(), 1);
        assert_eq!(&*closed[0].source, "> [!hint]- Try");
    }

    #[test]
    fn only_a_box_that_surrounds_the_line_has_open_ends() {
        let whole = "> [!note] Whole\n> One.";
        for after in ["After.", "> [!note] Inner\n> > Inside."] {
            let note =
                format!("{whole}\n\n> [!tip] Outer\n> Before.\n>\n> $$x$$\n>\n> {after}\n\nEnd.");
            let blocks = Blocks::read(&note);
            let line = blocks.at(note.find("$$x").unwrap()).unwrap();
            let over = above(&note, &blocks, &[], 0, line, |_| false);
            let under = below(&note, &blocks, &[], line, |_| false);
            assert_eq!(over.len(), 2);
            assert_eq!(under.len(), 2);
            assert_eq!(over[0].excerpt, Excerpt::default());
            assert_eq!(&*over[0].source, whole);
            assert_eq!(over[1].excerpt.open_bottom, 1);
            assert_eq!(&*over[1].source, "> [!tip] Outer\n> Before.");
            assert_eq!(under[0].excerpt.open_top, 1);
            assert_eq!(&*under[0].source, format!("> [!tip]\n> {after}"));
            assert_eq!(under[1].excerpt, Excerpt::default());
            assert_eq!(&*under[1].source, "End.");
        }
    }

    #[test]
    fn one_body_lays_out_adjacent_blocks_of_the_same_shade() {
        let table = "| Wall | Heat |\n| --- | ---: |\n| Brick | 63 |\n| Wool | 12 |";
        let note = format!("Line\n\nIntro\n\n{table}\n\n> [!note] Box\n> Heat\n\nEnd");
        let blocks = Blocks::read(&note);
        let all = below(&note, &blocks, &[], 0, |_| false);
        assert_eq!(all.len(), 1);
        assert_eq!(&*all[0].source, &note["Line\n\n".len()..]);
        let at = note.find("63").unwrap();
        let hidden = [at..at + 1];
        let parts = below(&note, &blocks, &hidden, 0, |_| false);
        let words = parts.iter().map(|part| &*part.source).collect::<Vec<_>>();
        assert_eq!(words, ["Intro", "> [!note] Box\n> Heat\n\nEnd"]);
    }

    #[test]
    fn two_rules_inside_the_note_never_enclose_properties() {
        for middle in ["Load on the beam.", "load: Beam"] {
            let note = format!("Line\n\n---\n\n{middle}\n\n---\n\nEnd.");
            let blocks = Blocks::read(&note);
            let runs = below(&note, &blocks, &[], 0, |_| false);
            let shown = &*runs[0].source;
            assert!(suzuri_note_text::properties(shown).is_none());
            assert!(shown.contains(middle));
        }
    }

    #[test]
    fn the_cut_at_the_top_of_a_box_is_above_the_words() {
        let note = format!("> [!tip] Tall\n{}> End.\n\nLine", "> More.\n>\n".repeat(18));
        let blocks = Blocks::read(&note);
        let before = above(&note, &blocks, &[], 0, blocks.all.len() - 1, |_| false);
        assert_eq!(before[0].excerpt.open_top, 1);
        assert!(before[0].source.starts_with("> [!tip]\n> …\n"));
        assert!(before.last().unwrap().source.ends_with("> End."));
    }

    #[test]
    fn a_fold_a_cover_or_a_hidden_gap_never_reaches_a_run() {
        let note = "Line\n\nA\n\nB\n\nC\n\nD";
        let blocks = Blocks::read(note);
        for at in ["B", "\n\nC", "D"] {
            let start = note.find(at).unwrap();
            let hidden = [start..start + 1];
            for piece in below(note, &blocks, &hidden, 0, |_| false) {
                assert!(
                    !is_hidden(&hidden, &piece.range),
                    "{at:?} in {:?}",
                    piece.range
                );
                assert_eq!(&*piece.source, &note[piece.range]);
            }
        }
    }

    #[test]
    fn test_the_number_of_a_chapter_is_told_from_its_name() {
        assert_eq!(numbered("3b. Stress"), Some(("3b", "Stress")));
        assert_eq!(numbered("2.1 – Pipes"), Some(("2.1", "Pipes")));
        assert_eq!(numbered("Stress in 3b"), None);
        assert_eq!(numbered("3b"), None);
    }
}
