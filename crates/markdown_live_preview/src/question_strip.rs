//! The question a note is working on, kept at the top of the text once it has
//! scrolled away, or a question asked again, at the foot. The strip is drawn
//! over the page, so nothing moves when it comes or goes.

use std::{borrow::Cow, ops::RangeInclusive};

use editor::{
    Bias, DisplayPoint, SelectionEffects, SoftWrap, TextOverlayContext, display_map::DisplayRow,
    scroll::Autoscroll,
};
use gpui::{ClickEvent, px};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

use super::*;
use crate::callout_title::Marks;

actions!(
    markdown,
    [
        /// Keeps the question being worked on at the top of the current note, or stops keeping it there.
        TogglePinnedQuestion
    ]
);

const STRIP_ROWS: f32 = 3.;
const STRIP_BORDER: Pixels = px(1.);

/// More than three rows of a wide window hold.
const MAX_WORDS: usize = 240;

/// The scroll position is snapped to whole pixels, so a row that is just out
/// of view can still count as very slightly visible.
const ROW_TOLERANCE: f64 = 0.05;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Question {
    /// Where the question stands in the note.
    pub source: Range<usize>,
    /// Its Markdown, without `>` and the `[!question]` line's syntax.
    pub text: String,
    /// Where the work on it ends.
    pub scope_end: usize,
}

#[derive(Clone)]
pub(crate) enum Strip {
    PinnedQuestion(Question),
    /// A question the reader once asked about a line of the note. It shows
    /// wherever the page is scrolled to and wherever the cursor is, since a
    /// note opens with both at its top.
    AskedAgain {
        question: SharedString,
        line: Anchor,
        /// What the line said, without the space around it.
        line_text: SharedString,
    },
}

impl Strip {
    fn text(&self) -> Cow<'_, str> {
        match self {
            Self::PinnedQuestion(question) => Cow::Borrowed(&question.text),
            Self::AskedAgain { question, .. } => Cow::Owned(format!("You asked: {question}")),
        }
    }
}

/// The strip's part of [`LivePreviewAddon`].
#[derive(Default)]
pub(crate) struct QuestionStrip {
    /// Set by `TogglePinnedQuestion`; falls back to the setting.
    pinned_override: Option<bool>,
    /// In the order they are worked on. A question whose parts are worked on
    /// under headings of their own is here once for each.
    pub(crate) questions: Vec<Question>,
    /// Shown in place of a pinned question.
    pub(crate) asked_again: Option<Strip>,
    /// What to draw for each text the strip can show.
    words: HashMap<String, Vec<Word>>,
    /// The text of the pinned question that was drawn last.
    drawn: Option<String>,
    /// How much of the top of the page is under a pinned question now.
    covered: Pixels,
}

impl QuestionStrip {
    fn is_pinned(&self, cx: &App) -> bool {
        self.pinned_override
            .unwrap_or_else(|| MarkdownLivePreviewSettings::get_global(cx).pinned_question)
    }

    /// The formulas of what the strip shows, and not of every question it has
    /// yet to show, which would typeset and keep a large part of the note.
    pub(crate) fn math_keys(&self) -> impl Iterator<Item = &MathKey> {
        let words_of = |text: &str| self.words.get(text);
        let asked = self.asked_again.as_ref().map(Strip::text);
        [self.drawn.as_deref(), asked.as_deref()]
            .map(|text| text.and_then(words_of))
            .into_iter()
            .flatten()
            .flatten()
            .flatten()
            .filter_map(|piece| match piece {
                Piece::Math(key) => Some(key),
                Piece::Text { .. } => None,
            })
    }
}

pub(crate) fn attach(editor: &mut Editor, cx: &mut Context<Editor>) -> Subscription {
    let weak_editor = cx.weak_entity();
    editor.set_text_overlay(
        Some(Rc::new({
            let weak_editor = weak_editor.clone();
            move |context, window, cx| {
                let editor = weak_editor.upgrade()?;
                sheet::keep_piece_in_view(&editor, window, cx);
                let mut covered = px(0.);
                let strip = render(&editor, context, &mut covered, window, cx);
                editor.update(cx, |editor, _| {
                    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                        addon.question_strip.covered = covered;
                    }
                });
                strip
            }
        })),
        cx,
    );
    editor.register_action::<TogglePinnedQuestion>(move |_, _window, cx| {
        weak_editor
            .update(cx, |editor, cx| {
                if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                    let pinned = addon.question_strip.is_pinned(cx);
                    addon.question_strip.pinned_override = Some(!pinned);
                }
                recompute(editor, cx);
            })
            .log_err();
    })
}

