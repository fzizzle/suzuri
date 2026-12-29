//! A stretch of a note drawn on another page as it stands on its own: words, bold ones and
//! formulas in the text, formulas on lines of their own, code, items of a list, a row of a table,
//! headings. The words and formulas that were asked for have a colour of their own.

use crate::{
    callout_title::Marks,
    formulas::{MathCache, MathEntry, MathKey, start_math_worker},
    level_text,
    note_style::inline_code_font_family,
    page_layer::{TextColumn, drawn_column},
    question_strip::{self, Piece, PieceStyle, Word, WordWriter, draw_piece, unquoted},
    reading::{
        measures::{CODE_SCALE, Measures},
        page::Look,
    },
    sections,
    still_page::FormulaDrawing,
};
use collections::HashSet;
use editor::Editor;
use gpui::{App, Bounds, Entity, Font, FontStyle, Hsla, SharedString, TextRun, WeakEntity, Window};
use math_render::MathStyle;
use multi_buffer::Anchor;
use ui::prelude::*;

/// Which words and which LaTeX were asked for.
pub struct Lights<'a> {
    pub word: &'a dyn Fn(&str) -> bool,
    pub formula: &'a dyn Fn(&str) -> bool,
}

impl Lights<'_> {
    pub const NONE: Lights<'static> = Lights {
        word: &|_| false,
        formula: &|_| false,
    };
}

/// The letters a found piece is drawn in.
#[derive(Clone, Copy)]
pub struct PieceInk {
    pub text: Hsla,
    /// For what was asked for.
    pub light: Hsla,
    pub is_italic: bool,
}

/// Build it when it is found, and not on every frame.
pub struct FoundPiece {
    blocks: Vec<FoundBlock>,
}

type LitWord = Vec<(Piece, bool)>;

enum FoundBlock {
    Heading {
        level: u8,
        words: Vec<LitWord>,
    },
    Text {
        /// The number or the bullet of an item.
        mark: Option<SharedString>,
        /// Each has a room of its own, as in a table. Text that is no table has one.
        cells: Vec<Vec<LitWord>>,
    },
    Formula {
        key: MathKey,
        is_lit: bool,
    },
    Code(Vec<SharedString>),
}

impl FoundPiece {
    /// Of a long paragraph only the beginning, as there is room for on another page.
    pub fn new(markdown: &str, lights: &Lights) -> Self {
        let markdown = sections::without_block_ids(markdown);
        Self::with_words(&markdown, lights, question_strip::words)
    }

    /// To the end, however long its paragraphs are, and with the marks of its footnotes.
    pub fn whole(markdown: &str) -> Self {
        Self::with_words(markdown, &Lights::NONE, question_strip::all_words)
    }

