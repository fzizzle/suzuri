//! Draws a question beside its line, or at the foot of a narrow page, and the
//! answers that were kept.

use std::{ops::Range, rc::Rc, time::Instant};

use editor::{Editor, TextOverlayContext};
use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Context, Div, ElementInputHandler, Entity, Font,
    FontStyle, Hsla, InteractiveElement as _, IntoElement as _, MouseButton, ParentElement as _,
    Pixels, Stateful, StatefulInteractiveElement as _, Styled as _, Window, canvas, div, fill,
    point, prelude::FluentBuilder as _, px, relative, size,
};
use markdown_live_preview::{
    FormulaText, LayerElements, LayerOwner, TextColumn, bounds_of, chosen_row, drawn_beside,
    foot_below_line, formulas_on_page, line_cut_at, text_column, text_font,
};
use theme::ActiveTheme as _;

use crate::{
    AskHere, Confirm, Erase, LookThere, NextSign, OpenChat, PreviousSign, PutAway,
    asked::{COME, GIVE_WAY, NoteAsked, Question, Stage, THREAD, lasting, place_of_cut},
    light::Lit,
    motion::gently,
};

pub(crate) const KEY_CONTEXT: &str = "SuzuriAsked";
/// With an answer there, where a chat about it can be opened.
const ANSWERED_CONTEXT: &str = "SuzuriAsked asked_answered";
/// Something is typed that would be lost.
const TYPED_CONTEXT: &str = "SuzuriAsked StudyDraft";

/// From the column to what stands beside it.
const BESIDE: Pixels = px(34.);
const LEAST_WIDTH: Pixels = px(156.);
const MOST_WIDTH: Pixels = px(250.);
const RIGHT: Pixels = px(18.);
const ABOUT_ROW: &str = "Why does this row follow from the one above?";
const ABOUT_FIRST_ROW: &str = "Where does this row come from?";
/// How much of the page goes while the place is shown.
const DIM: f32 = 0.58;

/// The colour of an answer that is not the note's.
const NOT_THE_NOTE: f32 = 0.85;

/// The words of a question and the colours they have.
struct Pen {
    column: TextColumn,
    font: Font,
    italic: Font,
    size: Pixels,
    ink: Hsla,
    quiet: Hsla,
}

impl Pen {
    fn words(
        &self,
        text: &FormulaText,
        is_italic: bool,
        share: f32,
        color: Hsla,
        window: &Window,
        cx: &App,
    ) -> Div {
        let size = self.size * share;
        let font = if is_italic { &self.italic } else { &self.font };
        div()
            .text_size(size)
            .line_height(relative(1.36))
            .child(text.render(self.column, font, size, color, size * 0.25, window, cx))
    }

    /// Only the words of the offer take a click, even when the line wraps.
    fn hint(
        &self,
        text: &str,
        share: f32,
        enabled: bool,
        answer: Rc<FormulaText>,
        cx: &Context<NoteAsked>,
    ) -> Div {
        let size = self.size * share;
        // Each word has the space after it, so that the offer has no holes between its words.
        let space = size * 0.25;
        let mut line = div().flex().flex_wrap();
        let mut action = None;
        for (index, word) in text.split_whitespace().enumerate() {
            if matches!(word, "Enter" | "Enter:" | "A") {
                action = Some((word == "A", index));
            }
            let Some((chat, start)) = action.filter(|_| enabled) else {
                line = line.child(self.said(word, true, share, self.quiet).pr(space));
                continue;
            };
            let shown = answer.clone();
            let id = if chat {
                "asked-chat"
            } else if text.contains("keeps it") {
                "asked-keep"
            } else {
                "asked-confirm"
            };
            let word = self
                .said(word, true, share, self.quiet)
                .pr(space)
                .id((id, index))
                .when(start == index, |word| {
                    word.debug_selector(move || id.into())
                })
                .block_mouse_except_scroll()
                .cursor_pointer()
                .hover(|word| word.text_color(self.ink))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(
                    cx.listener(move |note, event: &gpui::ClickEvent, window, cx| {
                        cx.stop_propagation();
                        let current = note.question.as_ref().and_then(|q| q.texts.answer.as_ref());
                        // A pointer can own the window without a keyboard on Wayland.
                        if event.is_keyboard()
                            || event.click_count() != 1
                            || event.modifiers().modified()
                            || !current.is_some_and(|current| Rc::ptr_eq(current, &shown))
                        {
                            return;
                        }
                        if chat {
                            note.open_chat(false, window, cx);
                        } else {
                            note.confirm(window, cx);
                        }
                    }),
                );
            line = line.child(word);
        }
        line
    }