/// Finds the note's questions again, so that drawing a frame only looks one up.
/// Call it after the markers are computed and before the decorations are
/// applied, which is when formulas are asked for.
pub(crate) fn refresh(editor: &mut Editor, cx: &mut Context<Editor>) {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return;
    };
    let strip = &addon.question_strip;
    let questions = if addon.markers.is_some() && addon.callout.is_none() && strip.is_pinned(cx) {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let hidden = addon
            .markers
            .as_ref()
            .map(|markers| markers.hidden_offsets(&snapshot))
            .unwrap_or_default();
        let mut questions = questions_by_part(&comments::blank_ranges(&snapshot.text(), &hidden));
        // A gap in place of a comment could split a word or undo its emphasis.
        for question in &mut questions {
            question
                .text
                .retain(|character| character != comments::BLANKED);
        }
        questions
    } else {
        Vec::new()
    };
    let words = questions
        .iter()
        .map(|question| Cow::Borrowed(question.text.as_str()))
        .chain(strip.asked_again.iter().map(Strip::text))
        .map(|text| (text.to_string(), words(&text)))
        .collect();
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.question_strip.questions = questions;
        addon.question_strip.words = words;
    }
}

/// Shows a question about a line in the strip, or puts it away with `None`.
pub(crate) fn show_asked_again(
    editor: &mut Editor,
    asked: Option<Strip>,
    cx: &mut Context<Editor>,
) {
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    addon.question_strip.asked_again = asked;
    refresh(editor, cx);
    apply_decorations(editor, cx);
    cx.notify();
}

fn render(
    editor: &Entity<Editor>,
    context: &TextOverlayContext,
    covered: &mut Pixels,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let strip = editor.update(cx, |editor, cx| strip_at(editor, context.top_row, cx))?;
    let words = editor
        .read(cx)
        .addon::<LivePreviewAddon>()?
        .question_strip
        .words
        .get(strip.text().as_ref())
        .filter(|words| !words.is_empty())?;
    let soft_wrap = editor.read(cx).soft_wrap_mode(cx);
    let on_click = {
        let editor = editor.downgrade();
        let strip = strip.clone();
        move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            editor
                .update(cx, |editor, cx| go_to(editor, &strip, window, cx))
                .log_err();
        }
    };
    let border = match &strip {
        Strip::PinnedQuestion(_) => Edge::Bottom,
        Strip::AskedAgain { .. } => Edge::Top,
    };
    let look = Look::of(editor.read(cx));
    let is_in_column = editor.read(cx).page_column(cx).is_some();
    let mut element = draw(
        words,
        look,
        soft_wrap,
        is_in_column,
        border,
        on_click,
        context,
        window,
        cx,
    );
    let question = match &strip {
        // A note opens at its top with the cursor there, so at the foot this
        // one is clear of both.
        Strip::AskedAgain { .. } => {
            return Some(
                v_flex()
                    .size_full()
                    .justify_end()
                    .child(element)
                    .into_any_element(),
            );
        }
        Strip::PinnedQuestion(question) => question,
    };
    typeset_formulas(editor, &question.text, cx);

    let height = element
        .layout_as_root(context.text_bounds.size.into(), window, cx)
        .height;
    // The row right below the strip is clear of it, give or take rounding.
    let covers_cursor = context
        .cursor_y
        .filter(|_| !look.is_reading())
        .is_some_and(|cursor_y| height - STRIP_BORDER - cursor_y > px(0.5));
    if covers_cursor {
        return None;
    }
    *covered = height;
    Some(element)
}

/// How much of the top of the page was under a pinned question when it was drawn last.
pub(crate) fn covered(editor: &Editor) -> Pixels {
    editor
        .addon::<LivePreviewAddon>()
        .map_or(px(0.), |addon| addon.question_strip.covered)
}

/// How much of a page of which `top_row` is the first row is under the strip, or how much could
/// be if that question has not been drawn yet.
pub(crate) fn covered_at(
    editor: &mut Editor,
    top_row: f64,
    line_height: Pixels,
    cx: &mut Context<Editor>,
) -> Pixels {
    let Some(strip) = strip_at(editor, top_row, cx) else {
        return px(0.);
    };
    let drawn = editor
        .addon::<LivePreviewAddon>()
        .map(|addon| &addon.question_strip)
        .filter(|drawn| drawn.covered > px(0.) && drawn.drawn.as_deref() == Some(&*strip.text()));
    drawn.map_or(line_height * STRIP_ROWS + STRIP_BORDER, |drawn| {
        drawn.covered
    })
}

