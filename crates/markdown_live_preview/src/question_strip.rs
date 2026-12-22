//! The question a note is working on, kept at the top of the text once it has
//! scrolled away. The strip is drawn over the page, so nothing moves when it
//! comes or goes.

use std::{borrow::Cow, ops::RangeInclusive};

use editor::{
    Bias, DisplayPoint, SelectionEffects, SoftWrap, TextOverlayContext, display_map::DisplayRow,
    scroll::Autoscroll,
};
use gpui::{ClickEvent, px};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

use super::*;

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
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "nothing asks about a line again yet")
    )]
    AskedAgain {
        question: SharedString,
        line: Anchor,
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
    asked_again: Option<Strip>,
    /// What to draw for each text the strip can show.
    words: HashMap<String, Vec<Word>>,
}

impl QuestionStrip {
    fn is_pinned(&self, cx: &App) -> bool {
        self.pinned_override
            .unwrap_or_else(|| MarkdownLivePreviewSettings::get_global(cx).pinned_question)
    }

    pub(crate) fn math_keys(&self) -> impl Iterator<Item = &MathKey> {
        self.words
            .values()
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
            move |context, window, cx| render(&weak_editor.upgrade()?, context, window, cx)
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
        questions_by_part(&editor.buffer().read(cx).snapshot(cx).text())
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
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "nothing asks about a line again yet")
)]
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
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let strip = strip_at(editor, context.top_row, cx)?;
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
    let mut element = draw(words, soft_wrap, on_click, context, window, cx);

    let height = element
        .layout_as_root(context.text_bounds.size.into(), window, cx)
        .height;
    // The row right below the strip is clear of it, give or take rounding.
    let covers_cursor = context
        .cursor_y
        .is_some_and(|cursor_y| height - STRIP_BORDER - cursor_y > px(0.5));
    if covers_cursor && matches!(strip, Strip::PinnedQuestion(_)) {
        return None;
    }
    Some(element)
}

/// What the strip shows while `top_row` is the first visible row.
fn strip_at(editor: &Entity<Editor>, top_row: f64, cx: &mut App) -> Option<Strip> {
    let strip = &editor.read(cx).addon::<LivePreviewAddon>()?.question_strip;
    if strip.asked_again.is_some() {
        return strip.asked_again.clone();
    }
    if strip.questions.is_empty() {
        return None;
    }

    let snapshot = editor.update(cx, |editor, cx| editor.display_snapshot(cx));
    let buffer = snapshot.buffer_snapshot();
    let top_row = top_row + ROW_TOLERANCE;
    let top = DisplayPoint::new(
        DisplayRow(top_row as u32).min(snapshot.max_point().row()),
        0,
    );
    let offset = snapshot
        .display_point_to_point(top, Bias::Left)
        .to_offset(buffer);
    let strip = &editor.read(cx).addon::<LivePreviewAddon>()?.question_strip;
    let question = question_at(&strip.questions, offset.0)?;

    // The row after the question, and not its last one, because a widget can
    // stand for all of its rows.
    let last_row = clipped(question.source.end, buffer).to_point(buffer).row;
    if last_row >= buffer.max_point().row {
        return None;
    }
    let below = Point::new(last_row + 1, 0).to_display_point(&snapshot);
    (f64::from(below.row().0) <= top_row).then(|| Strip::PinnedQuestion(question.clone()))
}

/// An offset from the last pass over the note, which an edit may have made
/// invalid for the moment until the next one.
fn clipped(offset: usize, buffer: &MultiBufferSnapshot) -> MultiBufferOffset {
    buffer.clip_offset(MultiBufferOffset(offset).min(buffer.len()), Bias::Left)
}

fn go_to(editor: &mut Editor, strip: &Strip, window: &mut Window, cx: &mut Context<Editor>) {
    let buffer = editor.buffer().read(cx).snapshot(cx);
    let (offset, autoscroll) = match strip {
        Strip::PinnedQuestion(question) => {
            (clipped(question.source.start, &buffer), Autoscroll::top())
        }
        Strip::AskedAgain { line, .. } => (line.to_offset(&buffer), Autoscroll::center()),
    };
    window.focus(&editor.focus_handle(cx), cx);
    editor.change_selections(
        SelectionEffects::scroll(autoscroll),
        window,
        cx,
        |selections| selections.select_ranges([offset..offset]),
    );
}

