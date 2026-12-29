//! Words and formulas for a [`PageLayer`](crate::PageLayer), drawn as the note
//! draws its own.

use crate::{
    LivePreviewAddon,
    formula_ink::FormulaInk,
    formulas::{
        InlineMathLayout, MathCache, MathEntry, MathKey, at_editor_font_size, update_math_requests,
    },
    page_layer::{LayerOwner, TextColumn},
    question_strip::{self, Piece, PieceStyle, Word, WordWriter, draw_words},
    still_page::FormulaDrawing,
};
use editor::Editor;
use gpui::{App, Context, Empty, Font, Hsla, SharedString, Window};
use math_render::MathStyle;
use ui::prelude::*;

/// A piece of what is said about a note, with the formulas already told apart
/// from the words.
#[derive(Clone, Debug, PartialEq)]
pub enum TextPart {
    /// Drawn as it is, also where it would mean something in Markdown.
    Text(SharedString),
    /// LaTeX, without its dollars.
    Formula(SharedString),
}

/// Text that flows with its formulas in it. Build it when the text changes,
/// and not on every frame.
#[derive(Clone)]
pub struct FormulaText {
    pub(crate) words: Vec<Word>,
}

impl FormulaText {
    pub fn new(parts: &[TextPart]) -> Self {
        let mut writer = WordWriter::default();
        for part in parts {
            match part {
                TextPart::Text(text) => writer.write(text, PieceStyle::default()),
                TextPart::Formula(latex) => {
                    if let Some(key) = math_key(latex, MathStyle::Inline) {
                        writer.push(Piece::Math(key));
                    }
                }
            }
        }
        Self {
            words: writer.words,
        }
    }

    /// A paragraph or a table cell as the note has it: bold and italic words and
    /// formulas are drawn, and a link is its words.
    pub fn from_markdown(markdown: &str) -> Self {
        let has_marks = |character: char| "*_`$[<=~\\&!#|".contains(character);
        if !markdown.contains(has_marks) {
            // A dash or a number alone would be the start of a list.
            return Self::new(&[TextPart::Text(markdown.to_string().into())]);
        }
        Self {
            words: question_strip::words(markdown),
        }
    }