/// Asks for the formulas of a question the strip has started to show. They are
/// drawn as LaTeX until they come.
fn typeset_formulas(editor: &Entity<Editor>, question: &str, cx: &mut App) {
    let is_drawn = editor
        .read(cx)
        .addon::<LivePreviewAddon>()
        .is_none_or(|addon| addon.question_strip.drawn.as_deref() == Some(question));
    if is_drawn {
        return;
    }
    let editor = editor.downgrade();
    let question = question.to_string();
    cx.defer(move |cx| {
        editor
            .update(cx, |editor, cx| {
                let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
                    return;
                };
                addon.question_strip.drawn = Some(question);
                // The next pass drops those of the question before it.
                let mut math_keys = addon.math_keys.clone();
                math_keys.extend(addon.question_strip.math_keys().cloned());
                update_math_requests(editor, math_keys, cx);
            })
            .log_err();
    });
}

/// The most the strip can take up.
fn strip_height(context: &TextOverlayContext) -> Pixels {
    context.line_height * STRIP_ROWS + STRIP_BORDER
}

/// What the strip shows while `top_row` is the first visible row.
fn strip_at(editor: &mut Editor, top_row: f64, cx: &mut Context<Editor>) -> Option<Strip> {
    let addon = editor.addon::<LivePreviewAddon>()?;
    let strip = &addon.question_strip;
    if strip.asked_again.is_some() && addon.markers.is_some() {
        return strip.asked_again.clone();
    }
    if strip.questions.is_empty() {
        return None;
    }

    let snapshot = editor.display_snapshot(cx);
    let buffer = snapshot.buffer_snapshot();
    let top = DisplayPoint::new(
        DisplayRow((top_row + ROW_TOLERANCE) as u32).min(snapshot.max_point().row()),
        0,
    );
    // Anywhere in a widget this is the widget's first line, so a question is in
    // view until all of the widget it is drawn in has gone.
    let top = snapshot.display_point_to_point(top, Bias::Left);
    let strip = &editor.addon::<LivePreviewAddon>()?.question_strip;
    let question = question_at(&strip.questions, top.to_offset(buffer).0)?;
    let last_row = clipped(question.source.end, buffer).to_point(buffer).row;
    (top.row > last_row).then(|| Strip::PinnedQuestion(question.clone()))
}

/// An offset from the last pass over the note, which an edit may have made
/// invalid for the moment until the next one.
fn clipped(offset: usize, buffer: &MultiBufferSnapshot) -> MultiBufferOffset {
    buffer.clip_offset(MultiBufferOffset(offset).min(buffer.len()), Bias::Left)
}

pub(crate) fn go_to(
    editor: &mut Editor,
    strip: &Strip,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let buffer = editor.buffer().read(cx).snapshot(cx);
    let (offset, autoscroll) = match strip {
        Strip::PinnedQuestion(question) => {
            (clipped(question.source.start, &buffer), Autoscroll::top())
        }
        Strip::AskedAgain { line, .. } => (line.to_offset(&buffer), Autoscroll::center()),
    };
    window.focus(&editor.focus_handle(cx), cx);
    if matches!(strip, Strip::PinnedQuestion(_))
        && reading::jump_to(editor, offset, true, window, cx)
    {
        return;
    }
    let is_folded = editor
        .display_snapshot(cx)
        .folds_in_range(offset..offset)
        .next()
        .is_some();
    if is_folded {
        editor.unfold_ranges(&[offset..offset], true, false, cx);
    }
    editor.change_selections(
        SelectionEffects::scroll(autoscroll),
        window,
        cx,
        |selections| selections.select_ranges([offset..offset]),
    );
    if is_folded {
        // Unfolding takes away the widgets in its way.
        apply_decorations(editor, cx);
    }
    // Without a sheet the cursor opens the callout it is in.
    let is_asked_again = matches!(strip, Strip::AskedAgain { .. });
    let is_covered = is_asked_again
        || editor
            .addon::<LivePreviewAddon>()
            .is_some_and(|addon| addon.sheet.is_some());
    if is_covered {
        let row = offset.to_point(&buffer).row;
        // The answer may be in the same callout, where no sheet can cover it.
        unfold_callouts_around(editor, row, is_asked_again, window, cx);
    }
    if let Strip::AskedAgain { line, .. } = strip {
        ask_again::cover_answer(editor, *line, window, cx);
    }
}

// --- Drawing ---

/// The side of the strip that the page is on.
enum Edge {
    Top,
    Bottom,
}

