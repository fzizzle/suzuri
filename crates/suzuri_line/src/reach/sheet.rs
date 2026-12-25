//! An exercise on its sheet: the one place in a PDF where its heading stands, and the picture of
//! it from there on, in the ink of the room. One that goes on over the page is put together from
//! its pieces.

use std::{ops::Range, sync::Arc};

use anyhow::{Context as _, Result};
use gpui::{RenderImage, Rgba};
use image::{Frame, ImageBuffer};
use pdf_viewer::{PageGlyphs, TextGlyph, page_glyphs, render_page_image};

use super::{
    blocks::{ExerciseName, one_line},
    find::{SheetExercise, SheetWish},
};

/// A PDF with more pages is a book, and is not searched through for a heading.
const MOST_PAGES: usize = 60;
/// An exercise that goes on for longer is cut off there.
const MOST_PIECES: usize = 3;
/// Fewer signs on a page are the number of a scan, whose text nobody can read.
const LEAST_TEXT: usize = 4;

/// A line of print on a page. All numbers are in points from the top left.
#[derive(Debug, PartialEq)]
struct Line {
    text: String,
    left: f32,
    right: f32,
    /// The line that the letters stand on.
    foot: f32,
    size: f32,
}

struct Page {
    width: f32,
    height: f32,
    lines: Vec<Line>,
    /// The space from one line to the next that most lines have.
    leading: f32,
    size: f32,
    left: f32,
    right: f32,
    /// Lines at the top that are on every page.
    head: usize,
}

/// Where an exercise is on its sheet. All lengths are in points, and heights are from the top of
/// their page.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetPlace {
    /// What is printed on the pages stands between these.
    pub left: f32,
    pub right: f32,
    /// One for each page that it is on.
    pub pieces: Vec<PagePiece>,
    /// Where the exercise ends and the next one begins, on the last of these pages.
    pub end: f32,
    /// The middle of the letters of the heading, and where it ends.
    pub heading: f32,
    pub heading_right: f32,
    /// Its questions by their letter or number, with the piece that each is in. Two with the same
    /// name are left out.
    pub questions: Vec<(String, usize, f32)>,
}

/// The part of a page that is shown.
#[derive(Clone, Debug, PartialEq)]
pub struct PagePiece {
    /// Counted from 0.
    pub page: usize,
    /// The size of the page.
    pub width: f32,
    pub height: f32,
    pub top: f32,
    pub bottom: f32,
}

impl Page {
    fn new(page: PageGlyphs) -> Self {
        // They come from the top down, and what is on one line may stand a little higher.
        let mut rows: Vec<Vec<TextGlyph>> = Vec::new();
        for glyph in page.glyphs {
            if glyph.character.trim().is_empty() {
                continue;
            }
            let near = rows.iter_mut().rev().take(3).find(|row| {
                row.first().is_some_and(|first| {
                    (first.y - glyph.y).abs()
                        < (first.font_size.max(glyph.font_size) * 0.3).max(2.5)
                })
            });
            match near {
                Some(row) => row.push(glyph),
                None => rows.push(vec![glyph]),
            }
        }
        let mut lines = rows
            .into_iter()
            .filter_map(|mut row| {
                row.sort_by(|one, other| one.x.total_cmp(&other.x));
                let mut letters = row.into_iter();
                let first = letters.next()?;
                let mut line = Line {
                    left: first.x,
                    right: first.x + first.width,
                    foot: first.y,
                    size: first.font_size,
                    text: first.character,
                };
                for letter in letters {
                    if letter.x - line.right > letter.font_size * 0.15 {
                        line.text.push(' ');
                    }
                    line.text.push_str(&letter.character);
                    line.right = line.right.max(letter.x + letter.width);
                    line.size = line.size.max(letter.font_size);
                }
                line.text = one_line(&line.text);
                Some(line)
            })
            .collect::<Vec<_>>();
        lines.sort_by(|one, other| one.foot.total_cmp(&other.foot));
        let steps = lines
            .windows(2)
            .map(|pair| pair[1].foot - pair[0].foot)
            .filter(|step| (2. ..60.).contains(step));
        let leading = middle(steps.collect()).unwrap_or(14.);
        let size = middle(lines.iter().map(|line| line.size).collect()).unwrap_or(10.);
        let is_head = lines.first().is_some_and(|first| {
            let is_alone = lines
                .get(1)
                .is_some_and(|next| next.foot - first.foot > leading * 1.2);
            first.foot < page.height * 0.12
                && is_alone
                && ExerciseName::at_start(&first.text).is_none()
        });
        let head = usize::from(is_head);
        let body = lines.get(head..).unwrap_or_default();
        let left = body.iter().map(|line| line.left).fold(f32::MAX, f32::min);
        let right = body.iter().map(|line| line.right).fold(0., f32::max);
        let has_text = lines.iter().map(|line| line.text.len()).sum::<usize>() >= LEAST_TEXT;
        Self {
            width: page.width,
            height: page.height,
            leading,
            size,
            left: if has_text { left.max(0.) } else { 0. },
            right: if has_text {
                right.min(page.width)
            } else {
                page.width
            },
            lines,
            head,
        }
    }

