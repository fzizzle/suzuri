//! The title line of a callout, with its formulas and inline Markdown drawn.

use std::{borrow::Cow, ops::Range, rc::Rc};

use crate::{
    aim::OnFormulaPress,
    cell_text,
    formulas::{InlineMathLayout, MathCache, MathEntry, MathKey},
    level_text,
    links::{open_rendered_link, wikilink_link_text},
    note_style::block_markdown_style,
    reading::{
        measures::{CALLOUT_TITLE_WEIGHT, TABLE_HEADER_WEIGHT},
        page::Look,
    },
    table_block::{CellPiece, render_cell_pieces, unbreakable_runs, words},
    tables::{CellAlignment, cell_math_ranges},
    title_press::DrawnTitle,
};
use editor::Editor;
use gpui::{
    App, FontStyle, FontWeight, Hsla, MouseButton, SharedString, StrikethroughStyle, StyledText,
    TextRun, TextStyle, TextStyleRefinement, WeakEntity, Window, rems,
};
use markdown::{
    MarkdownElement, MarkdownStyle,
    parser::{MarkdownEvent, MarkdownTag, parse_links_only},
};
use math_render::MathStyle;
use multi_buffer::Anchor;
use pulldown_cmark::{Event, Options, Parser, Tag, TextMergeStream};
use settings::Settings as _;
use ui::prelude::*;

pub(crate) struct CalloutTitle {
    /// As written, which is how the debug selectors name the callout.
    pub(crate) source: SharedString,
    selector: SharedString,
    /// Pieces that stay on one line together. A folded title is one such
    /// group, and is cut short instead of wrapped.
    words: Vec<Vec<TitlePiece>>,
    collapsed: bool,
    /// The callout, which the title is the first line of.
    range: Range<Anchor>,
}

#[derive(Clone)]
pub(crate) struct TitlePiece {
    pub(crate) content: TitleContent,
    pub(crate) link: Option<SharedString>,
}

#[derive(Clone)]
pub(crate) enum TitleContent {
    Text {
        text: SharedString,
        runs: Vec<(Range<usize>, Marks)>,
    },
    Math {
        key: MathKey,
        marked: bool,
    },
}

#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) struct Marks {
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) struck: bool,
    pub(crate) code: bool,
    pub(crate) marked: bool,
}

/// What drawing and measuring a piece both need.
struct TitleStyle {
    look: Look,
    mark_background: Hsla,
    text: TextStyle,
    font_size: Pixels,
    inline_code: TextStyleRefinement,
    link: TextStyleRefinement,
}

impl CalloutTitle {
    /// Adds the title's formulas to `math`, which the caller has typeset.
    pub(crate) fn new(
        title: &str,
        collapsed: bool,
        range: Range<Anchor>,
        math: &mut Vec<MathKey>,
    ) -> Self {
        let pieces = title_pieces(title);
        math.extend(pieces.iter().filter_map(|piece| match &piece.content {
            TitleContent::Math { key, .. } => Some(key.clone()),
            TitleContent::Text { .. } => None,
        }));
        // Text on its own wraps by itself.
        let words = if collapsed || pieces.len() < 2 {
            vec![pieces]
        } else {
            title_words(pieces)
        };
        Self {
            source: SharedString::from(title.to_string()),
            selector: SharedString::from(format!("mdlp-callout-title-{title}")),
            words,
            collapsed,
            range,
        }
    }