#[allow(clippy::too_many_arguments)]
fn draw(
    words: &[Word],
    look: Look,
    soft_wrap: SoftWrap,
    is_in_column: bool,
    border: Edge,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    context: &TextOverlayContext,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let font = look.font(cx);
    let font_size = window.text_style().font_size.to_pixels(window.rem_size());
    let font_id = window.text_system().resolve_font(&font);
    let em = window.text_system().em_layout_width(font_id, font_size);
    let space = window.text_system().layout_width(font_id, font_size, ' ');
    // The editor wraps lines two characters short of its edge, and those in a column at its end.
    let right_margin = if is_in_column {
        context.margin
    } else {
        em * 2.
    };
    let mut text_width = context.text_bounds.size.width - context.margin - right_margin;
    if let SoftWrap::Bounded(columns) = soft_wrap {
        text_width = text_width.min(em * columns as f32);
    }
    let colors = cx.theme().colors();
    let color = colors.text_muted;

    div()
        .id("mdlp-question-strip")
        .debug_selector(|| "mdlp-question-strip".into())
        .w(context.text_bounds.size.width)
        .max_h(strip_height(context))
        .overflow_hidden()
        .pl(context.margin)
        // A see-through theme must not let the page show through the strip.
        .bg(Hsla {
            a: 1.,
            ..colors.editor_background
        })
        .map(|this| match border {
            Edge::Top => this.border_t(STRIP_BORDER),
            Edge::Bottom => this.border_b(STRIP_BORDER),
        })
        .border_color(colors.border_variant)
        .font(font)
        .line_height(context.line_height)
        .text_color(color)
        .cursor_pointer()
        .block_mouse_except_scroll()
        .on_click(on_click)
        .child(
            h_flex()
                .flex_wrap()
                .w(text_width.max(px(0.)))
                .gap_x(space)
                .children(words.iter().map(|word| {
                    h_flex().flex_none().whitespace_nowrap().children(
                        word.iter()
                            .map(|piece| draw_piece(piece, look, color, font_size, window, cx)),
                    )
                })),
        )
        .into_any_element()
}

fn draw_piece(
    piece: &Piece,
    look: Look,
    color: Hsla,
    font_size: Pixels,
    window: &Window,
    cx: &App,
) -> AnyElement {
    match piece {
        Piece::Text { text, style } => {
            let marks = Marks {
                bold: style.bold,
                italic: style.italic,
                code: style.code,
                struck: false,
            };
            let font = level_text::font_with(&look.font(cx), marks, look, cx);
            level_text::on_baseline(
                div()
                    .font(font.clone())
                    .child(text.clone())
                    .into_any_element(),
                text,
                &[font],
                font_size,
                look,
                window,
                cx,
            )
        }
        Piece::Math(key) => {
            let key = key.clone();
            at_editor_font_size(move |font_size, cx| {
                match cx
                    .try_global::<MathCache>()
                    .and_then(|cache| cache.entries.get(&key))
                {
                    Some(MathEntry::Ready {
                        svg: document,
                        baseline_fraction,
                        width_em,
                        height_em,
                        ..
                    }) => {
                        let layout = InlineMathLayout::new(
                            *baseline_fraction,
                            *width_em,
                            *height_em,
                            font_size,
                            look,
                            cx,
                        );
                        div()
                            .pt(layout.pad_top)
                            .pb(layout.pad_bottom)
                            .child(
                                svg()
                                    .data(document)
                                    .text_color(color)
                                    .h(layout.height)
                                    .w(layout.width),
                            )
                            .into_any_element()
                    }
                    _ => div()
                        .child(SharedString::from(format!("${}$", key.source)))
                        .into_any_element(),
                }
            })
            .into_any_element()
        }
    }
}

// --- Finding questions ---

struct Heading<'a> {
    start: usize,
    end: usize,
    level: usize,
    title: &'a str,
}

struct QuestionCallout {
    source: Range<usize>,
    text: String,
    /// Where the outermost quote around it starts, which is its own start
    /// unless it is inside another callout.
    quote_start: usize,
}

struct Outline<'a> {
    headings: Vec<Heading<'a>>,
    callouts: Vec<QuestionCallout>,
}

