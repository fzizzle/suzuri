//! An exercise on its sheet: the one place in a PDF where its heading stands, and the picture of
//! the page from there on, in the ink of the room.

use std::sync::Arc;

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

/// Where an exercise is on its sheet, in points from the top left of the page.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetPlace {
    /// Counted from 0.
    pub page: usize,
    /// The size of the page.
    pub width: f32,
    pub height: f32,
    /// What is printed on the page stands between these.
    pub left: f32,
    pub right: f32,
    pub top: f32,
    /// Where the exercise ends and the next one begins.
    pub end: f32,
    /// Where the last thing on the page ends.
    pub bottom: f32,
    /// The middle of the letters of the heading, and where it ends.
    pub heading: f32,
    pub heading_right: f32,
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

    fn place(&self, page: usize, heading: Option<usize>, next: Option<usize>) -> SheetPlace {
        let top_of = |line: &Line| (line.foot - line.size * 1.1).max(0.);
        let is_number = |line: &&Line| {
            line.foot > self.height * 0.9 && line.text.chars().all(|sign| !sign.is_alphabetic())
        };
        let bottom = match self.lines.last().filter(is_number) {
            Some(number) => top_of(number) - number.size,
            None => self.height,
        };
        let heading = heading.and_then(|heading| self.lines.get(heading));
        let end = next
            .and_then(|next| self.lines.get(next))
            .map_or(bottom, |next| top_of(next) - next.size * 0.35);
        let (left, right) = (self.left, self.right.max(self.left + self.width * 0.55));
        let (left, right) = if right > self.width {
            (0., self.width)
        } else {
            (left, right)
        };
        SheetPlace {
            page,
            width: self.width,
            height: self.height,
            left,
            right,
            top: heading.map_or(0., top_of),
            end,
            bottom: bottom.max(end),
            heading: heading.map_or(0., |line| line.foot - line.size * 0.33),
            heading_right: heading.map_or(right, |line| line.right),
        }
    }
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
    let place = |page: &Page, index: usize, heading: usize| {
        let next = page
            .headings(|line| is_next(line, &wish.exercise))
            .into_iter()
            .find(|next| *next > heading);
        page.place(index, Some(heading), next)
    };
    if let Some(named) = wish.page.and_then(|page| page.checked_sub(1)) {
        let read = page_glyphs(pdf, named..named + 1)?;
        // A page that the sheet does not have is a slip, and not a reason to look elsewhere.
        let Some(page) = read.pages.into_iter().next().map(Page::new) else {
            return Ok(None);
        };
        if !page.has_text() || wish.exercise == SheetExercise::Unknown {
            return Ok(Some(page.place(named, None, None)));
        }
        let found = page.headings(|line| names(line, &wish.exercise));
        match found.as_slice() {
            [heading] => return Ok(Some(place(&page, named, *heading))),
            [] if !matches!(wish.exercise, SheetExercise::Words(_)) => {}
            _ => return Ok(None),
        }
    }
    if page_glyphs(pdf, 0..0)?.page_count > MOST_PAGES {
        return Ok(None);
    }
    let read = page_glyphs(pdf, 0..MOST_PAGES)?;
    let mut found = None;
    for (index, page) in read.pages.into_iter().map(Page::new).enumerate() {
        for heading in page.headings(|line| names(line, &wish.exercise)) {
            if found.is_some() {
                return Ok(None);
            }
            found = Some(place(&page, index, heading));
        }
    }
    Ok(found)
}

/// The colours of the page that a sheet is shown on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ink {
    pub text: Rgba,
    pub is_dark: bool,
}

/// The part of a page that an exercise is on, down to the end of the page.
pub struct SheetPicture {
    pub image: Arc<RenderImage>,
    pub bytes: usize,
}

/// Draws the page as `width` pixels between the edges of its print. Blocks until it is done.
pub fn draw_sheet(pdf: &[u8], place: &SheetPlace, width: f32, ink: Ink) -> Result<SheetPicture> {
    let scale = width / (place.right - place.left).max(1.);
    let page = render_page_image(pdf, place.page, (place.width * scale).round() as u32)?;
    let size = page.image.size(0);
    let (columns, rows) = (size.width.0 as usize, size.height.0 as usize);
    // A very tall page is drawn smaller than asked for.
    let scale = columns as f32 / place.width.max(1.);
    let pixel = |points: f32, most: usize| ((points * scale).round() as usize).min(most);
    let (left, right) = (pixel(place.left, columns), pixel(place.right, columns));
    let (top, bottom) = (pixel(place.top, rows), pixel(place.bottom, rows));
    let pixels = page.image.as_bytes(0).context("the page has no picture")?;
    let mut kept = Vec::with_capacity((right - left) * (bottom - top) * 4);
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
    let picture = ImageBuffer::from_raw((right - left) as u32, (bottom - top) as u32, kept)
        .context("the picture has another size than its pixels")?;
    Ok(SheetPicture {
        image: Arc::new(RenderImage::new([Frame::new(picture)])),
        bytes,
    })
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