    fn said(&self, text: &str, is_italic: bool, share: f32, color: Hsla) -> Div {
        div()
            .font(if is_italic {
                self.italic.clone()
            } else {
                self.font.clone()
            })
            .text_size(self.size * share)
            .line_height(relative(1.36))
            .text_color(color)
            .child(text.to_string())
    }
}

/// How far a thread is, and from where to where it goes, in the text area.
struct Thread {
    x: Pixels,
    from: Pixels,
    to: Pixels,
}

impl NoteAsked {
    /// Follow the line as it moves. A line can be missing for one frame while
    /// being typeset, so only let go if the reader has moved the page.
    fn scrolled_away(
        &mut self,
        page: &TextOverlayContext,
        editor: &Entity<Editor>,
        cx: &App,
    ) -> bool {
        let Some(question) = &mut self.question else {
            return false;
        };
        let Some(line) = question.line.as_ref().filter(|_| question.visit.is_none()) else {
            return false;
        };
        let seen = markdown_live_preview::page_in_sight(editor, cx).unwrap_or(page.text_bounds);
        if let Some(bounds) = line.bounds(editor, cx)
            && bounds.intersect(&seen).size.height > px(0.5)
        {
            question.y = bounds.center().y;
            question.top_row = Some(page.top_row);
            return false;
        }
        question.top_row.is_some_and(|top| top != page.top_row)
            && !question.makes_room(cx.background_executor().now())
            // A typed sign also lights its other occurrences as they come into view.
            && question.typed.is_empty()
    }