    /// A folded title is one row high whatever is in it, so it is cut short
    /// at `width`, and a formula too tall for the row is drawn smaller. Adds
    /// the pieces it draws to `drawn`.
    pub(crate) fn render(
        &self,
        color: Hsla,
        bold: bool,
        width: Pixels,
        drawn: &DrawnTitle,
        editor: &WeakEntity<Editor>,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let look = Look::of_weak(editor, cx);
        let bold = bold.then_some(match look {
            Look::Writing => FontWeight::BOLD,
            Look::Reading => CALLOUT_TITLE_WEIGHT,
        });
        let mut style = TitleStyle::new(look, bold, window, cx);
        style.text.color = color;
        let title = div()
            .min_w_0()
            .font(look.font(cx))
            .when_some(bold, |this, weight| this.font_weight(weight))
            .text_color(color);
        let mut words = Cow::Borrowed(&self.words);
        if self.collapsed {
            // On a page being read a folded title takes the lines it needs.
            if !look.is_reading() {
                return title
                    .child(self.render_line(&style, width, drawn, editor, window, cx))
                    .into_any_element();
            }
            if let [pieces] = self.words.as_slice()
                && pieces.len() > 1
            {
                words = Cow::Owned(title_words(pieces.clone()));
            }
        }
        if let [word] = words.as_slice()
            && let [piece] = word.as_slice()
        {
            return title
                .child(self.render_piece(piece, 0, &style, 1., drawn, editor, window, cx))
                .into_any_element();
        }
        let mut index = 0;
        title
            .child(
                h_flex()
                    .min_w_0()
                    .flex_wrap()
                    .children(words.iter().map(|word| {
                        h_flex().max_w_full().children(word.iter().map(|piece| {
                            let element = self
                                .render_piece(piece, index, &style, 1., drawn, editor, window, cx);
                            index += 1;
                            element
                        }))
                    })),
            )
            .into_any_element()
    }

    fn render_line(
        &self,
        style: &TitleStyle,
        width: Pixels,
        drawn: &DrawnTitle,
        editor: &WeakEntity<Editor>,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let row = folded_row_height(style.font_size, window, cx);
        let pieces: Vec<(&TitlePiece, Pixels, f32)> = self
            .words
            .iter()
            .flatten()
            .map(|piece| {
                let (width, scale) = piece.measure(style, row, window, cx);
                (piece, width, scale)
            })
            .collect();
        let total = pieces
            .iter()
            .fold(gpui::px(0.), |total, (_, width, _)| total + *width);
        let ellipsis = style.width("…".into(), window);
        let mut room = if total > width {
            width - ellipsis
        } else {
            width
        };
        let mut line = h_flex().min_w_0().overflow_hidden().whitespace_nowrap();
        for (index, (piece, piece_width, scale)) in pieces.into_iter().enumerate() {
            let element = self.render_piece(piece, index, style, scale, drawn, editor, window, cx);
            if piece_width <= room {
                room -= piece_width;
                line = line.child(div().flex_none().child(element));
                continue;
            }
            line = line.child(match piece.content {
                TitleContent::Text { .. } => div()
                    .flex_none()
                    .w((room + ellipsis).max(ellipsis))
                    .truncate()
                    .child(element),
                TitleContent::Math { .. } => div().flex_none().child("…"),
            });
            break;
        }
        line.into_any_element()
    }

    fn on_formula_press(&self, editor: &WeakEntity<Editor>) -> OnFormulaPress {
        let editor = editor.clone();
        let range = self.range.clone();
        Rc::new(move |formula, _, event, window, cx| {
            if event.button != MouseButton::Right {
                formula.aim(&editor, &range, event, window, cx)
            }
        })
    }

    fn render_piece(
        &self,
        piece: &TitlePiece,
        index: usize,
        style: &TitleStyle,
        scale: f32,
        drawn: &DrawnTitle,
        editor: &WeakEntity<Editor>,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let piece_id = SharedString::from(format!("{}-piece-{index}", self.selector));
        let is_link = piece.link.is_some();
        let mut formula_bounds = None;
        let content = match &piece.content {
            TitleContent::Text { text, runs } => {
                let runs = style.runs(runs, piece.link.is_some());
                let fonts = runs.iter().map(|run| run.font.clone()).collect::<Vec<_>>();
                let styled = StyledText::new(text.clone()).with_runs(runs);
                drawn.add_text(text.clone(), styled.layout().clone(), is_link);
                level_text::on_baseline(
                    styled.into_any_element(),
                    text,
                    &fonts,
                    style.font_size,
                    style.look,
                    window,
                    cx,
                )
            }
            // Going through the table cell's drawing keeps a formula the same
            // in both. It has no text, so nothing asks for the Markdown.
            TitleContent::Math { key, marked } => {
                formula_bounds = Some(drawn.add_formula(key.source.clone(), is_link));
                div()
                    .text_size(style.font_size * scale)
                    .child(render_cell_pieces(
                        piece_id.clone(),
                        style.look,
                        gpui::px(0.).into(),
                        &[CellPiece::Math {
                            key: key.clone(),
                            link: None,
                            marked: *marked,
                        }],
                        self.on_formula_press(editor),
                        style.text.color,
                        CellAlignment::None,
                        editor,
                        &|markdown| {
                            MarkdownElement::new(markdown.clone(), MarkdownStyle::default())
                                .into_any_element()
                        },
                    ))
                    .into_any_element()
            }
        };
        let element = div()
            .when_some(formula_bounds, |this, bounds| {
                this.on_children_prepainted(move |children, _, _| {
                    bounds.set(children.first().copied())
                })
            })
            .id(piece_id.clone())
            .debug_selector(move || piece_id.to_string())
            .min_w_0()
            .child(content);
        let Some(url) = piece.link.clone() else {
            return element.into_any_element();
        };
        let editor = editor.clone();
        element
            .cursor_pointer()
            // The row would fold the callout, and the block reveal its source.
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(move |_, window, cx| {
                open_rendered_link(&editor, &url, None, window, cx);
                cx.stop_propagation();
            })
            .into_any_element()
    }
}