    fn with_words(markdown: &str, lights: &Lights, words: impl Fn(&str) -> Vec<Word>) -> Self {
        let lines = markdown
            .lines()
            .map(|line| unquoted(line, usize::MAX).1)
            .collect::<Vec<_>>();
        let mut blocks = Vec::new();
        let mut lines = lines.as_slice();
        while let Some((line, rest)) = lines.split_first() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                lines = rest;
                continue;
            }
            if let Some(fence) = ["```", "~~~"]
                .into_iter()
                .find(|fence| trimmed.starts_with(fence))
            {
                let end = rest
                    .iter()
                    .position(|line| line.trim_start().starts_with(fence))
                    .unwrap_or(rest.len());
                let (code, after) = rest.split_at(end);
                blocks.push(FoundBlock::Code(
                    code.iter()
                        .map(|line| SharedString::from(line.to_string()))
                        .collect(),
                ));
                lines = after.get(1..).unwrap_or_default();
                continue;
            }
            if let Some((level, title)) = heading(trimmed) {
                blocks.push(FoundBlock::Heading {
                    level,
                    words: lit(words(title), lights),
                });
                lines = rest;
                continue;
            }
            if let Some(formula) = trimmed.strip_prefix("$$") {
                let mut latex = String::new();
                let mut after = rest;
                match formula.split_once("$$") {
                    Some((formula, _)) => latex.push_str(formula),
                    None => {
                        latex.push_str(formula);
                        while let Some((line, rest)) = after.split_first() {
                            after = rest;
                            latex.push('\n');
                            if let Some((last, _)) = line.split_once("$$") {
                                latex.push_str(last);
                                break;
                            }
                            latex.push_str(line);
                        }
                    }
                }
                let latex = latex.trim();
                if !latex.is_empty() {
                    blocks.push(FoundBlock::Formula {
                        is_lit: (lights.formula)(latex),
                        key: MathKey {
                            source: latex.to_string().into(),
                            style: MathStyle::Display,
                        },
                    });
                }
                lines = after;
                continue;
            }
            if trimmed.len() > 1 && trimmed.starts_with('|') {
                let cells = trimmed.trim_matches('|').split('|');
                blocks.push(FoundBlock::Text {
                    mark: None,
                    cells: cells.map(|cell| lit(words(cell), lights)).collect(),
                });
                lines = rest;
                continue;
            }
            let (mark, first) = list_mark(trimmed);
            let count = rest
                .iter()
                .take_while(|line| {
                    let line = line.trim();
                    !line.is_empty()
                        && !["$$", "```", "~~~", "|"]
                            .iter()
                            .any(|start| line.starts_with(start))
                        && list_mark(line).0.is_none()
                        && heading(line).is_none()
                })
                .count();
            let (text, after) = rest.split_at(count);
            let mut paragraph = first.to_string();
            for line in text {
                paragraph.push('\n');
                paragraph.push_str(line.trim());
            }
            let cell = lit(words(&paragraph), lights);
            if !cell.is_empty() {
                blocks.push(FoundBlock::Text {
                    mark,
                    cells: vec![cell],
                });
            }
            lines = after;
        }
        Self { blocks }
    }

    /// One line of words in which nothing is a mark of Markdown.
    pub fn plain(text: &str, lights: &Lights) -> Self {
        let mut writer = WordWriter::default();
        writer.write(text, PieceStyle::default());
        Self {
            blocks: vec![FoundBlock::Text {
                mark: None,
                cells: vec![lit(writer.words, lights)],
            }],
        }
    }

    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    /// Whether each formula in it is typeset, or cannot be.
    pub fn is_typeset(&self, cx: &App) -> bool {
        let cache = cx.try_global::<MathCache>();
        self.math_keys().all(|key| {
            cache.is_some_and(|cache| {
                matches!(
                    cache.entries.get(key),
                    Some(MathEntry::Ready { .. } | MathEntry::Failed { .. })
                )
            })
        })
    }

    fn math_keys(&self) -> impl Iterator<Item = &MathKey> {
        self.blocks.iter().flat_map(|block| {
            let (in_text, own) = match block {
                FoundBlock::Heading { words, .. } => (std::slice::from_ref(words), None),
                FoundBlock::Text { cells, .. } => (cells.as_slice(), None),
                FoundBlock::Formula { key, .. } => (&[][..], Some(key)),
                FoundBlock::Code(_) => (&[][..], None),
            };
            in_text
                .iter()
                .flatten()
                .flatten()
                .filter_map(|(piece, _)| match piece {
                    Piece::Math(key) => Some(key),
                    Piece::Text { .. } => None,
                })
                .chain(own)
        })
    }

    /// As wide as the column. Until a formula is typeset its place shows its LaTeX, in about the
    /// height that the formula will have.
    pub fn render(
        &self,
        column: TextColumn,
        ink: PieceInk,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let look = column.look;
        let font_size = look.text_size(cx);
        let line_height = column.line_height(cx);
        let mut font = look.font(cx);
        if ink.is_italic {
            font.style = FontStyle::Italic;
        }
        let measures = Measures::at_size(font_size, cx);
        let font_id = window.text_system().resolve_font(&font);
        let space = window.text_system().layout_width(font_id, font_size, ' ');
        let draw_in = |cell: &Vec<LitWord>, font: &Font, font_size: Pixels, ink: PieceInk| {
            h_flex()
                .flex_wrap()
                .min_w_0()
                .gap_x(space * (font_size / column.text_size(cx)))
                .children(cell.iter().map(|word| {
                    h_flex()
                        .flex_none()
                        .max_w_full()
                        .whitespace_nowrap()
                        .children(word.iter().map(|(piece, is_lit)| {
                            let color = if *is_lit { ink.light } else { ink.text };
                            // An element of text is as wide as the next whole pixel, and a line of
                            // words would grow by that.
                            let width = text_width(piece, look, font, font_size, window, cx);
                            div()
                                .text_color(color)
                                .when_some(width, |this, width| this.w(width))
                                .child(draw_piece(
                                    piece,
                                    look,
                                    font,
                                    font_size,
                                    color,
                                    Pixels::MAX,
                                    window,
                                    cx,
                                ))
                        }))
                }))
        };
        let draw = |cell| draw_in(cell, &font, font_size, ink);
        let blocks = self.blocks.iter().map(|block| match block {
            FoundBlock::Heading { level, words } => {
                let heading = look.heading(*level, cx);
                let font = Font {
                    weight: heading.text.font_weight,
                    ..font.clone()
                };
                let ink = PieceInk {
                    text: look.heading_color(*level, cx),
                    ..ink
                };
                div()
                    .font(font.clone())
                    .text_size(heading.font_size)
                    .line_height(heading.content_line_height)
                    .child(draw_in(words, &font, heading.font_size, ink))
                    .into_any_element()
            }
            FoundBlock::Text { mark, cells } => {
                let indent = measures.list_indent(1);
                div()
                    .relative()
                    .w_full()
                    .when_some(mark.clone(), |this, mark| {
                        this.pl(indent).child(
                            div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .w(indent - measures.bullet_to_text())
                                .flex()
                                .justify_end()
                                .child(mark),
                        )
                    })
                    .map(|this| match cells.as_slice() {
                        [cell] => this.child(draw(cell)),
                        cells => this.child(
                            h_flex()
                                .items_start()
                                .gap(font_size * 2.)
                                .children(cells.iter().map(draw)),
                        ),
                    })
                    .into_any_element()
            }
            FoundBlock::Formula { key, is_lit } => {
                let color = if *is_lit { ink.light } else { ink.text };
                let entry = cx
                    .try_global::<MathCache>()
                    .and_then(|cache| cache.entries.get(key));
                let place = h_flex().w_full().justify_center();
                match entry {
                    Some(MathEntry::Ready {
                        ink,
                        width_em,
                        height_em,
                        numbers,
                        ..
                    }) => {
                        // All of the picture: here there is no edge to put a number at.
                        let width_em = numbers.map_or(*width_em, |numbers| numbers.right_em);
                        let drawing = FormulaDrawing {
                            ink: ink.clone(),
                            width_em,
                            height_em: *height_em,
                            numbers: None,
                        };
                        let formula = drawing.element(font_size, look, column.width, color, cx);
                        place
                            .child(formula.debug_selector(|| "mdlp-found-formula".into()))
                            .into_any_element()
                    }
                    _ => place
                        .h(font_size * likely_height(&key.source))
                        .overflow_hidden()
                        .child(
                            div()
                                .debug_selector(|| "mdlp-found-latex".into())
                                .max_w_full()
                                .text_color(color)
                                .child(key.source.clone()),
                        )
                        .into_any_element(),
                }
            }
            FoundBlock::Code(rows) => {
                let family = inline_code_font_family(look, cx);
                v_flex()
                    .w_full()
                    .text_size(font_size * CODE_SCALE)
                    .when_some(family, |this, family| this.font_family(family))
                    .children(rows.iter().map(|row| {
                        div()
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .child(row.clone())
                    }))
                    .into_any_element()
            }
        });
        v_flex()
            .w(column.width)
            .gap(measures.between_paragraphs())
            .font(font.clone())
            .text_size(font_size)
            .line_height(line_height)
            .text_color(ink.text)
            .children(blocks)
            .into_any_element()
    }
}

