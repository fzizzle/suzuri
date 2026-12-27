//! What a look says where it has nothing to show: that nothing is noted about the row, with the
//! agent to ask if there is one, or why what is noted cannot be shown. It stands beside the row,
//! or at the foot of a narrow window, for as long as Space is down.

use gpui::{
    InteractiveElement as _, MouseButton, StatefulInteractiveElement as _,
    prelude::FluentBuilder as _,
};
use markdown_live_preview::{ThingKind, bounds_of};
use project::DisableAiSettings;

use super::*;

const NOTHING: &str = "Nothing is noted about this row.";
const ENTER_ASKS: &str = "Enter asks Claude.";
/// How long the offer to ask Claude has to stand before Enter says yes to it. One that comes sooner
/// was pressed for something else.
pub const BEFORE_YES: Duration = Duration::from_millis(400);
const ABOVE_IS_OFF: &str = "The row above is off the page.";
const UNSHOWN: &str = "What is noted about this row cannot be shown.";

/// As a question about a sign stands, which comes in the same place.
const BESIDE: Pixels = px(34.);
const RIGHT: Pixels = px(18.);
const LEAST_WIDTH: Pixels = px(156.);
const MOST_WIDTH: Pixels = px(250.);

type AskRow = Rc<dyn Fn(&Entity<Editor>, Thing, &mut Window, &mut App)>;

struct AsksRow(AskRow);

impl Global for AsksRow {}

/// Who is asked why a row follows from the one above, from now on and in every note. Without
/// anybody a look only says that nothing is noted.
pub fn on_ask_row(cx: &mut App, ask: AskRow) {
    cx.set_global(AsksRow(ask));
}

pub(super) fn asks_row(editor: &Editor, cx: &App) -> Option<AskRow> {
    let ask = cx.try_global::<AsksRow>()?.0.clone();
    let buffer = editor.buffer().read(cx).as_singleton();
    let is_off = DisableAiSettings::is_ai_disabled_for_buffer(buffer.as_ref(), cx);
    (!is_off).then_some(ask)
}

/// Why there is nothing to show for a row that is meant.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Silence {
    Unknown,
    Covered,
    /// Something is noted, but not without the row above.
    AboveIsOff,
    /// Something is noted, but it cannot be told where on the page it belongs.
    Unshown,
}

/// The line that says so.
pub(super) struct Nothing {
    row: Thing,
    words: &'static str,
    /// Enter asks the agent.
    can_ask: bool,
    /// Since when it stands, or an Enter was too soon to mean it.
    since: Instant,
    is_enter_down: bool,
    presence: Presence,
    /// Until it has faded.
    going: Option<Task<()>>,
}

impl Nothing {
    pub(super) fn is_open(&self) -> bool {
        self.going.is_none()
    }
}

impl NoteStudy {
    /// Space has been held on a row of which nothing is known. Called once for each time.
    pub(super) fn held_on_unknown(&mut self, row: &Thing, cx: &mut Context<Self>) {
        self.offer_to_ask(row, NOTHING, cx);
    }

    /// Space has been held on a row whose note has no place on the page.
    pub(super) fn held_on_unshown(&mut self, row: &Thing, cx: &mut Context<Self>) {
        self.offer_to_ask(row, UNSHOWN, cx);
    }

    /// The offer to ask about a formula, and where that cannot be done, `otherwise`.
    fn offer_to_ask(&mut self, row: &Thing, otherwise: &'static str, cx: &mut Context<Self>) {
        let editor = self.editor.upgrade();
        let can_ask = matches!(row.kind, ThingKind::Formula | ThingKind::FormulaRow { .. })
            && editor.is_some_and(|editor| asks_row(editor.read(cx), cx).is_some());
        let words = if can_ask { ENTER_ASKS } else { otherwise };
        self.say_nothing(row, words, can_ask, cx);
    }

    /// Space has been held on a row whose step cannot be shown now.
    pub(super) fn held_without_above(&mut self, row: &Thing, cx: &mut Context<Self>) {
        self.say_nothing(row, ABOVE_IS_OFF, false, cx);
    }

    pub(super) fn say_nothing(
        &mut self,
        row: &Thing,
        words: &'static str,
        can_ask: bool,
        cx: &mut Context<Self>,
    ) {
        let now = cx.background_executor().now();
        self.nothing = Some(Nothing {
            row: row.clone(),
            words,
            can_ask,
            since: now,
            is_enter_down: false,
            presence: Presence {
                from: 0.,
                since: now,
                is_rising: true,
            },
            going: None,
        });
        self.keep_layer(cx);
        self.redraw(cx);
    }