impl TitlePiece {
    /// The piece's width in a folded title, and the scale it is drawn at to
    /// be no taller than `row`.
    fn measure(&self, style: &TitleStyle, row: Pixels, window: &Window, cx: &App) -> (Pixels, f32) {
        let key = match &self.content {
            TitleContent::Text { text, runs } => {
                let runs = style.runs(runs, self.link.is_some());
                let line =
                    window
                        .text_system()
                        .shape_line(text.clone(), style.font_size, &runs, None);
                return (line.width().ceil(), 1.);
            }
            TitleContent::Math { key, .. } => key,
        };
        let entry = cx
            .try_global::<MathCache>()
            .and_then(|cache| cache.entries.get(key));
        let Some(MathEntry::Ready {
            baseline_fraction,
            width_em,
            height_em,
            ..
        }) = entry
        else {
            return (style.width(format!("${}$", key.source).into(), window), 1.);
        };
        let layout = InlineMathLayout::new(
            *baseline_fraction,
            *width_em,
            *height_em,
            style.font_size,
            style.look,
            cx,
        );
        let scale = (row / layout.element_height()).min(1.);
        // Layout snaps each formula separately. Accumulating unsnapped
        // widths can leave too much room for the last piece.
        (window.pixel_snap(layout.width * scale), scale)
    }
}

impl TitleStyle {
    fn new(look: Look, weight: Option<FontWeight>, window: &Window, cx: &App) -> Self {
        let markdown_style = block_markdown_style(look, window, cx);
        let mut text = markdown_style.base_text_style;
        if let Some(weight) = weight {
            text.font_weight = weight;
        }
        Self {
            look,
            mark_background: markdown_style.mark_background_color,
            font_size: text.font_size.to_pixels(window.rem_size()),
            text,
            inline_code: markdown_style.inline_code,
            link: markdown_style.link,
        }
    }

    fn width(&self, text: SharedString, window: &Window) -> Pixels {
        let runs = [self.text.to_run(text.len())];
        window
            .text_system()
            .shape_line(text, self.font_size, &runs, None)
            .width()
            .ceil()
    }

    fn runs(&self, runs: &[(Range<usize>, Marks)], is_link: bool) -> Vec<TextRun> {
        runs.iter()
            .map(|(range, marks)| {
                let mut style = self.text.clone();
                if marks.bold {
                    style.font_weight = FontWeight::BOLD;
                }
                if marks.italic {
                    style.font_style = FontStyle::Italic;
                }
                if marks.struck {
                    style.strikethrough = Some(StrikethroughStyle {
                        thickness: gpui::px(1.),
                        color: None,
                    });
                }
                if is_link {
                    style.refine(&self.link);
                }
                if marks.code {
                    style.refine(&self.inline_code);
                }
                if marks.marked {
                    style.background_color = Some(self.mark_background);
                }
                style.to_run(range.len())
            })
            .collect()
    }
}

/// How wide a text is in a table.
#[derive(Clone, Copy, Default)]
pub(crate) struct TextWidths {
    /// On one line.
    pub line: Pixels,
    /// Its longest word or formula.
    pub word: Pixels,
    /// The same, with short units held together.
    pub held: Pixels,
}

