//! The line that asks how long an exam is.

use editor::{
    Bias, DisplayPoint, Editor, EditorEvent,
    actions::SelectAll,
    display_map::{Block, DisplayRow, ToDisplayPoint as _},
};
use gpui::{
    App, Bounds, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, FontStyle,
    Hsla, Pixels, Render, Rgba, Subscription, TextStyleRefinement, Window, canvas, px,
};
use markdown_live_preview::{hint_words, text_font};
use multi_buffer::Anchor;
use ui::prelude::*;
use workspace::{DismissDecision, ModalView};

use crate::{
    paint::{background, line_of_keys},
    time::{Length, next_in_words, read_length},
};

pub(crate) const PROMPT: &str = "suzuri-exam-prompt";
const GAP_AROUND_CARD: Pixels = gpui::px(12.);

/// Room made in a note, and what was there before.
#[derive(Clone, Copy)]
struct Room {
    ours: (Anchor, f32),
    before: Option<(Anchor, f32)>,
}

pub(crate) struct Prompt {
    note: Entity<Editor>,
    input: Entity<Editor>,
    begin: Box<dyn Fn(u32, &mut Window, &mut App)>,
    /// The room made in the note for the card.
    room: Option<Room>,
    /// How far below its usual place the card is, to lie under a line that it would cut.
    lowered: Pixels,
    _subscription: Subscription,
}