    fn has_text(&self) -> bool {
        self.lines.iter().map(|line| line.text.len()).sum::<usize>() >= LEAST_TEXT
    }

    /// The lines that are headings of the kind that `is_wanted` knows: they begin with its words
    /// and stand where a block begins. In a sentence "exercise 3" is no heading.
    fn headings(&self, is_wanted: impl Fn(&str) -> bool) -> Vec<usize> {
        (0..self.lines.len())
            .filter(|index| is_wanted(&self.lines[*index].text) && self.begins_block(*index))
            .collect()
    }

    fn begins_block(&self, index: usize) -> bool {
        let line = &self.lines[index];
        let is_short = line.text.chars().count() < 24;
        if !is_short && line.left > self.left + 32. {
            return false;
        }
        let Some(above) = index
            .checked_sub(1)
            .filter(|above| *above >= self.head)
            .and_then(|above| self.lines.get(above))
        else {
            return true;
        };
        line.foot - above.foot > self.leading * 1.18
            || above.right < self.right - (self.right - self.left) * 0.14
            || line.size > self.size * 1.06
    }

    fn top_of(&self, index: usize) -> Option<f32> {
        let line = self.lines.get(index)?;
        Some((line.foot - line.size * 1.1).max(0.))
    }

    /// Where the page ends without what is printed at the foot of every page.
    fn bottom(&self, beside: Option<&Page>) -> f32 {
        let first = self.body(beside).end;
        self.lines
            .get(first)
            .zip(self.top_of(first))
            .map_or(self.height, |(line, top)| top - line.size)
    }

    /// The lines that are not the head or the foot. Those are told by standing at the same height
    /// on the page beside it, with nothing but their numbers different, and the number of a page
    /// by itself.
    fn body(&self, beside: Option<&Page>) -> Range<usize> {
        let words = |line: &Line| {
            let words = line.text.chars().filter(|sign| !sign.is_ascii_digit());
            words.collect::<String>()
        };
        let is_repeated = |line: &Line| {
            beside.is_some_and(|beside| {
                beside
                    .lines
                    .iter()
                    .any(|other| (other.foot - line.foot).abs() < 2. && words(other) == words(line))
            })
        };
        let is_number = |line: &Line| {
            line.text.chars().all(|sign| !sign.is_alphabetic()) && line.text.len() < 10
        };
        let head = self
            .lines
            .iter()
            .take_while(|line| line.foot < self.height * 0.12 && is_repeated(line))
            .count();
        let foot = self
            .lines
            .iter()
            .rev()
            .take_while(|line| {
                line.foot > self.height * 0.9 && (is_number(line) || is_repeated(line))
            })
            .count();
        let end = self.lines.len() - foot;
        head.min(end)..end
    }

    /// The part of this page that an exercise of the page before goes on in, and the line that the
    /// next one begins with. None if nothing of it is here, or if that cannot be told.
    fn going_on(
        &self,
        before: &Page,
        is_next: impl Fn(&str) -> bool,
    ) -> Option<(Range<f32>, Option<usize>)> {
        let body = self.body(Some(before));
        if !self.has_text() || body.is_empty() {
            return None;
        }
        let next = self.headings(is_next);
        let next = next.into_iter().find(|next| body.contains(next));
        if next == Some(body.start) {
            return None;
        }
        let head = body
            .start
            .checked_sub(1)
            .and_then(|head| self.lines.get(head));
        let top = head.map_or(0., |head| head.foot + head.size * 0.4);
        Some((top..self.bottom(Some(before)), next))
    }
}