/// `None` for what is no plain text, which has its own way to be measured.
fn text_width(
    piece: &Piece,
    look: Look,
    font: &Font,
    font_size: Pixels,
    window: &Window,
    cx: &App,
) -> Option<Pixels> {
    let Piece::Text { text, style } = piece else {
        return None;
    };
    if style.code || style.raised {
        return None;
    }
    let marks = Marks {
        bold: style.bold,
        italic: style.italic,
        ..Marks::default()
    };
    let run = TextRun {
        len: text.len(),
        font: level_text::font_with(font, marks, look, cx),
        ..TextRun::default()
    };
    let line = window
        .text_system()
        .shape_line(text.clone(), font_size, &[run], None);
    Some(line.width)
}

fn lit(words: Vec<Word>, lights: &Lights) -> Vec<LitWord> {
    let light = |piece: Piece| match piece {
        Piece::Math(key) => {
            let is_lit = (lights.formula)(&key.source);
            vec![(Piece::Math(key), is_lit)]
        }
        Piece::Text { text, style } if (lights.word)(&text) => {
            // The marks around a word were not asked for.
            let is_mark = |letter: char| !letter.is_alphanumeric();
            let before = text.len() - text.trim_start_matches(is_mark).len();
            let end = text.trim_end_matches(is_mark).len().max(before);
            [
                (0..before, false),
                (before..end, true),
                (end..text.len(), false),
            ]
            .into_iter()
            .filter(|(range, _)| !range.is_empty())
            .map(|(range, is_lit)| {
                let text = SharedString::from(text[range].to_string());
                (Piece::Text { text, style }, is_lit)
            })
            .collect()
        }
        piece => vec![(piece, false)],
    };
    words
        .into_iter()
        .map(|word| word.into_iter().flat_map(light).collect())
        .collect()
}