pub(crate) fn text_widths(
    look: Look,
    source: &str,
    is_header: bool,
    window: &Window,
    cx: &App,
) -> TextWidths {
    let weight = is_header.then_some(match look {
        Look::Writing => FontWeight::BOLD,
        Look::Reading => TABLE_HEADER_WEIGHT,
    });
    let style = TitleStyle::new(look, weight, window, cx);
    let mut widths = TextWidths::default();
    for piece in title_pieces(source) {
        let TitleContent::Text { text, runs } = &piece.content else {
            let (width, _) = piece.measure(&style, Pixels::MAX, window, cx);
            widths.line += width;
            widths.word = widths.word.max(width);
            widths.held = widths.held.max(width);
            continue;
        };
        let line = window.text_system().shape_line(
            text.clone(),
            style.font_size,
            &style.runs(runs, piece.link.is_some()),
            None,
        );
        widths.line += line.width();
        let longest = |runs: Vec<Range<usize>>| {
            runs.into_iter().fold(gpui::px(0.), |longest, run| {
                longest.max(line.x_for_index(run.end) - line.x_for_index(run.start))
            })
        };
        widths.word = widths.word.max(longest(words(text)));
        widths.held = widths.held.max(longest(unbreakable_runs(text)));
    }
    TextWidths {
        line: widths.line.ceil(),
        word: widths.word.ceil(),
        held: widths.held.ceil(),
    }
}

/// The leading above and below a folded title, which a formula taller than
/// the text may use.
pub(crate) const FOLDED_TITLE_LEADING: gpui::Rems = rems(0.25);

fn folded_row_height(font_size: Pixels, window: &Window, cx: &App) -> Pixels {
    let line_height = theme_settings::ThemeSettings::get_global(cx).line_height();
    font_size * line_height + FOLDED_TITLE_LEADING.to_pixels(window.rem_size()) * 2.
}

/// Stands in for the formula at `index` while the Markdown around it is
/// parsed, so that emphasis can start on one side of it and end on the other.
/// The characters are from the last private use plane, which text never has.
fn formula_placeholder(index: usize) -> Option<char> {
    let offset = u32::try_from(index).ok()?;
    char::from_u32(FIRST_PLACEHOLDER.checked_add(offset)?)
}

const FIRST_PLACEHOLDER: u32 = 0x10_0000;

fn formula_index(character: char) -> Option<usize> {
    usize::try_from(u32::from(character).checked_sub(FIRST_PLACEHOLDER)?).ok()
}

/// A title's text and formulas in order. Neighbouring text is one piece.
pub(crate) fn title_pieces(title: &str) -> Vec<TitlePiece> {
    let text = wikilink_link_text(title);
    let text = cell_text::marks_as_html(&text);
    let mut formulas = Vec::new();
    let mut source = String::with_capacity(text.len());
    let mut cursor = 0;
    for (construct, formula) in cell_math_ranges(&text) {
        let (Some(before), Some(formula), Some(placeholder)) = (
            text.get(cursor..construct.start),
            text.get(formula),
            formula_placeholder(formulas.len()),
        ) else {
            continue;
        };
        source.push_str(before);
        source.push(placeholder);
        formulas.push(MathKey {
            source: SharedString::from(formula.to_string()),
            style: MathStyle::Inline,
        });
        cursor = construct.end;
    }
    source.push_str(text.get(cursor..).unwrap_or_default());

    let mut pieces = Vec::new();
    let mut outer = Vec::new();
    let mut marks = Marks::default();
    let mut link: Option<SharedString> = None;
    let paragraph = as_paragraph(&source);
    let parser = Parser::new_ext(&paragraph, Options::ENABLE_STRIKETHROUGH);
    for event in TextMergeStream::new(parser) {
        match event {
            Event::Start(tag) => {
                outer.push((marks, link.clone()));
                match tag {
                    Tag::Strong => marks.bold = true,
                    Tag::Emphasis => marks.italic = true,
                    Tag::Strikethrough => marks.struck = true,
                    Tag::Link { dest_url, .. } => {
                        link = Some(SharedString::from(dest_url.to_string()))
                    }
                    _ => {}
                }
            }
            Event::End(_) => {
                if let Some(before) = outer.pop() {
                    (marks, link) = before;
                }
            }
            Event::Code(code) => {
                let marks = Marks {
                    code: true,
                    ..marks
                };
                push_title_text(&mut pieces, &code, marks, &link, &formulas);
            }
            Event::Text(text) if link.is_none() && text.contains("://") => {
                let mut url = None;
                for (range, event) in parse_links_only(&text) {
                    match event {
                        MarkdownEvent::Start(MarkdownTag::Link { dest_url, .. }) => {
                            url = Some(dest_url)
                        }
                        MarkdownEvent::End(_) => url = None,
                        _ => {
                            let text = text.get(range).unwrap_or_default();
                            push_title_text(&mut pieces, text, marks, &url, &formulas);
                        }
                    }
                }
            }
            Event::InlineHtml(tag) if tag.as_ref() == "<mark>" => marks.marked = true,
            Event::InlineHtml(tag) if tag.as_ref() == "</mark>" => marks.marked = false,
            Event::Text(text) | Event::InlineHtml(text) => {
                push_title_text(&mut pieces, &text, marks, &link, &formulas);
            }
            _ => {}
        }
    }
    pieces
}