/// The exercise that begins with the line `heading` of the first page, or all of that page. It
/// goes on over the next ones until another exercise begins.
fn place(
    pages: &[Page],
    first: usize,
    heading: Option<usize>,
    is_next: &dyn Fn(&str) -> bool,
) -> Option<SheetPlace> {
    let page = pages.first()?;
    let piece = |index: usize, page: &Page, lines: Range<f32>| PagePiece {
        page: first + index,
        width: page.width,
        height: page.height,
        top: lines.start,
        bottom: lines.end,
    };
    let top = heading
        .and_then(|heading| page.top_of(heading))
        .unwrap_or(0.);
    let mut pieces = vec![piece(0, page, top..page.bottom(pages.get(1)))];
    let mut next = heading.and_then(|heading| {
        let next = page.headings(is_next).into_iter();
        next.into_iter().find(|next| *next > heading)
    });
    // From which line of which page on it stands, and to which.
    let mut lines = vec![(page, heading.unwrap_or(0) + 1..page.body(pages.get(1)).end)];
    for (index, pair) in pages.windows(2).enumerate().take(MOST_PIECES - 1) {
        let [before, page] = pair else { break };
        if heading.is_none() || next.is_some() || page.width != before.width {
            break;
        }
        let Some((goes_on, end)) = page.going_on(before, is_next) else {
            break;
        };
        pieces.push(piece(index + 1, page, goes_on));
        lines.push((page, page.body(Some(before))));
        next = end;
    }
    let last = lines.last_mut()?;
    let end = next.and_then(|next| {
        last.1.end = next;
        Some(last.0.top_of(next)? - last.0.lines.get(next)?.size * 0.35)
    });
    let mut questions: Vec<(String, usize, f32)> = Vec::new();
    let mut twice = Vec::new();
    for (index, (page, lines)) in lines.iter().enumerate() {
        for line in lines.clone() {
            let name = page
                .lines
                .get(line)
                .and_then(|line| question_name(&line.text));
            let Some((name, top)) = name.zip(page.top_of(line)) else {
                continue;
            };
            if questions.iter().any(|(other, _, _)| *other == name) {
                twice.push(name);
            } else {
                questions.push((name, index, top));
            }
        }
    }
    questions.retain(|(name, _, _)| !twice.contains(name));
    let left = lines
        .iter()
        .map(|(page, _)| page.left)
        .fold(f32::MAX, f32::min);
    let right = lines.iter().map(|(page, _)| page.right).fold(0., f32::max);
    let right = right.max(left + page.width * 0.55);
    let (left, right) = if right > page.width {
        (0., page.width)
    } else {
        (left, right)
    };
    let bottom = pieces.last()?.bottom;
    let heading = heading.and_then(|heading| page.lines.get(heading));
    Some(SheetPlace {
        left,
        right,
        end: end.unwrap_or(bottom).min(bottom),
        pieces,
        heading: heading.map_or(0., |line| line.foot - line.size * 0.33),
        heading_right: heading.map_or(right, |line| line.right),
        questions,
    })
}

/// `b` of "b) Find the flux" and of "(b) Find it", `2` of "2. Find it" and of "Question 2: find it".
/// Letters are small ones.
fn question_name(line: &str) -> Option<String> {
    if let Some((name, rest)) = ExerciseName::at_start(line) {
        return (name.is_question && ends_name(rest)).then_some(name.number);
    }
    let line = line.trim_start_matches('*');
    let (is_open, line) = line
        .strip_prefix('(')
        .map_or((false, line), |line| (true, line));
    let digits = line.trim_start_matches(|sign: char| sign.is_ascii_digit());
    let (name, rest) = if digits.len() < line.len() {
        line.split_at(line.len() - digits.len())
    } else {
        let letter = line.chars().next().filter(char::is_ascii_alphabetic)?;
        line.split_at(letter.len_utf8())
    };
    let ends: &[char] = if is_open { &[')'] } else { &[')', '.', ':'] };
    let rest = rest.strip_prefix(ends)?.trim_start_matches([')', '*']);
    (name.len() <= 2 && (rest.is_empty() || rest.starts_with(' ')))
        .then(|| name.to_ascii_lowercase())
}

fn middle(mut numbers: Vec<f32>) -> Option<f32> {
    numbers.sort_by(f32::total_cmp);
    numbers.get(numbers.len() / 2).copied()
}

/// What may follow the words of a heading: nothing, or a sign, and not the rest of a number.
fn ends_name(rest: &str) -> bool {
    let rest = rest.trim_start().trim_start_matches('*').trim_start();
    let Some(sign) = rest.chars().next() else {
        return true;
    };
    matches!(sign, ':' | '.' | ')' | '-' | '–' | '—')
        && !rest[sign.len_utf8()..].starts_with(|next: char| next.is_ascii_digit())
}