fn heading(line: &str) -> Option<(u8, &str)> {
    let title = line.trim_start_matches('#');
    let level = line.len() - title.len();
    let title = title.strip_prefix([' ', '\t'])?.trim();
    (1..=6).contains(&level).then_some((level as u8, title))
}

/// The bullet or the number of an item, and what follows it.
fn list_mark(line: &str) -> (Option<SharedString>, &str) {
    for bullet in ["- ", "* ", "+ "] {
        if let Some(text) = line.strip_prefix(bullet) {
            return (Some("•".into()), text);
        }
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0
        && let Some((number, text)) = line.split_at_checked(digits + 1)
        && number.ends_with(['.', ')'])
        && let Some(text) = text.strip_prefix(' ')
    {
        return (Some(number.to_string().into()), text);
    }
    (None, line)
}

/// In shares of the text size: a row with a fraction or a sum in it is as high as two.
fn likely_height(latex: &str) -> f32 {
    latex
        .split("\\\\")
        .map(|row| {
            let is_high = ["\\frac", "\\dfrac", "\\sum", "\\int", "\\prod"]
                .iter()
                .any(|sign| row.contains(sign));
            if is_high { 2.6 } else { 1.5 }
        })
        .sum::<f32>()
        .min(30.)
}

/// Has the formulas of found pieces typeset away from the window, and keeps them for as long as
/// the pieces are shown. After that they stay as long as those of any note that was closed.
pub struct PieceFormulas {
    reader: WeakEntity<Editor>,
    keys: HashSet<MathKey>,
}

impl PieceFormulas {
    /// `reader` is redrawn whenever some of them are ready.
    pub fn new(reader: WeakEntity<Editor>) -> Self {
        Self {
            reader,
            keys: HashSet::default(),
        }
    }

    /// Those of `pieces` instead of the ones before.
    pub fn show<'a>(&mut self, pieces: impl IntoIterator<Item = &'a FoundPiece>, cx: &mut App) {
        let keys = pieces
            .into_iter()
            .flat_map(|piece| piece.math_keys().cloned())
            .collect();
        self.show_keys(keys, cx);
    }

    /// Those of `keys` instead of the ones before, for pieces that are drawn elsewhere.
    pub fn show_keys(&mut self, keys: HashSet<MathKey>, cx: &mut App) {
        if keys == self.keys {
            return;
        }
        let cache = cx.default_global::<MathCache>();
        for key in self.keys.difference(&keys) {
            cache.unsubscribe(key, &self.reader);
        }
        for key in keys.difference(&self.keys) {
            cache.subscribe(key, &self.reader);
        }
        self.keys = keys;
        if !cache.running && !cache.queue.is_empty() {
            cache.running = true;
            start_math_worker(cx);
        }
    }
}