    /// Enter while the line stands. Returns false where that means nothing here.
    pub(super) fn ask_the_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let is_offered = matches!(self.key, Key::Looking)
            && self
                .nothing
                .as_ref()
                .is_some_and(|nothing| nothing.can_ask && nothing.is_open());
        if !is_offered || self.is_kept_from_view(cx) {
            return false;
        }
        let Some(editor) = self.editor.upgrade() else {
            return false;
        };
        let Some(ask) = asks_row(editor.read(cx), cx) else {
            return false;
        };
        let now = cx.background_executor().now();
        if let Some(nothing) = &mut self.nothing {
            let is_repeat = std::mem::replace(&mut nothing.is_enter_down, true);
            if window.is_key_repeat()
                || is_repeat
                || now.saturating_duration_since(nothing.since) < BEFORE_YES
            {
                nothing.since = now;
                nothing.words = "Enter again.";
                self.redraw(cx);
                return true;
            }
        }
        let Some(nothing) = self.nothing.take() else {
            return false;
        };
        self.key = Key::Spent;
        // The question comes in the same place.
        self.beside.clear();
        self.keep_layer(cx);
        self.redraw(cx);
        window.defer(cx, move |window, cx| ask(&editor, nothing.row, window, cx));
        true
    }

    pub(super) fn let_go_of_enter(&mut self) {
        if let Some(nothing) = &mut self.nothing {
            nothing.is_enter_down = false;
        }
    }

    /// The line fades away. Returns false when there is none.
    pub(super) fn say_no_more(&mut self, cx: &mut Context<Self>) -> bool {
        let now = cx.background_executor().now();
        let Some(nothing) = self.nothing.as_mut().filter(|nothing| nothing.is_open()) else {
            return false;
        };
        nothing.presence.turn(false, now);
        nothing.going = Some(cx.spawn(async move |note, cx| {
            cx.background_executor().timer(FADING).await;
            note.update(cx, |note, cx| note.drop_nothing(cx)).ok();
        }));
        self.redraw(cx);
        true
    }

    /// Takes the line off the page at once.
    pub(super) fn drop_nothing(&mut self, cx: &mut Context<Self>) {
        if self.nothing.take().is_some() {
            self.keep_layer(cx);
            self.redraw(cx);
        }
    }

    pub(super) fn with_nothing(
        &mut self,
        mut under: LayerElements,
        page: &TextOverlayContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> LayerElements {
        let (Some(nothing), Some(editor)) = (&self.nothing, self.editor.upgrade()) else {
            return under;
        };
        let Some(row) = bounds_of(&editor, &nothing.row, cx) else {
            return under;
        };
        let presence = nothing.presence.at(cx.background_executor().now());
        if presence < 1. {
            window.request_animation_frame();
        }
        let room = page.text_bounds;
        let column = text_column(page, &editor, window, cx);
        let (font, note_size) = text_font(&editor, cx);
        let size = note_size * 0.9 * 0.92;
        let colors = cx.theme().colors();
        let ink = colors.text_muted;
        let hover = colors.text;
        let (words, can_ask) = (nothing.words, nothing.can_ask);
        let say = |cx: &Context<Self>| {
            div()
                .font(font.clone())
                .italic()
                .text_size(size)
                .line_height(size * 1.36)
                .text_color(ink)
                .debug_selector(|| "study-nothing".into())
                .when(!can_ask, |line| line.child(words))
                .when(can_ask, |line| {
                    line.flex().child(
                        div()
                            .id("study-ask")
                            .debug_selector(|| "study-ask".into())
                            .child(words)
                            .when(nothing.is_open() && presence > 0., |offer| {
                                offer
                                    .block_mouse_except_scroll()
                                    .cursor_pointer()
                                    .hover(|word| word.text_color(hover))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .on_click(cx.listener(
                                        |note, event: &gpui::ClickEvent, window, cx| {
                                            cx.stop_propagation();
                                            if !event.is_keyboard()
                                                && event.click_count() == 1
                                                && !event.modifiers().modified()
                                            {
                                                note.ask_the_agent(window, cx);
                                                note.let_go_of_enter();
                                            }
                                        },
                                    ))
                            }),
                    )
                })
        };
        let beside = column.left + column.width + BESIDE;
        let width = (room.size.width - beside - RIGHT).min(MOST_WIDTH);
        if width < LEAST_WIDTH {
            let words = say(cx).flex().flex_row().flex_wrap().gap_x(size * 0.4);
            let foot = reason::foot(words, column, room, cx).opacity(presence);
            under.foot = Some(foot.into_any_element());
            return under;
        }
        let available = gpui::size(AvailableSpace::Definite(width), AvailableSpace::MinContent);
        let extent = say(cx)
            .w(width)
            .into_any_element()
            .layout_as_root(available, window, cx);
        let least = room.top() + px(12.);
        let lowest = (room.bottom() - extent.height - px(16.)).max(least);
        let top = (row.center().y - size * 0.68).clamp(least, lowest);
        let bounds = Bounds::new(
            point(room.left() + beside, top),
            gpui::size(width, extent.height),
        );
        self.beside.push(bounds);
        let line = say(cx)
            .absolute()
            .left(beside)
            .top(top - room.top())
            .w(width)
            .opacity(presence);
        under.over_page = Some(
            div()
                .relative()
                .w(room.size.width)
                .h(room.size.height)
                .children(
                    under
                        .over_page
                        .map(|under| div().absolute().inset_0().child(under)),
                )
                .child(line)
                .into_any_element(),
        );
        under
    }
}

#[cfg(test)]
impl NoteStudy {
    pub(crate) fn says_under_sheet(&self) -> bool {
        self.nothing
            .as_ref()
            .is_some_and(|nothing| nothing.words == crate::UNDER_SHEET && !nothing.can_ask)
    }
}