fn outline(text: &str) -> Outline<'_> {
    let mut outline = Outline {
        headings: Vec::new(),
        callouts: Vec::new(),
    };
    let body = without_properties(text);
    let mut offset = text.len() - body.len();
    // With how deep in quotes it is.
    let mut fence: Option<(usize, &str)> = None;
    let mut quote_start = None;
    let mut lines = body.split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        let start = offset;
        offset += line.len();
        let line = line.trim_end();
        if let Some((fence_depth, open)) = fence {
            let (depth, code) = unquoted(line, fence_depth);
            // A code block ends with the quote it is in, closed or not.
            if depth == fence_depth {
                if fence_marker(code).is_some_and(|close| {
                    close.starts_with(open) && close.len() == code.trim_start().len()
                }) {
                    fence = None;
                }
                continue;
            }
            fence = None;
        }

        let (depth, content) = unquoted(line, usize::MAX);
        quote_start = (depth > 0).then(|| quote_start.unwrap_or(start));
        if let Some(open) = fence_marker(content) {
            fence = Some((depth, open));
            continue;
        }
        // Behind a comment, a `#` or a `[!question]` is only text.
        if content.starts_with("    ") || content.starts_with(['\t', comments::BLANKED]) {
            continue;
        }

        let mut end = start + line.len();
        let Some(quote_start) = quote_start else {
            if let Some((level, title)) = heading(line) {
                outline.headings.push(Heading {
                    start,
                    end,
                    level,
                    title,
                });
            }
            continue;
        };
        if let Some(title) = question_callout_title(content) {
            let mut text = title.to_string();
            while let Some(line) = lines.next_if(|line| unquoted(line, depth).0 == depth) {
                let content = line.trim_end();
                end = offset + content.len();
                offset += line.len();
                text.push('\n');
                text.push_str(unquoted(content, depth).1);
            }
            outline.callouts.push(QuestionCallout {
                source: start..end,
                text: text.trim().to_string(),
                quote_start,
            });
        }
    }
    outline
}

/// Takes up to `depth` quote marks off the start of a line, and tells how many
/// there were.
fn unquoted(line: &str, depth: usize) -> (usize, &str) {
    let mut rest = line;
    for taken in 0..depth {
        let marked = rest.trim_start_matches(' ');
        // Four spaces make it code.
        let is_code = rest.len() - marked.len() >= 4;
        match marked.strip_prefix('>') {
            Some(quoted) if !is_code => {
                rest = quoted.strip_prefix([' ', '\t']).unwrap_or(quoted);
            }
            _ => return (taken, rest),
        }
    }
    (depth, rest)
}

/// The run of backticks or tildes that opens or closes a code block.
fn fence_marker(line: &str) -> Option<&str> {
    let line = line.trim_start();
    ['`', '~'].into_iter().find_map(|mark| {
        let (marker, info) = line.split_at(line.len() - line.trim_start_matches(mark).len());
        (marker.len() >= 3 && !(mark == '`' && info.contains('`'))).then_some(marker)
    })
}

/// Unlike [`heading_title`], tells a heading from a `#tag`.
pub(crate) fn heading(line: &str) -> Option<(usize, &str)> {
    let (level, title) = heading_title(line)?;
    let is_heading = line
        .get(level..)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace));
    is_heading.then(|| (level, title.trim_end_matches('#').trim_end()))
}

/// The title on a `[!question]` line, its quote marks already taken off.
fn question_callout_title(line: &str) -> Option<&str> {
    let (kind, title) = line.trim_start().strip_prefix("[!")?.split_once(']')?;
    kind.trim()
        .eq_ignore_ascii_case("question")
        .then(|| title.strip_prefix(['+', '-']).unwrap_or(title).trim())
}

fn is_question_heading(title: &str) -> bool {
    let title: String = title
        .to_lowercase()
        .chars()
        // An accent can be a character of its own after the letter.
        .filter(|character| !('\u{300}'..='\u{36f}').contains(character))
        .map(|character| match character {
            'é' | 'è' | 'ê' | 'ë' => 'e',
            other => other,
        })
        .collect();
    let words: Vec<&str> = title
        .split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    words
        .iter()
        .any(|word| matches!(*word, "question" | "exercise" | "exercice" | "enonce"))
        || words
            .windows(2)
            .any(|pair| pair == ["problem", "statement"])
}