impl Prompt {
    pub(crate) fn new(
        note: Entity<Editor>,
        proposal: &str,
        begin: impl Fn(u32, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        set_asking(&note, true, cx);
        let input = cx.new(|cx| {
            let mut input = Editor::single_line(window, cx);
            input.set_text(proposal, window, cx);
            input.select_all(&SelectAll, window, cx);
            input
        });
        let subscription = cx.subscribe(&input, |_, _, event: &EditorEvent, cx| {
            if matches!(event, EditorEvent::BufferEdited) {
                cx.notify();
            }
        });
        Self {
            note,
            input,
            begin: Box::new(begin),
            room: None,
            lowered: px(0.),
            _subscription: subscription,
        }
    }

    #[cfg(test)]
    pub(crate) fn input(&self) -> Entity<Editor> {
        self.input.clone()
    }

    /// Opens the note below the last row above the card, so that the card lies on no row of it.
    /// Where the first row reaches into the card, the card goes under that row. `card` was drawn
    /// `lowered` from its usual place.
    fn make_room(
        &mut self,
        card: Bounds<Pixels>,
        lowered: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ours = self.room.map(|room| room.ours);
        let usual_top = card.top() - lowered;
        let room = self.note.update(cx, |note, cx| {
            let map = note.display_snapshot(cx);
            let line_height = note.style(cx).text.line_height_in_pixels(window.rem_size());
            let scroll = note.scroll_position(cx).y;
            let bounds = note.last_bounds()?;
            let mut next = scroll as u32;
            let mut above = None;
            while next <= map.max_point().row().0 {
                let row = DisplayRow(next);
                next += 1;
                // A drawing can fill many rows. Its anchor gives only the first
                // row, but the opening will be made below the entire block.
                let block = map
                    .blocks_in_range(row..DisplayRow(next))
                    .find(|(_, block)| block.height() > 0);
                let (place, bottom) = if let Some((start, Block::Custom(block))) = block {
                    next = start.0 + block.height?;
                    let bottom =
                        bounds.top() + map.visual_viewport_y(f64::from(next), scroll, line_height);
                    (*block.placement.start(), bottom)
                } else {
                    let end = DisplayPoint::new(row, map.line_len(row));
                    let place = map.display_point_to_anchor(end, Bias::Left);
                    let Some(y) = note.window_y_of_text(place, &map, window, cx) else {
                        continue;
                    };
                    (place, y.end + line_height * map.row_space(row).below)
                };
                // The room that is ours is not counted again.
                let opened = ours
                    .filter(|(at, _)| {
                        at.to_display_point(&map).row() == place.to_display_point(&map).row()
                    })
                    .map_or(px(0.), |(_, rows)| line_height * rows);
                let end = bottom - opened;
                if end > usual_top && above.is_some() {
                    break;
                }
                above = Some((place, end));
                if end > usual_top {
                    break;
                }
            }
            let (place, end) = above?;
            let last = bounds.bottom() - card.size.height - GAP_AROUND_CARD;
            let top = usual_top.max((end + GAP_AROUND_CARD).min(last));
            let rows = (top + card.size.height + GAP_AROUND_CARD - end) / line_height;
            let before = note.opening(cx).filter(|opening| Some(*opening) != ours);
            note.set_opening(Some((place, rows)), cx);
            Some(((place, rows), before, top - usual_top))
        });
        if let Some((ours, before, lowered)) = room {
            if self.lowered != lowered {
                self.lowered = lowered;
                cx.notify();
            }
            let before = self.room.map_or(before, |room| room.before);
            self.room = Some(Room { ours, before });
        }
    }

    fn give_back_room(&mut self, cx: &mut Context<Self>) {
        if let Some(room) = self.room.take() {
            self.note.update(cx, |note, cx| {
                if note.opening(cx) == Some(room.ours) {
                    note.set_opening(room.before, cx);
                }
            });
        }
    }

    fn length(&self, cx: &App) -> Length {
        read_length(&self.input.read(cx).text(cx))
    }

    fn confirm(&mut self, _: &menu::Confirm, window: &mut Window, cx: &mut Context<Self>) {
        if let Length::Minutes(minutes) = self.length(cx) {
            cx.emit(DismissEvent);
            self.give_back_room(cx);
            (self.begin)(minutes, window, cx);
        }
    }

    fn cancel(&mut self, _: &menu::Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
    }
}

fn set_asking(note: &Entity<Editor>, asking: bool, cx: &mut App) {
    note.update(cx, |note, cx| {
        if let Some(exams) = note.addon_mut::<crate::exam::Exams>() {
            exams.asking_for_length = asking;
            cx.notify();
        }
    });
}

impl EventEmitter<DismissEvent> for Prompt {}

impl ModalView for Prompt {
    fn on_before_dismiss(&mut self, _: &mut Window, cx: &mut Context<Self>) -> DismissDecision {
        self.give_back_room(cx);
        set_asking(&self.note, false, cx);
        DismissDecision::Dismiss(true)
    }
}

impl Focusable for Prompt {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for Prompt {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (font, font_size) = text_font(&self.note, cx);
        let selection = readable_selection(cx);
        self.input.update(cx, |input, cx| {
            input.set_selection_color(selection, cx);
            input.set_text_style_refinement(TextStyleRefinement {
                font_family: Some(font.family.clone()),
                font_features: Some(font.features.clone()),
                font_fallbacks: font.fallbacks.clone(),
                font_weight: Some(font.weight),
                font_style: Some(FontStyle::Italic),
                font_size: Some((font_size * 1.3).into()),
                line_height: Some((font_size * 1.8).into()),
                ..TextStyleRefinement::default()
            });
        });
        let answer = match self.length(cx) {
            Length::Minutes(minutes) => {
                let begin = cx.weak_entity();
                let cancel = cx.weak_entity();
                let key = |name| ui::text_for_keystroke(&Default::default(), name, cx);
                h_flex()
                    .flex_wrap()
                    .gap_x_1()
                    .text_color(cx.theme().colors().text_muted)
                    .child(next_in_words(minutes))
                    .child(hint_words(
                        "exam-begin",
                        format!("{} begins it,", key("enter")),
                        cx,
                        move |window, cx| {
                            begin
                                .update(cx, |prompt, cx| prompt.confirm(&menu::Confirm, window, cx))
                                .ok();
                        },
                    ))
                    .child(hint_words(
                        "exam-cancel",
                        format!("{} gives the page back.", key("escape")),
                        cx,
                        move |window, cx| {
                            cancel
                                .update(cx, |prompt, cx| prompt.cancel(&menu::Cancel, window, cx))
                                .ok();
                        },
                    ))
            }
            Length::TooShortOrLong => {
                line_of_keys("An exam here takes from five minutes to five hours.", cx)
            }
            Length::Unclear => line_of_keys("How long is it? One hour, or 90 minutes.", cx),
        };
        let prompt = cx.weak_entity();
        let lowered = self.lowered;
        let measure = canvas(
            move |card, window, _| {
                window.on_next_frame(move |window, cx| {
                    prompt
                        .update(cx, |prompt, cx| prompt.make_room(card, lowered, window, cx))
                        .ok();
                });
            },
            |_, _, _, _| {},
        );
        v_flex()
            .debug_selector(|| PROMPT.into())
            .key_context("StudyDraft")
            .relative()
            .mt(lowered)
            .child(measure.absolute().inset_0())
            .occlude()
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::cancel))
            .w(rems(34.))
            .px_5()
            .py_4()
            .gap_1()
            .bg(background(cx))
            .border_1()
            .border_color(cx.theme().colors().border)
            .rounded_lg()
            .font(font)
            .text_size(font_size)
            .child(self.input.clone())
            .child(answer)
    }
}

/// Another colour for what is selected, where the words could not be read on that of the theme.
fn readable_selection(cx: &App) -> Option<Hsla> {
    let colors = cx.theme().colors();
    let selection = cx.theme().players().local().selection;
    let ground = background(cx);
    (contrast(colors.text, ground.blend(selection)) < 4.5).then(|| colors.text_accent.opacity(0.2))
}

fn contrast(words: Hsla, ground: Hsla) -> f32 {
    let light = |color: Hsla| {
        let color = Rgba::from(color);
        let part = |part: f32| {
            if part <= 0.04045 {
                part / 12.92
            } else {
                ((part + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * part(color.r) + 0.7152 * part(color.g) + 0.0722 * part(color.b) + 0.05
    };
    let (one, other) = (light(words), light(ground));
    one.max(other) / one.min(other)
}