    pub(crate) fn draw(
        &mut self,
        page: &TextOverlayContext,
        editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> LayerElements {
        let is_kept_from_view = self.is_kept_from_view(cx);
        if is_kept_from_view || self.scrolled_away(page, editor, cx) {
            // Nothing of it shows, and an open question gives the note its keys back.
            self.going = None;
            if self.question.is_some() {
                let note = cx.weak_entity();
                window.defer(cx, move |window, cx| {
                    note.update(cx, |note, cx| {
                        if is_kept_from_view {
                            note.put_off(window, cx);
                        } else {
                            note.go_home(window, cx);
                        }
                        // Do not fade the answer out beside a different row.
                        if note.going.take().is_some() {
                            note.changed(cx);
                        }
                    })
                    .ok();
                });
            }
            return LayerElements::default();
        }
        self.come_back_later(page, editor, window, cx);
        let now = cx.background_executor().now();
        let room = page.text_bounds;
        let column = text_column(page, editor, window, cx);
        let (font, note_size) = text_font(editor, cx);
        self.line_height = page.line_height;
        let beside = column.left + column.width + BESIDE;
        let width = (room.size.width - beside - RIGHT).min(MOST_WIDTH);
        let is_wide = width >= LEAST_WIDTH;
        self.is_at_foot = !is_wide;
        let colors = cx.theme().colors();
        let pen = Pen {
            column,
            italic: Font {
                style: FontStyle::Italic,
                ..font.clone()
            },
            font,
            size: note_size * 0.9,
            ink: colors.text,
            quiet: colors.text_muted,
        };
        let page_color = colors.editor_background;
        let line_color = colors.border;
        let mark_color = colors.text_accent;

        let mut things = Vec::new();
        let mut foot = None;
        let mut box_at = None;
        let mut moves = false;
        let mut painted = Vec::new();
        if !self.uncut_on_page(editor, cx).is_empty() {
            self.cut_formulas(editor, cx);
        }
        let is_open = self.question.is_some();
        // Study has the page, and only the keys are still here.
        let is_away = self
            .question
            .as_ref()
            .is_some_and(|question| question.makes_room(now) && question.show.at(now) <= 0.);
        if is_away {
            things.push(self.with_keys(div(), true, cx).into_any_element());
            moves |= self
                .question
                .as_ref()
                .is_some_and(|question| question.show.moves(now));
        }
        let question = self
            .question
            .as_ref()
            .filter(|_| !is_away)
            .or(self.going.as_ref().map(|(question, _)| question));
        // Study has things in the same margin, and nothing is written over them. It has drawn
        // this frame already.
        let margin = room.left() + beside..room.left() + beside + width;
        let mut taken = drawn_beside(editor.read(cx), LayerOwner::Study, cx)
            .into_iter()
            .filter(|thing| thing.left() < margin.end && margin.start < thing.right())
            .map(|thing| thing.top() - room.top() - px(8.)..thing.bottom() - room.top() + px(8.))
            .collect::<Vec<_>>();
        if let Some(question) = question {
            let shows = question.show.at(now);
            let dim = question.dim.at(now);
            moves |= question.show.moves(now)
                || question.dim.moves(now)
                || question.answer_show.moves(now)
                || question.thread.is_some_and(|since| now < since + THREAD);

            let lit = if is_open {
                self.lit(question, editor, window, cx)
            } else {
                Vec::new()
            };
            painted.extend(lit.iter().flat_map(Lit::names));
            let place = question
                .said_at
                .as_ref()
                .filter(|_| is_open)
                .map(|(thing, is_above)| (bounds_of(editor, thing, cx), *is_above));
            let thread = question.thread.filter(|since| now < *since + THREAD);
            let thread = thread
                .zip(place.as_ref())
                .map(|(since, (bounds, is_above))| {
                    let to = match bounds {
                        Some(bounds) => bounds.center().y,
                        None if *is_above => room.top(),
                        None => room.bottom(),
                    };
                    let x = column.left + column.width + BESIDE / 2.;
                    let x = if is_wide {
                        x
                    } else {
                        x.min(room.size.width - px(10.))
                    };
                    thread_at(since, now, question.y - room.top(), to - room.top(), x)
                });
            // The place stays marked while its answer is open.
            let place = place.and_then(|(bounds, _)| bounds);
            let place_mark = place
                .filter(|_| question.visit.is_some() || question.answer_show.at(now) > 0.)
                .map(|place| Bounds::new(place.origin - room.origin, place.size));
            let hole = place.map(|place| place.dilate(px(6.)));
            things.push(
                canvas(
                    |_, _, _| {},
                    move |_, (), window, cx| {
                        for lit in &lit {
                            lit.paint(window, cx);
                        }
                        if dim > 0. {
                            for part in around(room, hole) {
                                window.paint_quad(fill(part, page_color.opacity(DIM * dim)));
                            }
                        }
                    },
                )
                .absolute()
                .size_full()
                .into_any_element(),
            );
            let bar = |top: Pixels, height: Pixels, color: Hsla| {
                div()
                    .absolute()
                    .left((column.left - px(18.)).max(px(4.)))
                    .top(top)
                    .w(px(2.))
                    .h(height)
                    .bg(color)
            };
            if let Some(place) = place_mark {
                things.push(
                    bar(place.top(), place.size.height, mark_color)
                        .debug_selector(|| "asked-place".into())
                        .opacity(shows)
                        .into_any_element(),
                );
            }
            // A row that can be chosen has the line of that already.
            if question.visit.is_none()
                && question.top_row.is_none_or(|top| top == page.top_row)
                && chosen_row(editor.read(cx)).is_none()
            {
                let height = page.line_height;
                things.push(
                    bar(question.y - room.top() - height / 2., height, pen.quiet)
                        .debug_selector(|| "asked-line".into())
                        .opacity(shows)
                        .into_any_element(),
                );
            }
            if let Some(thread) = thread {
                things.push(
                    div()
                        .absolute()
                        .left(thread.x)
                        .top(thread.from.min(thread.to))
                        .w(px(1.))
                        .h((thread.from - thread.to).abs())
                        .bg(line_color)
                        .into_any_element(),
                );
            }

            if is_wide {
                let build = |note: &Self, window: &mut Window, cx: &mut Context<Self>| {
                    let words = note.words(question, &pen, now, window, cx);
                    note.with_keys(words, is_open, cx).w(width)
                };
                let available = size(AvailableSpace::Definite(width), AvailableSpace::MinContent);
                let height = build(self, window, cx)
                    .into_any_element()
                    .layout_as_root(available, window, cx)
                    .height;
                let least = px(12.);
                let lowest = (room.size.height - height - px(16.)).max(least);
                let first_line = pen.size * 1.36;
                let home = (question.y - room.top() - first_line / 2.).clamp(least, lowest);
                // Once it stands aside it stays there, also when its own place is free again.
                let before = (home + question.aside.get()).clamp(least, lowest);
                let clear = if question.makes_room(now) {
                    Some(before)
                } else {
                    clear_place(before, home, height, least..lowest, &taken)
                };
                let top = clear.unwrap_or(before);
                question.aside.set(top - home);
                let slide = px(-8.) * (1. - shows);
                box_at = is_open.then_some(top - px(8.)..top + height + px(8.));
                things.push(
                    build(self, window, cx)
                        .absolute()
                        .left(beside + slide)
                        .top(top)
                        // Nowhere is there room, and it has to be read.
                        .when(clear.is_none(), |words| words.bg(page_color))
                        .opacity(shows)
                        .into_any_element(),
                );
            } else {
                let words = self.words(question, &pen, now, window, cx);
                let top = room.bottom() - self.foot_height.get();
                let cut = line_cut_at(editor, top, cx);
                foot = Some(foot_below_line(
                    self.with_keys(words, is_open, cx)
                        .w_full()
                        .bg(page_color)
                        .border_t_1()
                        .border_color(line_color)
                        .pl(column.left)
                        .pr(room.size.width - column.left - column.width)
                        .pt(px(12.))
                        .pb(px(16.))
                        .opacity(shows)
                        .into_any_element(),
                    self.foot_height.clone(),
                    cut,
                    cx,
                ));
            }
        }
        taken.extend(box_at);
        if is_wide {
            things.extend(self.draw_kept(
                &pen, editor, room, beside, width, &taken, now, &mut moves, window, cx,
            ));
        }
        self.painted.extend(painted);
        // Where the keys can still be sent back to, see `NoteAsked::returning`.
        if !is_open && self.returning.is_some() {
            things.push(div().track_focus(&self.focus).into_any_element());
        }
        if moves {
            window.request_animation_frame();
        }
        let over_page = div()
            .relative()
            .size_full()
            .overflow_hidden()
            .children(things);
        LayerElements {
            over_page: Some(over_page.into_any_element()),
            foot,
        }
    }

    /// The formulas on the page that have the sign which is meant.
    fn lit(
        &self,
        question: &Question,
        editor: &Entity<Editor>,
        window: &Window,
        cx: &App,
    ) -> Vec<Lit> {
        let Some(meant) = question.lit.as_ref() else {
            return Vec::new();
        };
        let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
        let colors = cx.theme().colors();
        let (ink, lit) = (colors.editor_foreground, colors.text_accent);
        formulas_on_page(editor, cx)
            .into_iter()
            // The sheet lies on the rest of the others.
            .filter(|formula| formula.rows_shown >= formula.rows.len())
            .filter_map(|formula| {
                let place = place_of_cut(&formula, &snapshot);
                let cut = self.cuts.get(&place)?.as_ref()?;
                let scale = window.scale_factor();
                cut.light(meant, formula.picture, scale, formula.paper, ink, lit)
            })
            .collect()
    }

    fn words(
        &self,
        question: &Question,
        pen: &Pen,
        now: Instant,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let is_asked = question.stage != Stage::Asking;
        let is_meant = question.is_meant();
        let caret = || div().w(px(1.5)).h(pen.size * 1.15).mx(px(2.)).bg(pen.ink);
        let sign = match &question.texts.sign {
            Some(sign) => {
                let color = if is_meant {
                    pen.ink
                } else {
                    pen.quiet.opacity(0.7)
                };
                Some(pen.words(sign, false, 1., color, window, cx))
            }
            None => {
                (!question.typed.is_empty()).then(|| pen.said(&question.typed, false, 1., pen.ink))
            }
        };
        let is_own_question =
            question.texts.sign.is_none() && crate::signs::is_question(&question.typed);
        let asks = div()
            .debug_selector(|| "asked-question".into())
            .flex()
            .flex_row()
            .items_center()
            // All as text with formulas, so that they stand on one baseline.
            .when(!is_own_question, |this| {
                this.child(
                    pen.words(&self.what_is, true, 1., pen.quiet, window, cx)
                        .debug_selector(|| "asked-what-is".into())
                        .mr(pen.size * 0.28),
                )
            })
            .when(!is_asked && !is_meant, |this| this.child(caret()))
            .children(sign)
            .when(!is_asked && is_meant, |this| this.child(caret()))
            .when(is_asked, |this| {
                this.child(pen.words(&self.question_mark, true, 1., pen.quiet, window, cx))
            });
        let asks = if question.is_about_row {
            let above = question.reading.as_ref().zip(question.at());
            let has_above = above.is_none_or(|(reading, at)| reading.has_row_above(at));
            let words = if has_above {
                ABOUT_ROW
            } else {
                ABOUT_FIRST_ROW
            };
            pen.said(words, true, 1., pen.quiet)
                .debug_selector(|| "asked-question".into())
        } else {
            asks
        };
        let comes = question.answer_show.at(now);
        let hint = |size| {
            let text = question.texts.hint.as_deref()?;
            let answer = question.texts.answer.clone()?;
            let enabled = self.question.is_some() && comes > 0. && question.show.at(now) > 0.;
            Some(pen.hint(text, size, enabled, answer, cx))
        };
        let answer = question.texts.answer.as_ref().map(|answer| {
            let words = match question.stage {
                Stage::Answered(_) => pen
                    .words(answer, false, 1., pen.ink, window, cx)
                    .debug_selector(|| "asked-answer".into()),
                // What the note does not say itself leans, and is a little quieter.
                Stage::General => pen
                    .words(answer, true, 1., pen.ink.opacity(NOT_THE_NOTE), window, cx)
                    .debug_selector(|| "asked-general".into()),
                Stage::Agent(_) => pen
                    .words(answer, true, 1., pen.ink.opacity(NOT_THE_NOTE), window, cx)
                    .debug_selector(|| "asked-answer".into()),
                _ => hint(0.92)
                    .unwrap_or_else(|| pen.words(answer, true, 0.92, pen.quiet, window, cx))
                    .debug_selector(|| "asked-silent".into()),
            };
            words.mt(pen.size * 0.35).opacity(comes)
        });
        let is_agents = matches!(question.stage, Stage::Agent(_));
        let from = if is_agents {
            "asked-by-agent"
        } else {
            "asked-from"
        };
        let place = question.texts.place.as_ref().map(|place| {
            let words = || pen.words(place, true, 0.82, pen.quiet, window, cx);
            let line = match &question.stage {
                Stage::Agent(_) => hint(0.82).unwrap_or_else(words),
                Stage::Elsewhere(_) | Stage::General => words().children(hint(0.82)),
                _ => words(),
            };
            line.debug_selector(|| from.into())
                .mt(pen.size * 0.3)
                .opacity(comes)
        });
        let notice = question.notice.as_ref().map(|notice| {
            pen.said(notice, true, 0.82, pen.ink)
                .debug_selector(|| "asked-notice".into())
                .mt(pen.size * 0.5)
        });
        div()
            .flex()
            .flex_col()
            .child(asks)
            .children(answer)
            .children(place)
            .children(notice)
    }

    /// Only an open question has the keys.
    fn with_keys(&self, words: Div, is_open: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let this = words.id("suzuri-asked");
        if !is_open {
            return this;
        }
        let (focus, note) = (self.focus.clone(), cx.entity());
        let is_typed = self.question.as_ref().is_some_and(Question::is_typed);
        let context = if self.is_chat_near(cx) {
            ANSWERED_CONTEXT
        } else if is_typed {
            TYPED_CONTEXT
        } else {
            KEY_CONTEXT
        };
        this.debug_selector(|| "asked".into())
            // The foot can stand over a different formula.
            .block_mouse_except_scroll()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|note, _, window, cx| {
                    cx.stop_propagation();
                    note.go_home(window, cx);
                }),
            )
            .key_context(context)
            .track_focus(&self.focus)
            .on_action(cx.listener(|note, _: &editor::actions::Undo, _, cx| {
                note.undo_typing(false, cx);
            }))
            .on_action(cx.listener(|note, _: &editor::actions::Redo, _, cx| {
                note.undo_typing(true, cx);
            }))
            .on_action(cx.listener(|note, _: &NextSign, window, cx| note.turn(1, window, cx)))
            .on_action(cx.listener(|note, _: &PreviousSign, window, cx| note.turn(-1, window, cx)))
            .on_action(cx.listener(|note, _: &Confirm, window, cx| note.enter(window, cx)))
            .on_action(cx.listener(|note, _: &Erase, _, cx| note.erase(cx)))
            .on_action(cx.listener(|note, _: &LookThere, window, cx| {
                note.look_there(window, cx);
            }))
            .on_action(
                cx.listener(|note, _: &OpenChat, window, cx| note.open_chat(false, window, cx)),
            )
            .on_action(cx.listener(|note, _: &PutAway, window, cx| {
                note.put_away(window, cx);
            }))
            .on_action(cx.listener(|note, _: &AskHere, window, cx| note.ask(window, cx)))
            .on_key_up(cx.listener(|note, event, window, cx| note.key_up(event, window, cx)))
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, (), window, cx| {
                        let handler = ElementInputHandler::new(bounds, note);
                        window.handle_input(&focus, handler, cx);
                    },
                )
                .absolute()
                .size_full(),
            )
    }

    /// The answers that were kept, each at the line it was asked at, one under the
    /// other. They step aside for an open question.
    /// Each stands by its line. Where something else stands it fades away for as long as that is
    /// there, and it never moves.
    fn draw_kept(
        &mut self,
        pen: &Pen,
        editor: &Entity<Editor>,
        room: Bounds<Pixels>,
        left: Pixels,
        width: Pixels,
        taken: &[Range<Pixels>],
        now: Instant,
        moves: &mut bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let mut floor = Pixels::MIN;
        let mut lines = Vec::new();
        let is_away = self
            .question
            .as_ref()
            .is_some_and(|question| question.visit.is_some());
        let drawn = editor.read(cx).drawn_text();
        for line in &mut self.kept {
            let bounds = match (&line.thing, &drawn) {
                (Some(thing), _) => bounds_of(editor, thing, cx),
                _ => None,
            };
            let row = drawn.as_ref().and_then(|drawn| {
                use editor::display_map::ToDisplayPoint as _;
                drawn.row_bounds(line.anchor.to_display_point(drawn.snapshot()).row())
            });
            // The row in a long paragraph, or the box it is in.
            let Some(bounds) = row.or(bounds) else {
                continue;
            };
            if bounds.bottom() <= room.top() || bounds.top() >= room.bottom() {
                continue;
            }
            let build = |window: &Window, cx: &App| {
                pen.words(&line.text, false, 0.84, pen.quiet, window, cx)
                    .w(width)
            };
            let available = size(AvailableSpace::Definite(width), AvailableSpace::MinContent);
            let height = build(window, cx)
                .into_any_element()
                .layout_as_root(available, window, cx)
                .height;
            let first_line = pen.size * 0.84 * 1.36;
            let beside = bounds.center().y.min(bounds.top() + self.line_height / 2.);
            let top = (beside - room.top() - first_line / 2.).max(floor);
            floor = top + height + px(10.);
            let (clear, lasts) = if is_free(top, height, taken) {
                (1., COME)
            } else {
                (0., GIVE_WAY)
            };
            line.clear.go(clear, now, lasting(lasts, cx), now);
            *moves |= line.show.moves(now) || line.clear.moves(now);
            let clear = line.clear.at(now);
            if clear <= 0. || is_away {
                continue;
            }
            let shows = line.show.at(now);
            lines.push(
                build(window, cx)
                    .debug_selector(|| "asked-kept".into())
                    .absolute()
                    .left(left - px(5.) * (1. - shows))
                    .top(top)
                    .opacity(shows * clear)
                    .into_any_element(),
            );
        }
        lines
    }
}