/// Where a note's text at `position` is drawn, from the edges of the window, with the widget that
/// stands there if there is one.
pub fn drawn_line(
    editor: &Entity<Editor>,
    position: Anchor,
    window: &Window,
    cx: &mut App,
) -> Option<Bounds<Pixels>> {
    let y = editor.update(cx, |editor, cx| {
        let map = editor.display_snapshot(cx);
        editor.window_y_of_text(position, &map, window, cx)
    })?;
    let column = drawn_column(editor, window, cx)?;
    Some(Bounds::from_corners(
        gpui::point(column.left, y.start),
        gpui::point(column.left + column.width, y.end),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One line for each block; what was asked for stands in angle brackets.
    fn blocks(markdown: &str) -> Vec<String> {
        let lights = Lights {
            word: &|word| word.contains("load"),
            formula: &|latex| latex.contains("\\sigma"),
        };
        let shown = |text: &str, is_lit: bool| {
            if is_lit {
                format!("<{text}>")
            } else {
                text.to_string()
            }
        };
        let cell = |cell: &Vec<LitWord>| {
            let words = cell.iter().map(|word| {
                word.iter()
                    .map(|(piece, is_lit)| match piece {
                        Piece::Text { text, .. } => shown(text, *is_lit),
                        Piece::Math(key) => shown(&format!("${}$", key.source), *is_lit),
                    })
                    .collect::<String>()
            });
            words.collect::<Vec<_>>().join(" ")
        };
        let piece = FoundPiece::new(markdown, &lights);
        let blocks = piece.blocks.iter().map(|block| match block {
            FoundBlock::Heading { level, words } => format!("h{level}: {}", cell(words)),
            FoundBlock::Text { mark, cells } => {
                let cells = cells.iter().map(cell).collect::<Vec<_>>().join(" | ");
                match mark {
                    Some(mark) => format!("{mark} {cells}"),
                    None => cells,
                }
            }
            FoundBlock::Formula { key, is_lit } => shown(&format!("$${}$$", key.source), *is_lit),
            FoundBlock::Code(rows) => format!("code: {}", rows.join("/")),
        });
        blocks.collect()
    }

    #[test]
    fn test_a_piece_is_cut_into_what_is_drawn() {
        assert_eq!(
            blocks("What is the (load),\non the beam, if $\\sigma = 2$?\n\n$$\\sigma\n= 3$$\nThen"),
            [
                "What is the (<load>), on the beam, if <$\\sigma = 2$>?",
                "<$$\\sigma\n= 3$$>",
                "Then"
            ]
        );
        assert_eq!(
            blocks("1. first\n2. second\n- third"),
            ["1. first", "2. second", "• third"]
        );
        assert_eq!(blocks("> | $x$ | load |"), ["$x$ | <load>"]);
        assert_eq!(
            blocks("The text\n## 2a. The load $x$\nmore\n#hashtag"),
            ["The text", "h2: 2a. The <load> $x$", "more #hashtag"]
        );
        assert_eq!(blocks("> ```\n> a\n> b\n> ```"), ["code: a/b"]);
        // A formula or code that is not closed ends with the text.
        assert_eq!(blocks("$$x"), ["$$x$$"]);
        assert_eq!(blocks("```\na"), ["code: a"]);
        assert!(blocks("\n\n").is_empty());
    }

    #[test]
    fn test_a_whole_piece_has_all_words_of_a_long_paragraph() {
        let text = "word ".repeat(3000);
        let word_count = |piece: FoundPiece| match piece.blocks.as_slice() {
            [FoundBlock::Text { cells, .. }] => cells.iter().map(Vec::len).sum::<usize>(),
            _ => 0,
        };
        assert_eq!(word_count(FoundPiece::whole(&text)), 3000);
        assert!(word_count(FoundPiece::new(&text, &Lights::NONE)) < 3000);
    }

    #[test]
    fn test_a_whole_piece_has_the_marks_of_its_footnotes() {
        let raised = |markdown: &str| {
            let piece = FoundPiece::whole(markdown);
            let [FoundBlock::Text { cells, .. }] = piece.blocks.as_slice() else {
                panic!("one paragraph")
            };
            let pieces = cells.iter().flatten().flatten();
            let texts = pieces.filter_map(|(piece, _)| match piece {
                Piece::Text { text, style } => Some((text.to_string(), style.raised)),
                Piece::Math(_) => None,
            });
            texts.collect::<Vec<_>>()
        };
        let text = |text: &str| (text.to_string(), false);
        let mark = |name: &str| (name.to_string(), true);
        assert_eq!(
            raised("so it bends:[^sz-ask-1] see[^2]."),
            [
                text("so"),
                text("it"),
                text("bends:"),
                mark("?1"),
                text("see"),
                mark("2"),
                text(".")
            ]
        );
        assert_eq!(
            raised("[^sz-ask-1]: the load"),
            [mark("?1"), text("the"), text("load")]
        );
    }

    #[test]
    fn test_a_piece_is_shown_without_the_mark_of_its_block() {
        let shown = |markdown: &str| {
            let piece = FoundPiece::new(markdown, &Lights::NONE);
            let shown = piece.blocks.iter().map(|block| match block {
                FoundBlock::Heading { words, .. } => words.len(),
                FoundBlock::Text { cells, .. } => cells.iter().map(Vec::len).sum(),
                FoundBlock::Formula { .. } => 100,
                FoundBlock::Code(lines) => 1000 * lines.len(),
            });
            shown.collect::<Vec<_>>()
        };
        assert_eq!(shown("It is 6 kN m. ^mmax"), [5]);
        assert_eq!(shown("## The end ^end\n\n$$\nx\n^2\n$$\n^eq"), [2, 100]);
        assert_eq!(shown("```\nx ^2\n```\n- one ^a\n- two"), [1000, 1, 1]);
    }
}