fn names(line: &str, wanted: &SheetExercise) -> bool {
    match wanted {
        SheetExercise::Words(words) => line
            .strip_prefix(words.as_str())
            .is_some_and(|rest| !rest.starts_with(char::is_alphanumeric) && ends_name(rest)),
        SheetExercise::Named(name) => ExerciseName::at_start(line)
            .is_some_and(|(found, rest)| found == *name && ends_name(rest)),
        SheetExercise::Unknown => false,
    }
}

/// Whether another exercise begins with this line.
fn is_next(line: &str, wanted: &SheetExercise) -> bool {
    let of_words = |words: &str| {
        let kind = words
            .find(|sign: char| sign.is_ascii_digit())
            .and_then(|number| words.get(..number))
            .filter(|kind| !kind.is_empty())?;
        let rest = line.strip_prefix(kind)?;
        let number = rest.trim_start_matches(|sign: char| sign.is_ascii_digit());
        (number.len() < rest.len() && ends_name(number)).then_some(())
    };
    let is_question = matches!(wanted, SheetExercise::Named(name) if name.is_question);
    ExerciseName::at_start(line)
        .is_some_and(|(name, rest)| (is_question || !name.is_question) && ends_name(rest))
        || matches!(wanted, SheetExercise::Words(words) if of_words(words).is_some())
}

/// Finds an exercise in a PDF. Reads all of the file, so call it beside the window.
pub fn find_on_sheet(pdf: &[u8], wish: &SheetWish) -> Result<Option<SheetPlace>> {
    let read = |range: Range<usize>| {
        let read = page_glyphs(pdf, range)?;
        anyhow::Ok(read.pages.into_iter().map(Page::new).collect::<Vec<_>>())
    };
    let is_next = |line: &str| is_next(line, &wish.exercise);
    if let Some(named) = wish.page.and_then(|page| page.checked_sub(1)) {
        let pages = read(named..named + MOST_PIECES)?;
        // A page that the sheet does not have is a slip, and not a reason to look elsewhere.
        let Some(page) = pages.first() else {
            return Ok(None);
        };
        if !page.has_text() || wish.exercise == SheetExercise::Unknown {
            return Ok(place(&pages, named, None, &is_next));
        }
        let found = page.headings(|line| names(line, &wish.exercise));
        match found.as_slice() {
            [heading] => return Ok(place(&pages, named, Some(*heading), &is_next)),
            [] if !matches!(wish.exercise, SheetExercise::Words(_)) => {}
            _ => return Ok(None),
        }
    }
    if page_glyphs(pdf, 0..0)?.page_count > MOST_PAGES {
        return Ok(None);
    }
    let pages = read(0..MOST_PAGES)?;
    let headings = pages.iter().enumerate().flat_map(|(index, page)| {
        let headings = page.headings(|line| names(line, &wish.exercise));
        headings.into_iter().map(move |heading| (index, heading))
    });
    let Ok([(index, heading)]) = <[_; 1]>::try_from(headings.collect::<Vec<_>>()) else {
        return Ok(None);
    };
    Ok(place(&pages[index..], index, Some(heading), &is_next))
}

/// The colours of the page that a sheet is shown on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ink {
    pub text: Rgba,
    pub is_dark: bool,
}

/// An exercise, and what comes after it down to the end of its last page. All heights are in points
/// from its top.
pub struct SheetPicture {
    pub pieces: Vec<PicturePiece>,
    pub height: f32,
    /// Where the exercise ends.
    pub end: f32,
    pub heading: f32,
    pub questions: Vec<(String, f32)>,
    /// Of all pieces together.
    pub bytes: usize,
}

pub struct PicturePiece {
    pub image: Arc<RenderImage>,
    pub page: usize,
    pub top: f32,
    pub height: f32,
}

/// Between the pieces of two pages.
const BETWEEN_PIECES: f32 = 12.;