/// The note's questions, in order.
pub(crate) fn questions(text: &str) -> Vec<Question> {
    let Outline { headings, callouts } = outline(text);
    // Each with the deepest heading level that ends the work on it, and where
    // the work on the question before it ends. A question is often followed by
    // headings of its own level that hold the work on it.
    let mut found = Vec::new();
    for callout in &callouts {
        let level = headings
            .iter()
            .take_while(|heading| heading.start < callout.source.start)
            .last()
            .map_or(0, |heading| heading.level - 1);
        found.push((
            callout.source.clone(),
            callout.text.clone(),
            level,
            callout.quote_start,
        ));
    }
    for (index, heading) in headings.iter().enumerate() {
        if !is_question_heading(heading.title) {
            continue;
        }
        let following = headings.get(index + 1..).unwrap_or_default();
        let section_end = following
            .iter()
            .find(|next| next.level <= heading.level)
            .map_or(text.len(), |next| next.start);
        if callouts
            .iter()
            .any(|callout| (heading.start..section_end).contains(&callout.source.start))
        {
            continue;
        }
        let body_end = following.first().map_or(text.len(), |next| next.start);
        let body = text
            .get(heading.end..body_end)
            .unwrap_or_default()
            .trim_end();
        let question = match body.trim_start() {
            // The whole question can be in the heading itself.
            "" => heading.title,
            body => body,
        };
        found.push((
            heading.start..heading.end + body.len(),
            question.to_string(),
            heading.level - 1,
            heading.start,
        ));
    }
    found.sort_by_key(|(source, ..)| source.start);

    let starts: Vec<(usize, usize)> = found
        .iter()
        .map(|(source, _, _, quote_start)| (source.start, *quote_start))
        .collect();
    found
        .into_iter()
        .enumerate()
        .map(|(index, (source, body, last_level, _))| {
            let next_question = match starts.get(index + 1) {
                // Both can be inside the same callout.
                Some((start, quote_start)) if *quote_start < source.end => *start,
                Some((_, quote_start)) => *quote_start,
                None => text.len(),
            };
            let scope_end = headings
                .iter()
                .find(|heading| heading.start >= source.end && heading.level <= last_level)
                .map_or(next_question, |heading| heading.start.min(next_question));
            Question {
                source,
                text: body,
                scope_end,
            }
        })
        .collect()
}

/// The note's questions, with each split at the headings that go from one of
/// its parts to another. The pieces of one question follow each other.
pub(crate) fn questions_by_part(text: &str) -> Vec<Question> {
    let headings = outline(text).headings;
    let mut split = Vec::new();
    for question in questions(text) {
        let mut current = question.clone();
        // The parts named by the headings around this place, outermost first.
        let mut parts: Vec<(usize, char)> = Vec::new();
        for heading in &headings {
            if !(question.source.end..question.scope_end).contains(&heading.start) {
                continue;
            }
            parts.retain(|(level, _)| *level < heading.level);
            parts.extend(part_name(heading.title).map(|name| (heading.level, name)));
            let text = parts
                .iter()
                .rev()
                .find_map(|(_, name)| part_text(&question.text, *name))
                .unwrap_or(&question.text);
            if text != current.text {
                current.scope_end = heading.start;
                split.push(current);
                current = Question {
                    text: text.to_string(),
                    ..question.clone()
                };
            }
        }
        split.push(current);
    }
    split
}

/// The question being worked on at `offset`.
pub(crate) fn question_at(questions: &[Question], offset: usize) -> Option<&Question> {
    questions
        .iter()
        .find(|question| question.source.start <= offset && offset < question.scope_end)
}

/// The part of a question a heading names: `Part b`, `Exercise 1 (b)`, or
/// `(b)` or `b)` at its start. Elsewhere a letter can be a symbol or a unit.
pub(crate) fn part_name(heading: &str) -> Option<char> {
    let words = heading
        .split_whitespace()
        .map(|word| word.trim_matches(['#', '*', '_', ':', '.', ',', '-', '–', '—']))
        .filter(|word| !word.is_empty());
    let mut after_part = false;
    let mut after_number = false;
    for (index, word) in words.enumerate() {
        let closed = word.ends_with(')');
        let letter = word.strip_prefix('(').unwrap_or(word);
        let letter = letter.strip_suffix(')').unwrap_or(letter);
        let mut characters = letter.chars();
        if let (Some(name), None) = (characters.next(), characters.next())
            && name.is_ascii_alphabetic()
            && (after_part || (closed && (after_number || index == 0)))
        {
            return Some(name.to_ascii_lowercase());
        }
        after_part = word.eq_ignore_ascii_case("part");
        after_number = word.ends_with(|character: char| character.is_ascii_digit());
    }
    None
}

/// The text of one part, from its `(b)` or `b)` up to the next part's.
pub(crate) fn part_text(question: &str, part: char) -> Option<&str> {
    let next = char::from_u32(part as u32 + 1)?;
    // Parts can be mentioned before they start, as in "(a) and (b) are
    // independent", so one that opens a sentence comes first.
    [("(", true), ("", true), ("(", false), ("", false)]
        .into_iter()
        .find_map(|(open, opens_sentence)| {
            let marker = part_marker(question, part, open, opens_sentence, 0)?;
            let end = part_marker(question, next, open, opens_sentence, marker.end)
                .or_else(|| part_marker(question, next, open, false, marker.end))
                .map_or(question.len(), |marker| marker.start);
            question.get(marker.start..end).map(str::trim)
        })
}

