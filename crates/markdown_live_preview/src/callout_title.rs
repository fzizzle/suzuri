//! The title line of a callout, with its formulas and inline Markdown drawn.

use super::*;

pub(crate) struct CalloutTitle {
    /// As written, which is how the debug selectors name the callout.
    pub(crate) source: SharedString,
    selector: SharedString,
    pieces: Vec<CellPiece>,
}

impl CalloutTitle {
    /// Adds the title's formulas to `math`, which the caller has typeset.
    pub(crate) fn new(title: &str, math: &mut Vec<MathKey>, cx: &mut App) -> Self {
        let text = wikilink_link_text(title);
        let pieces = split_cell_math(&text)
            .into_iter()
            .map(|segment| match segment {
                CellSegment::Text {
                    text,
                    space_before,
                    space_after,
                } => CellPiece::Text {
                    markdown: title_markdown(text, cx),
                    space_before,
                    space_after,
                },
                CellSegment::Math(source) => {
                    let key = MathKey {
                        source: SharedString::from(source.to_string()),
                        style: MathStyle::Inline,
                    };
                    math.push(key.clone());
                    CellPiece::Math(key)
                }
            })
            .collect();
        Self {
            source: SharedString::from(title.to_string()),
            selector: SharedString::from(format!("mdlp-callout-title-{title}")),
            pieces,
        }
    }

    /// Clicking the text moves the cursor to `reveal_on_click`, when given.
    /// Otherwise the click is left to the row the title is in.
    pub(crate) fn render(
        &self,
        color: Hsla,
        bold: bool,
        editor: &WeakEntity<Editor>,
        reveal_on_click: Option<Anchor>,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let markdown_element = |markdown: &Entity<Markdown>| {
            let parsed = markdown.read(cx);
            let source = parsed.source();
            // Markdown draws nothing until it is parsed, which would blink the
            // title each time a callout is folded or opened.
            if !has_inline_markup(source) || parsed.is_parsing() {
                return div().child(source.clone()).into_any_element();
            }
            let mut style = block_markdown_style(window, cx);
            style.height_is_multiple_of_line_height = true;
            style.base_text_style.color = color;
            style.container_style.text.color = Some(color);
            if bold {
                style.base_text_style.font_weight = FontWeight::BOLD;
                style.container_style.text.font_weight = Some(FontWeight::BOLD);
            }
            // Selecting text in a title is of no use, and would take the
            // click that folds the callout.
            style.prevent_mouse_interaction = !has_link(source);
            let link_editor = editor.clone();
            let reveal_editor = editor.clone();
            MarkdownElement::new(markdown.clone(), style)
                .on_url_click(move |url, window, cx| {
                    open_rendered_link(&link_editor, &url, None, window, cx);
                    cx.stop_propagation();
                })
                .on_source_click(move |_, _, window, cx| {
                    if let Some(start) = reveal_on_click {
                        reveal_source_on_mouse_down(reveal_editor.clone(), start)(
                            &MouseDownEvent::default(),
                            window,
                            cx,
                        );
                    }
                    true
                })
                .into_any_element()
        };
        div()
            .min_w_0()
            .font(note_font(cx))
            .when(bold, |this| this.font_weight(FontWeight::BOLD))
            .text_color(color)
            .child(render_cell_pieces(
                self.selector.clone(),
                &self.pieces,
                color,
                &markdown_element,
            ))
            .into_any_element()
    }
}

/// A note can hold hundreds of callouts, and few titles have any markup, so
/// only those are parsed.
fn title_markdown(text: &str, cx: &mut App) -> Entity<Markdown> {
    let has_markup = has_inline_markup(text);
    let source = if has_markup {
        as_paragraph(text)
    } else {
        Cow::Borrowed(text)
    };
    let source = SharedString::from(source.into_owned());
    cx.new(|cx| {
        Markdown::new_with_options(
            source,
            None,
            None,
            markdown::MarkdownOptions {
                defer_parsing: !has_markup,
                ..Default::default()
            },
            cx,
        )
    })
}

fn has_inline_markup(text: &str) -> bool {
    text.contains(['*', '_', '`', '~', '^', '[', '<', '&', '\\']) || text.contains("://")
}

fn has_link(text: &str) -> bool {
    text.contains("](") || text.contains("://")
}

/// Escapes what would open a list, a heading or another block, since a title
/// such as `2. **Second** step`, or the ` - why` after a formula, is one line
/// of text.
pub(crate) fn as_paragraph(text: &str) -> Cow<'_, str> {
    let first = pulldown_cmark::Parser::new(text).next();
    if matches!(
        first,
        Some(pulldown_cmark::Event::Start(pulldown_cmark::Tag::Paragraph))
    ) {
        return Cow::Borrowed(text);
    }
    let digits = text.len()
        - text
            .trim_start_matches(|character: char| character.is_ascii_digit())
            .len();
    let (number, marker) = text.split_at(digits);
    Cow::Owned(format!("{number}\\{marker}"))
}