/// Draws the exercise as `width` pixels between the edges of its print. Blocks until it is done.
pub fn draw_sheet(pdf: &[u8], place: &SheetPlace, width: f32, ink: Ink) -> Result<SheetPicture> {
    let mut pieces = Vec::new();
    // Where on its page each begins.
    let mut tops = Vec::new();
    let (mut below, mut bytes) = (0., 0);
    for (index, piece) in place.pieces.iter().enumerate() {
        let is_last = index + 1 == place.pieces.len();
        let (image, top, height, size) =
            draw_piece(pdf, place, piece, width, ink, index > 0, !is_last)?;
        pieces.push(PicturePiece {
            image,
            page: piece.page,
            top: below,
            height,
        });
        tops.push(top);
        bytes += size;
        below += height + if is_last { 0. } else { BETWEEN_PIECES };
    }
    let at = |piece: usize, height: f32| {
        let (piece, top) = pieces.get(piece).zip(tops.get(piece))?;
        Some(piece.top + (height - top).clamp(0., piece.height))
    };
    Ok(SheetPicture {
        height: below,
        end: at(place.pieces.len().saturating_sub(1), place.end).unwrap_or(below),
        heading: at(0, place.heading).unwrap_or(0.),
        questions: place
            .questions
            .iter()
            .filter_map(|(name, piece, top)| Some((name.clone(), at(*piece, *top)?)))
            .collect(),
        pieces,
        bytes,
    })
}

/// A piece of a page, where on the page it begins, how high it is and how many bytes it takes. The
/// empty paper at an edge where another piece follows is left away.
fn draw_piece(
    pdf: &[u8],
    place: &SheetPlace,
    piece: &PagePiece,
    width: f32,
    ink: Ink,
    is_cut_above: bool,
    is_cut_below: bool,
) -> Result<(Arc<RenderImage>, f32, f32, usize)> {
    let scale = width / (place.right - place.left).max(1.);
    let page = render_page_image(pdf, piece.page, (piece.width * scale).round() as u32)?;
    let size = page.image.size(0);
    let (columns, rows) = (size.width.0 as usize, size.height.0 as usize);
    // A very tall page is drawn smaller than asked for.
    let scale = columns as f32 / piece.width.max(1.);
    let pixel = |points: f32, most: usize| ((points * scale).round() as usize).min(most);
    let (left, right) = (pixel(place.left, columns), pixel(place.right, columns));
    let (mut top, mut bottom) = (pixel(piece.top, rows), pixel(piece.bottom, rows));
    let pixels = page.image.as_bytes(0).context("the page has no picture")?;
    let has_print = |row: &usize| {
        let row = row * columns * 4;
        let row = pixels
            .get(row + left * 4..row + right * 4)
            .unwrap_or_default();
        row.iter().any(|channel| *channel < 250)
    };
    if is_cut_above {
        top = (top..bottom).find(has_print).unwrap_or(top);
    }
    if is_cut_below {
        bottom = (top..bottom)
            .rev()
            .find(has_print)
            .map_or(bottom, |row| row + 1);
    }
    let mut kept = Vec::with_capacity((right - left) * bottom.saturating_sub(top) * 4);
    let mut last = ([255; 4], inked([255; 4], ink));
    for row in pixels.chunks_exact(columns * 4).take(bottom).skip(top) {
        for pixel in row[left * 4..right * 4].chunks_exact(4) {
            let pixel = [pixel[0], pixel[1], pixel[2], pixel[3]];
            if pixel != last.0 {
                last = (pixel, inked(pixel, ink));
            }
            kept.extend(last.1);
        }
    }
    let bytes = kept.len();
    let height = bottom.saturating_sub(top);
    let picture = ImageBuffer::from_raw((right - left) as u32, height as u32, kept)
        .context("the picture has another size than its pixels")?;
    let image = Arc::new(RenderImage::new([Frame::new(picture)]));
    Ok((image, top as f32 / scale, height as f32 / scale, bytes))
}

/// A pixel of a page without its white paper: black print has the colour of the text, and what is
/// printed in a colour keeps it. Blue, green, red and how much it covers, as in the page.
fn inked(pixel: [u8; 4], ink: Ink) -> [u8; 4] {
    let color = [pixel[0], pixel[1], pixel[2]].map(|channel| f32::from(channel) / 255.);
    let paper = color.into_iter().fold(1., f32::min);
    let covers = 1. - paper;
    if covers <= 0. {
        return [0; 4];
    }
    let own = color.map(|channel| (channel - paper) / covers);
    let hue = own.into_iter().fold(0., f32::max);
    let text = [ink.text.b, ink.text.g, ink.text.r];
    let on_page = |own: f32, text: f32| {
        // A pure blue is hard to see at night.
        let shown = if ink.is_dark {
            own * 0.6 + text * 0.4
        } else {
            own
        };
        ((text + (shown - text) * hue) * 255.).round() as u8
    };
    let [blue, green, red] = [0, 1, 2].map(|channel| on_page(own[channel], text[channel]));
    [blue, green, red, (covers * 255.).round() as u8]
}

#[cfg(test)]
#[path = "sheet_tests.rs"]
mod tests;