// --- Drawing ---

fn draw(
    words: &[Word],
    soft_wrap: SoftWrap,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    context: &TextOverlayContext,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let font = note_font(cx);
    let font_size = window.text_style().font_size.to_pixels(window.rem_size());
    let font_id = window.text_system().resolve_font(&font);
    let em = window.text_system().em_layout_width(font_id, font_size);
    let space = window.text_system().layout_width(font_id, font_size, ' ');
    // The editor wraps lines two characters short of its edge.
    let mut text_width = context.text_bounds.size.width - context.margin - em * 2.;
    if let SoftWrap::Bounded(columns) = soft_wrap {
        text_width = text_width.min(em * columns as f32);
    }
    let colors = cx.theme().colors();
    let color = colors.text_muted;

    div()
        .id("mdlp-question-strip")
        .debug_selector(|| "mdlp-question-strip".into())
        .w(context.text_bounds.size.width)
        .max_h(context.line_height * STRIP_ROWS + STRIP_BORDER)
        .overflow_hidden()
        .pl(context.margin)
        // A see-through theme must not let the page show through the strip.
        .bg(Hsla {
            a: 1.,
            ..colors.editor_background
        })
        .border_b(STRIP_BORDER)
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
                    h_flex()
                        .flex_none()
                        .whitespace_nowrap()
                        .children(word.iter().map(|piece| draw_piece(piece, color, cx)))
                })),
        )
        .into_any_element()
}

fn draw_piece(piece: &Piece, color: Hsla, cx: &App) -> AnyElement {
    match piece {
        Piece::Text { text, style } => div()
            .when(style.bold, |this| this.font_weight(FontWeight::BOLD))
            .when(style.italic, |this| this.italic())
            .when_some(
                inline_code_font_family(cx).filter(|_| style.code),
                |this, family| this.font_family(family),
            )
            .child(text.clone())
            .into_any_element(),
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
                    }) => {
                        let layout = InlineMathLayout::new(
                            *baseline_fraction,
                            *width_em,
                            *height_em,
                            font_size,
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

struct Outline<'a> {
    headings: Vec<Heading<'a>>,
    /// Each `[!question]` callout, with its text.
    callouts: Vec<(Range<usize>, String)>,
}

fn outline(text: &str) -> Outline<'_> {
    let mut outline = Outline {
        headings: Vec::new(),
        callouts: Vec::new(),
    };
    let body = without_properties(text);
    let mut offset = text.len() - body.len();
    let mut fence: Option<&str> = None;
    let mut lines = body.split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        let start = offset;
        offset += line.len();
        let line = line.trim_end();
        if let Some(open) = fence {
            if fence_marker(line).is_some_and(|close| {
                close.starts_with(open) && close.len() == line.trim_start().len()
            }) {
                fence = None;
            }
            continue;
        }
        fence = fence_marker(line);
        if fence.is_some() || line.starts_with("    ") || line.starts_with('\t') {
            continue;
        }

        let mut end = start + line.len();
        if let Some((level, title)) = heading(line) {
            outline.headings.push(Heading {
                start,
                end,
                level,
                title,
            });
        } else if let Some(title) = question_callout_title(line) {
            let mut text = title.to_string();
            while let Some(line) = lines.next_if(|line| line.trim_start().starts_with('>')) {
                let content = line.trim_end();
                end = offset + content.len();
                offset += line.len();
                text.push('\n');
                text.push_str(
                    content
                        .get(callout_line_prefix_len(content)..)
                        .unwrap_or_default(),
                );
            }
            outline.callouts.push((start..end, text.trim().to_string()));
        }
    }
    outline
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
fn heading(line: &str) -> Option<(usize, &str)> {
    let (level, title) = heading_title(line)?;
    let is_heading = line
        .get(level..)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace));
    is_heading.then(|| (level, title.trim_end_matches('#').trim_end()))
}