/// Where a part starts after `from`: its marker, with the emphasis before it.
fn part_marker(
    question: &str,
    part: char,
    open: &str,
    opens_sentence: bool,
    from: usize,
) -> Option<Range<usize>> {
    let marker = format!("{open}{part})");
    question
        .to_ascii_lowercase()
        .match_indices(&marker)
        .filter(|(start, _)| *start >= from)
        .find_map(|(start, _)| {
            let before = question.get(..start)?.trim_end_matches(['*', '_']);
            let end = start + marker.len();
            let after = question.get(end..)?;
            let stands_alone = (before.is_empty() || before.ends_with(char::is_whitespace))
                && (after.is_empty()
                    || after.starts_with(|character: char| {
                        character.is_whitespace() || matches!(character, '*' | '_' | ':')
                    }));
            let line = before.rsplit('\n').next().unwrap_or_default();
            // `b)` alone is also how "(see figure b)" ends.
            let closes_aside = open.is_empty() && line.rfind('(') > line.rfind(')');
            let is_part = stands_alone
                && !closes_aside
                && (!opens_sentence
                    || !line.contains(char::is_alphanumeric)
                    || line
                        .trim_end_matches([' ', '\t', '*', '_'])
                        .ends_with(['.', ':', ';', '?', '!']));
            is_part.then_some(before.len()..end)
        })
}

// --- Text to draw ---

#[derive(Clone, Copy)]
pub(crate) struct PieceStyle {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
}

pub(crate) enum Piece {
    Text {
        text: SharedString,
        style: PieceStyle,
    },
    Math(MathKey),
}

/// Pieces with no space between them, which must stay on one row.
pub(crate) type Word = Vec<Piece>;

/// Stand for formulas while the rest of the text is parsed.
const FORMULA_MARKS: RangeInclusive<char> = '\u{e000}'..='\u{f8ff}';

/// A question as words that flow one after the other. The strip has room for
/// three rows, so paragraphs, lists and displayed formulas all run on.
pub(crate) fn words(markdown: &str) -> Vec<Word> {
    let text = on_one_line(markdown);
    let mut formulas = Vec::new();
    let mut prose = String::new();
    let mut copied = 0;
    for ((construct, source), mark) in cell_math_ranges(&text).into_iter().zip(FORMULA_MARKS) {
        prose.push_str(text.get(copied..construct.start).unwrap_or_default());
        prose.push(mark);
        formulas.push(MathKey {
            source: text
                .get(source)
                .unwrap_or_default()
                .trim()
                .to_string()
                .into(),
            style: MathStyle::Inline,
        });
        copied = construct.end;
    }
    prose.push_str(text.get(copied..).unwrap_or_default());
    let prose = replace_wikilinks(&prose, |_, display| display.to_string());
    // Delimiters bind tightly, as in the note itself.
    let prose = without_marks(&prose, "==", |inner| {
        (!inner.is_empty() && inner.trim() == inner).then_some(inner)
    });

    let mut writer = WordWriter {
        formulas,
        words: Vec::new(),
        in_word: false,
    };
    let mut bold = 0;
    let mut italic = 0;
    let mut image = 0;
    for event in Parser::new_ext(&prose, Options::ENABLE_STRIKETHROUGH) {
        let style = PieceStyle {
            bold: bold > 0,
            italic: italic > 0,
            code: false,
        };
        match event {
            Event::Start(Tag::Strong) => bold += 1,
            Event::End(TagEnd::Strong) => bold -= 1,
            Event::Start(Tag::Emphasis) => italic += 1,
            Event::End(TagEnd::Emphasis) => italic -= 1,
            Event::Start(Tag::Image { .. }) => image += 1,
            Event::End(TagEnd::Image) => image -= 1,
            Event::Text(_) | Event::Code(_) if image > 0 => {}
            Event::Text(text) => writer.write(&text, style),
            Event::Code(text) => writer.write(
                &text,
                PieceStyle {
                    code: true,
                    ..style
                },
            ),
            // A line that starts with a number is parsed as a list.
            Event::Start(Tag::List(Some(number))) => writer.write(&format!("{number}. "), style),
            Event::InlineHtml(_) => writer.in_word = false,
            _ => {}
        }
    }
    let mut words = writer.words;
    words.truncate(MAX_WORDS);
    words
}

struct WordWriter {
    formulas: Vec<MathKey>,
    words: Vec<Word>,
    in_word: bool,
}

impl WordWriter {
    fn write(&mut self, text: &str, style: PieceStyle) {
        let mut run = String::new();
        for character in text.chars() {
            let formula = (character as usize)
                .checked_sub(*FORMULA_MARKS.start() as usize)
                .and_then(|index| self.formulas.get(index))
                .cloned();
            if formula.is_none() && !character.is_whitespace() {
                run.push(character);
                continue;
            }
            self.push_run(&mut run, style);
            match formula {
                Some(key) => self.push(Piece::Math(key)),
                None => self.in_word = false,
            }
        }
        self.push_run(&mut run, style);
    }