fn is_free(top: Pixels, height: Pixels, taken: &[Range<Pixels>]) -> bool {
    // Room that is exactly as high is enough.
    let slack = px(0.1);
    taken
        .iter()
        .all(|taken| top + slack >= taken.end || taken.start + slack >= top + height)
}

/// Where something of this height stands clear of what is `taken`: where it was, or else in its own
/// place, or the nearest below that, or the nearest above.
fn clear_place(
    before: Pixels,
    home: Pixels,
    height: Pixels,
    room: Range<Pixels>,
    taken: &[Range<Pixels>],
) -> Option<Pixels> {
    let below = taken.iter().map(|taken| taken.end);
    let below = below.filter(|top| *top >= home && *top <= room.end);
    let above = taken.iter().map(|taken| taken.start - height);
    let above = above.filter(|top| *top <= home && *top >= room.start);
    let mut below = below.collect::<Vec<_>>();
    below.sort_by(|a, b| a.as_f32().total_cmp(&b.as_f32()));
    let mut above = above.collect::<Vec<_>>();
    above.sort_by(|a, b| b.as_f32().total_cmp(&a.as_f32()));
    [before, home]
        .into_iter()
        .chain(below)
        .chain(above)
        .find(|top| is_free(*top, height, taken))
}

/// Out to the place, a moment there, and back.
fn thread_at(since: Instant, now: Instant, from: Pixels, to: Pixels, x: Pixels) -> Thread {
    let gone = now.saturating_duration_since(since).as_secs_f32() / THREAD.as_secs_f32();
    let reach = if gone < 0.45 {
        gently(gone / 0.45)
    } else {
        1. - gently((gone - 0.62) / 0.38)
    };
    Thread {
        x,
        from,
        to: from + (to - from) * reach,
    }
}

/// What of the page is not the place.
fn around(page: Bounds<Pixels>, hole: Option<Bounds<Pixels>>) -> Vec<Bounds<Pixels>> {
    let Some(hole) = hole.map(|hole| hole.intersect(&page)) else {
        return vec![page];
    };
    [
        (page.origin, point(page.right(), hole.top())),
        (point(page.left(), hole.bottom()), page.bottom_right()),
        (point(page.left(), hole.top()), hole.bottom_left()),
        (hole.top_right(), point(page.right(), hole.bottom())),
    ]
    .into_iter()
    .map(|(from, to)| Bounds::from_corners(from, to))
    .filter(|part| part.size.width > px(0.) && part.size.height > px(0.))
    .collect()
}