fn question_callout_title(line: &str) -> Option<&str> {
    let header = line.trim_start().strip_prefix('>')?.trim_start();
    let (kind, title) = header.strip_prefix("[!")?.split_once(']')?;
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
        .any(|word| matches!(*word, "question" | "exercise" | "enonce"))
        || words
            .windows(2)
            .any(|pair| pair == ["problem", "statement"])
}

/// The note's questions, in order.
pub(crate) fn questions(text: &str) -> Vec<Question> {
    let Outline { headings, callouts } = outline(text);
    // Each with the deepest heading level that ends the work on it.
    let mut found = Vec::new();
    for (source, body) in &callouts {
        let level = headings
            .iter()
            .take_while(|heading| heading.start < source.start)
            .last()
            .map_or(0, |heading| heading.level);
        found.push((source.clone(), body.clone(), level));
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
            .any(|(source, _)| (heading.start..section_end).contains(&source.start))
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
        ));
    }
    found.sort_by_key(|(source, ..)| source.start);

    let starts: Vec<usize> = found.iter().map(|(source, ..)| source.start).collect();
    found
        .into_iter()
        .enumerate()
        .map(|(index, (source, body, last_level))| {
            let next_question = starts.get(index + 1).copied().unwrap_or(text.len());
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
        let mut part: Option<(usize, char)> = None;
        for heading in &headings {
            if !(question.source.end..question.scope_end).contains(&heading.start) {
                continue;
            }
            if let Some(name) = part_name(heading.title) {
                part = Some((heading.level, name));
            } else if part.is_some_and(|(level, _)| heading.level <= level) {
                part = None;
            }
            let text = part
                .and_then(|(_, name)| part_text(&question.text, name))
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

/// The part of a question a heading names: `Part b`, `(b)` or `b)`.
pub(crate) fn part_name(heading: &str) -> Option<char> {
    let words = heading
        .split_whitespace()
        .map(|word| word.trim_matches(['#', '*', '_', ':', '.', ',', '-', '–', '—']))
        .filter(|word| !word.is_empty());
    let mut after_part = false;
    for (index, word) in words.enumerate() {
        let opened = word.starts_with('(');
        let closed = word.ends_with(')');
        let letter = word.strip_prefix('(').unwrap_or(word);
        let letter = letter.strip_suffix(')').unwrap_or(letter);
        let mut characters = letter.chars();
        if let (Some(name), None) = (characters.next(), characters.next())
            && name.is_ascii_alphabetic()
            && (after_part || (closed && (opened || index == 0)))
        {
            return Some(name.to_ascii_lowercase());
        }
        after_part = word.eq_ignore_ascii_case("part");
    }
    None
}

/// The text of one part, from its `(b)` or `b)` up to the next part's.
pub(crate) fn part_text(question: &str, part: char) -> Option<&str> {
    let next = char::from_u32(part as u32 + 1)?;
    // `b)` alone is also how "(see figure b)" ends, so it comes second.
    ["(", ""].into_iter().find_map(|open| {
        let marker = part_marker(question, part, open, 0)?;
        let end = part_marker(question, next, open, marker.end)
            .map_or(question.len(), |marker| marker.start);
        question.get(marker.start..end).map(str::trim)
    })
}

/// Where a part starts after `from`: its marker, with the emphasis before it.
fn part_marker(question: &str, part: char, open: &str, from: usize) -> Option<Range<usize>> {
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
            stands_alone.then_some(before.len()..end)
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
    let text = without_marks(&text, "%%", |_| Some(""));
    let text = replace_wikilinks(&text, |_, display| display.to_string());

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
        // Text under the note's last heading can be the rest of the note.
        word_count += line.split_whitespace().count();
        if word_count > MAX_WORDS * 2 {
            break;
        }
    }
    joined.replace(|character| FORMULA_MARKS.contains(&character), "")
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