/// Adds `text`, with the formulas its placeholders stand for.
fn push_title_text(
    pieces: &mut Vec<TitlePiece>,
    text: &str,
    marks: Marks,
    link: &Option<SharedString>,
    formulas: &[MathKey],
) {
    let mut rest = text;
    while let Some((index, placeholder, key)) =
        rest.char_indices().find_map(|(index, character)| {
            let key = formulas.get(formula_index(character)?)?;
            Some((index, character, key))
        })
    {
        let (before, after) = rest.split_at(index);
        push_plain_text(pieces, before, marks, link);
        pieces.push(TitlePiece {
            content: TitleContent::Math {
                key: key.clone(),
                marked: marks.marked,
            },
            link: link.clone(),
        });
        rest = after.strip_prefix(placeholder).unwrap_or_default();
    }
    push_plain_text(pieces, rest, marks, link);
}

fn push_plain_text(
    pieces: &mut Vec<TitlePiece>,
    added: &str,
    marks: Marks,
    link: &Option<SharedString>,
) {
    if added.is_empty() {
        return;
    }
    if let Some(TitlePiece {
        content: TitleContent::Text { text, runs },
        link: last_link,
    }) = pieces.last_mut()
        && last_link == link
    {
        let start = text.len();
        *text = SharedString::from(format!("{text}{added}"));
        runs.push((start..text.len(), marks));
        return;
    }
    pieces.push(TitlePiece {
        content: TitleContent::Text {
            text: SharedString::from(added.to_string()),
            runs: vec![(0..added.len(), marks)],
        },
        link: link.clone(),
    });
}

/// Groups the pieces so that a line can end after any space and nowhere else.
/// The text after a formula then continues on the formula's line, and a comma
/// stays with the formula before it.
pub(crate) fn title_words(pieces: Vec<TitlePiece>) -> Vec<Vec<TitlePiece>> {
    let mut words = Vec::new();
    let mut word = Vec::new();
    let mut after_space = false;
    for piece in pieces {
        let TitleContent::Text { text, runs } = &piece.content else {
            if after_space {
                words.push(std::mem::take(&mut word));
            }
            after_space = false;
            word.push(piece);
            continue;
        };
        let mut start = 0;
        for part in text.split_inclusive(' ') {
            if after_space && part != " " {
                words.push(std::mem::take(&mut word));
            }
            after_space = part.ends_with(' ');
            let end = start + part.len();
            word.push(TitlePiece {
                content: TitleContent::Text {
                    text: SharedString::from(part.to_string()),
                    runs: runs
                        .iter()
                        .filter_map(|(range, marks)| {
                            let run = range.start.max(start)..range.end.min(end);
                            (run.start < run.end)
                                .then(|| (run.start - start..run.end - start, *marks))
                        })
                        .collect(),
                },
                link: piece.link.clone(),
            });
            start = end;
        }
    }
    words.push(word);
    words
}

/// Escapes what would open a list, a heading or another block, since a title
/// such as `2. **Second** step` is one line of text.
pub(crate) fn as_paragraph(text: &str) -> Cow<'_, str> {
    if matches!(Parser::new(text).next(), Some(Event::Start(Tag::Paragraph))) {
        return Cow::Borrowed(text);
    }
    let digits = text.len()
        - text
            .trim_start_matches(|character: char| character.is_ascii_digit())
            .len();
    let (number, marker) = text.split_at(digits);
    Cow::Owned(format!("{number}\\{marker}"))
}