    /// As [`Self::from_markdown`], but every word: a long line is not cut short.
    pub fn from_markdown_whole(markdown: &str) -> Self {
        Self {
            words: question_strip::all_words(markdown),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    pub fn word_count(&self) -> usize {
        self.words.len()
    }

    /// The first `count` words, with an ellipsis for the others.
    pub fn cut_after(&self, count: usize) -> Self {
        Self {
            words: question_strip::cut_after(&self.words, count).into_owned(),
        }
    }

    /// The words over as many rows as they need, in an element with this font
    /// and size. The font should be [`TextColumn::font`] or its italic, because
    /// formulas and words are put on the baseline of that one. The formulas are
    /// LaTeX until [`set_layer_formulas`] has had them typeset.
    pub fn render(
        &self,
        column: TextColumn,
        font: &Font,
        font_size: Pixels,
        color: Hsla,
        word_gap: Pixels,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        self.words_of(column, font, font_size, color, word_gap, window, cx)
            .into_any_element()
    }

    /// As [`Self::render`], with each row in the middle of the element.
    pub fn render_centred(
        &self,
        column: TextColumn,
        font: &Font,
        font_size: Pixels,
        color: Hsla,
        word_gap: Pixels,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        self.words_of(column, font, font_size, color, word_gap, window, cx)
            .justify_center()
            .into_any_element()
    }

    fn words_of(
        &self,
        column: TextColumn,
        font: &Font,
        font_size: Pixels,
        color: Hsla,
        word_gap: Pixels,
        window: &Window,
        cx: &App,
    ) -> gpui::Div {
        draw_words(
            &self.words,
            column.look,
            font,
            font_size,
            color,
            word_gap,
            window,
            cx,
        )
        .text_color(color)
    }

    /// The formulas of the text, for typesetting them before they are drawn.
    pub fn math_keys(&self) -> impl Iterator<Item = &MathKey> {
        self.words.iter().flatten().filter_map(|piece| match piece {
            Piece::Math(key) => Some(key),
            Piece::Text { .. } => None,
        })
    }
}

fn math_key(latex: &str, style: MathStyle) -> Option<MathKey> {
    let source = latex.trim();
    (!source.is_empty()).then(|| MathKey {
        source: source.to_string().into(),
        style,
    })
}

/// A formula as the text of a note draws it, in a colour of its own. In the middle of its line it
/// lies on the one that is there. `None` until it is typeset.
pub fn formula_in_text(
    latex: &str,
    column: TextColumn,
    font_size: Pixels,
    color: Hsla,
    cx: &App,
) -> Option<AnyElement> {
    let key = math_key(latex, MathStyle::Inline)?;
    let MathEntry::Ready {
        ink,
        baseline_fraction,
        width_em,
        height_em,
        ..
    } = cx.try_global::<MathCache>()?.entries.get(&key)?
    else {
        return None;
    };
    let look = column.look;
    let layout = InlineMathLayout::new(
        *baseline_fraction,
        *width_em,
        *height_em,
        font_size,
        look,
        cx,
    );
    let drawing = ink.element(color, cx).h(layout.height).w(layout.width);
    let formula = div()
        .flex_none()
        .h(layout.element_height())
        .w(layout.width)
        .pt(layout.pad_top)
        .pb(layout.pad_bottom)
        .child(drawing);
    Some(formula.into_any_element())
}

/// The key under which [`display_formula`] typesets `latex`, for
/// [`PieceFormulas`](crate::PieceFormulas) to ask for it.
pub fn display_key(latex: &str) -> Option<MathKey> {
    math_key(latex, MathStyle::Display)
}

/// A formula on its own line, its LaTeX until [`set_layer_formulas`] has had it
/// typeset. It has the size that formulas have in text of the element around
/// it, or less if it would be wider than that element.
pub fn display_formula(latex: &SharedString, column: TextColumn, color: Hsla) -> AnyElement {
    let Some(key) = math_key(latex, MathStyle::Display) else {
        return Empty.into_any_element();
    };
    at_editor_font_size(move |font_size, cx| {
        match cx
            .try_global::<MathCache>()
            .and_then(|cache| cache.entries.get(&key))
        {
            Some(MathEntry::Ready {
                ink,
                width_em,
                height_em,
                numbers,
                ..
            }) => {
                let width_em = &numbers.map_or(*width_em, |numbers| numbers.right_em);
                let drawing = FormulaDrawing {
                    ink: ink.clone(),
                    width_em: *width_em,
                    height_em: *height_em,
                    numbers: None,
                };
                drawing
                    .element(font_size, column.look, Pixels::MAX, color, cx)
                    .debug_selector(|| "mdlp-layer-formula".into())
                    .h_auto()
                    .max_w_full()
                    .aspect_ratio(width_em / height_em.max(0.01))
                    .into_any_element()
            }
            _ => div()
                .debug_selector(|| "mdlp-layer-latex".into())
                .max_w_full()
                .text_color(color)
                .child(key.source)
                .into_any_element(),
        }
    })
    .into_any_element()
}

/// The sizes of formulas in shares of the font size, with `None` for each that
/// is still LaTeX.
#[derive(Debug, Default, PartialEq)]
pub struct FormulaSizes(Vec<Option<[f32; 3]>>);

impl FormulaSizes {
    /// None of them is still LaTeX.
    pub fn are_known(&self) -> bool {
        self.0.iter().all(Option::is_some)
    }
}

/// Compare it with what it was before: as long as it is the same, text with
/// these formulas in it needs no other room.
pub fn formula_sizes(texts: &[&FormulaText], display: &[SharedString], cx: &App) -> FormulaSizes {
    let Some(cache) = cx.try_global::<MathCache>() else {
        return FormulaSizes::default();
    };
    let size = |key: &MathKey| match cache.entries.get(key) {
        Some(MathEntry::Ready {
            baseline_fraction,
            width_em,
            height_em,
            numbers,
            ..
        }) => {
            let width_em = numbers.map_or(*width_em, |numbers| numbers.right_em);
            Some([*baseline_fraction, width_em, *height_em])
        }
        _ => None,
    };
    let in_text = texts.iter().flat_map(|text| text.math_keys().map(size));
    let display = display
        .iter()
        .filter_map(|latex| math_key(latex, MathStyle::Display));
    FormulaSizes(in_text.chain(display.map(|key| size(&key))).collect())
}

/// A formula as it has been typeset, for a layer that moves it.
pub struct CachedFormula {
    pub ink: FormulaInk,
    /// Its size in shares of the font size, before [`formula_scale`] is applied.
    ///
    /// [`formula_scale`]: crate::reading::measures::formula_scale
    pub width_em: f32,
    pub height_em: f32,
}

/// `None` for a formula on a line of its own that has not been typeset. Asks for
/// nothing: that is what [`set_layer_formulas`] is for.
pub fn cached_display_formula(latex: &str, cx: &App) -> Option<CachedFormula> {
    let key = math_key(latex, MathStyle::Display)?;
    match cx.try_global::<MathCache>()?.entries.get(&key)? {
        MathEntry::Ready {
            ink,
            width_em,
            height_em,
            numbers,
            ..
        } => Some(CachedFormula {
            ink: ink.clone(),
            width_em: numbers.map_or(*width_em, |numbers| numbers.right_em),
            height_em: *height_em,
        }),
        _ => None,
    }
}

/// Tells the note which formulas the layer of `owner` shows, inside text and on
/// lines of their own, so that they are typeset and kept. Replaces the last set
/// of that owner. Call it when they change, and not from
/// [`PageLayer::draw`](crate::PageLayer::draw).
pub fn set_layer_formulas(
    editor: &mut Editor,
    owner: LayerOwner,
    texts: &[&FormulaText],
    display: &[SharedString],
    cx: &mut Context<Editor>,
) {
    let Some(addon) = editor
        .addon_mut::<LivePreviewAddon>()
        .filter(|addon| addon.callout.is_none())
    else {
        return;
    };
    addon.layer_formulas.retain(|(of, _)| *of != owner);
    addon.layer_formulas.extend(
        texts
            .iter()
            .flat_map(|text| text.math_keys().cloned())
            .chain(
                display
                    .iter()
                    .filter_map(|latex| math_key(latex, MathStyle::Display)),
            )
            .map(|key| (owner, key)),
    );
    // The next pass over the note drops those of the set before.
    let mut math_keys = addon.math_keys.clone();
    math_keys.extend(addon.layer_formulas.iter().map(|(_, key)| key.clone()));
    update_math_requests(editor, math_keys, cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(markdown: &str) -> String {
        let words = FormulaText::from_markdown(markdown).words;
        let word = |word: &Word| {
            word.iter()
                .map(|piece| match piece {
                    Piece::Text { text, .. } => text.as_ref(),
                    Piece::Math(_) => "$",
                })
                .collect::<String>()
        };
        words.iter().map(word).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn test_a_footnote_mark_is_not_among_the_words() {
        assert_eq!(seen("The part:[^sz-ask-1][^sz-ask-2]"), "The part:");
        assert_eq!(
            seen("Loads[^1] on $x$[^a note] stay."),
            "Loads on $[^a note] stay."
        );
        // What only looks like one.
        assert_eq!(seen("Write `[^1]` or \\[^2] so."), "Write [^1] or [^2] so.");
    }
}