    fn push_run(&mut self, run: &mut String, style: PieceStyle) {
        if !run.is_empty() {
            self.push(Piece::Text {
                text: std::mem::take(run).into(),
                style,
            });
        }
    }

    fn push(&mut self, piece: Piece) {
        match self.words.last_mut().filter(|_| self.in_word) {
            Some(word) => word.push(piece),
            None => self.words.push(vec![piece]),
        }
        self.in_word = true;
    }
}

/// Joins the lines of a question, leaving out what has no place in a line of
/// text: figures, tables, and callouts inside it, which can hold the answer.
fn on_one_line(markdown: &str) -> String {
    let mut joined = String::new();
    let mut word_count = 0;
    let mut lines = markdown.lines().peekable();
    while let Some(line) = lines.next() {
        if parse_callout_header(line).is_some() {
            while lines
                .next_if(|line| line.trim_start().starts_with('>'))
                .is_some()
            {}
            continue;
        }
        let quote_depth = unquoted(line, usize::MAX).0;
        let line = line.trim_start_matches(['>', ' ', '\t']).trim_end();
        let is_figure = line.starts_with("![") && line.ends_with([')', ']']);
        let is_table_row = line.len() > 1 && line.starts_with('|') && line.ends_with('|');
        if is_figure || is_table_row {
            continue;
        }
        let line = heading(line).map_or(line, |(_, title)| title);
        let line = ["- ", "* ", "+ "]
            .into_iter()
            .find_map(|bullet| line.strip_prefix(bullet))
            .unwrap_or(line);
        let formula_end = open_formula_end(line, quote_depth, lines.clone());
        // A formula displayed on lines of its own is drawn like any other.
        let (open, line) = match line.strip_prefix(r"\[") {
            Some(rest) => (r"\(", rest),
            None => ("", line),
        };
        let (line, close) = match line.strip_suffix(r"\]") {
            Some(rest) => (rest, r"\)"),
            None => (line, ""),
        };
        joined.extend([open, line, close, " "]);
        if let Some(formula_end) = formula_end {
            // A sign or a bar that starts a row of a formula is part of it.
            for row in lines.by_ref() {
                let row = unquoted(row, quote_depth).1.trim();
                let is_last = ends_formula(row, formula_end);
                match row.strip_suffix(r"\]") {
                    Some(row) if is_last && formula_end == r"\]" => {
                        joined.extend([row, r"\) "]);
                    }
                    _ => joined.extend([row, " "]),
                }
                if is_last {
                    break;
                }
            }
        }
        // Text under the note's last heading can be the rest of the note.
        word_count += line.split_whitespace().count();
        if word_count > MAX_WORDS * 2 {
            break;
        }
    }
    joined.replace(|character| FORMULA_MARKS.contains(&character), "")
}

/// The mark that ends the displayed formula which `line` leaves open, when one
/// of the lines `after` it has that mark. A blank line ends a formula too.
fn open_formula_end<'a>(
    line: &str,
    quote_depth: usize,
    after: impl Iterator<Item = &'a str>,
) -> Option<&'static str> {
    let end = if line.starts_with(r"\[") && !line.ends_with(r"\]") {
        r"\]"
    } else if ends_formula(line, "$$") {
        "$$"
    } else {
        return None;
    };
    after
        .map(|row| unquoted(row, quote_depth).1.trim())
        .take_while(|row| !row.is_empty())
        .any(|row| ends_formula(row, end))
        .then_some(end)
}

/// Whether `row` has the mark that ends a displayed formula, with no other
/// formula opened after it.
fn ends_formula(row: &str, end: &str) -> bool {
    match end {
        "$$" => row.matches("$$").count() % 2 == 1,
        _ => row.ends_with(end),
    }
}

/// Replaces each marked span of `text`, marks included, with what `inner`
/// gives for its inside. A span it gives nothing for stays as it is.
fn without_marks(text: &str, mark: &str, inner: impl Fn(&str) -> Option<&str>) -> String {
    let mut replaced = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once(mark) {
        replaced.push_str(before);
        match after
            .split_once(mark)
            .and_then(|(span, after)| Some((inner(span)?, after)))
        {
            Some((kept, after)) => {
                replaced.push_str(kept);
                rest = after;
            }
            None => {
                replaced.push_str(mark);
                rest = after;
            }
        }
    }
    replaced.push_str(rest);
    replaced
}
