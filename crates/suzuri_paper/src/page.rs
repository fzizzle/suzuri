//! What a sheet looks like on paper: A4, black on white, with rules 8 mm apart for the pen.
//!
//! The formulas are drawn by the engine that draws them on the screen, as outlines. So every
//! formula that shows there shows here, with the same signs.

use markdown_export::PageFile;
use math_render::{MathStyle, MathTheme, RenderedMath, render_for_paper};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

use crate::blank::{Replacement, formulas, replace};

/// Ahead of what Pandoc makes of the sheet. Pandoc's own page is not used, and what it defines for
/// what it writes is here.
const PAGE: &str = include_str!("page.typ");

/// The page that goes ahead of a sheet. `title` stands under each of its pages, with the number of
/// that. `of` is the note that the sheet is only a part of, and stands above it.
pub fn page(title: &str, of: Option<&str>) -> String {
    let above = of
        .map(|note| format!("#text(style: \"italic\", {})\n", string(note)))
        .unwrap_or_default();
    format!("#let foot = {}\n{PAGE}{above}", string(title))
}

fn string(text: &str) -> String {
    let mut written = String::from("\"");
    for character in text.chars() {
        if matches!(character, '"' | '\\') {
            written.push('\\');
        }
        written.push(character);
    }
    written.push('"');
    written
}

/// Puts a drawing of each formula in its place, and pictures that stand alone in the middle. What
/// cannot be drawn is left for Pandoc.
pub fn typeset(markdown: &str) -> (String, Vec<PageFile>) {
    let mut files = Vec::new();
    let mut replacements = Vec::new();
    for formula in formulas(markdown) {
        let style = if formula.is_display {
            MathStyle::Display
        } else {
            MathStyle::Inline
        };
        let (source, number) = match number_of(&formula.source) {
            Some((source, number)) if formula.is_display => (source, format!(", \"{number}\"")),
            _ => (formula.source, String::new()),
        };
        let Ok(drawn) = render_for_paper(&source, style, &MathTheme::default()) else {
            continue;
        };
        let name = format!("suzuri-formula-{}.svg", files.len() + 1);
        // With the numbers of the rows of a derivation.
        let width_em = drawn.picture_width_em();
        let RenderedMath {
            svg,
            height_em,
            depth_em,
            ..
        } = drawn;
        let height = height_em + depth_em;
        let kind = if formula.is_display {
            "shown"
        } else {
            "inline"
        };
        replacements.push(Replacement {
            range: formula.range,
            text: format!(
                "`#{kind}(\"{name}\", {width_em:.3}, {height:.3}, {depth_em:.3}{number})`{{=typst}}"
            ),
        });
        files.push(PageFile {
            name,
            content: svg.into_bytes(),
        });
    }
    replacements.extend(pictures_alone(markdown));
    (replace(markdown, replacements), files)
}

/// A formula without its number, and that. The number stands at the edge of the page, which is not
/// for the drawing of the formula to know.
fn number_of(source: &str) -> Option<(String, String)> {
    let (before, after) = source.split_once("\\tag{")?;
    let (number, rest) = after.split_once('}')?;
    let is_plain = number
        .chars()
        .all(|character| character.is_alphanumeric() || " .'*-".contains(character));
    (is_plain && !rest.contains("\\tag")).then(|| (format!("{before}{rest}"), number.to_string()))
}

/// Around each paragraph that is nothing but a picture.
fn pictures_alone(markdown: &str) -> Vec<Replacement> {
    let mut around = Vec::new();
    let mut paragraph = None;
    let mut holds_only_pictures = false;
    let mut in_picture = 0;
    let mut in_other = 0;
    for (event, range) in Parser::new_ext(markdown, Options::ENABLE_TABLES).into_offset_iter() {
        match event {
            Event::Start(Tag::BlockQuote(_) | Tag::Item) => in_other += 1,
            Event::End(TagEnd::BlockQuote(_) | TagEnd::Item) => in_other -= 1,
            Event::Start(Tag::Paragraph) => {
                paragraph = Some(range);
                holds_only_pictures = true;
            }
            Event::End(TagEnd::Paragraph) => {
                let alone = paragraph
                    .take()
                    .filter(|_| holds_only_pictures && in_other == 0);
                if let Some(range) = alone {
                    let block = |code: &str| format!("```{{=typst}}\n{code}\n```\n");
                    around.push(Replacement {
                        range: range.start..range.start,
                        text: format!("{}\n", block("#align(center)[")),
                    });
                    around.push(Replacement {
                        range: range.end..range.end,
                        text: format!("\n{}", block("]")),
                    });
                }
            }
            Event::Start(Tag::Image { .. }) => in_picture += 1,
            Event::End(TagEnd::Image) => in_picture -= 1,
            Event::SoftBreak | Event::HardBreak => {}
            _ if in_picture > 0 => {}
            _ => holds_only_pictures = false,
        }
    }
    around
}
