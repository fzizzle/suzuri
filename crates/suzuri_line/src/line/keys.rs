//! How keys choose and confirm a row or wish. `go.rs` opens what was chosen.

use super::*;

impl TheLine {
    // --- Keys ---

    fn select_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.help_notice = None;
        if self.wish.is_some() {
            // Down goes on to what the notes have.
            if !self.rows.is_empty() {
                self.take_back(window, cx);
                self.wish = None;
            }
        } else {
            if !self.new_note_waits && self.chosen + 1 < self.rows.len() {
                self.chosen += 1;
            }
            self.choose_new_note();
        }
        self.tick_soon(window, cx);
        cx.notify();
    }

    fn select_previous(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.help_notice = None;
        self.chosen = self.chosen.saturating_sub(1);
        self.choose_new_note();
        self.first = self.first.min(self.chosen);
        self.typeset(cx);
        self.tick_soon(window, cx);
        cx.notify();
    }

    /// The offer of a new note is meant once an arrow has gone to it.
    fn choose_new_note(&mut self) {
        if self.is_new_note(self.chosen) {
            self.new_note_waits = false;
            self.new_note_chosen = true;
        }
    }

    pub(super) fn move_down(&mut self, _: &MoveDown, window: &mut Window, cx: &mut Context<Self>) {
        self.select_next(window, cx);
    }

    pub(super) fn move_up(&mut self, _: &MoveUp, window: &mut Window, cx: &mut Context<Self>) {
        self.select_previous(window, cx);
    }

    pub(super) fn move_page(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.rows.is_empty() || self.wish.is_some() {
            return;
        }
        let count = self.fitting.max(1);
        let shift = |index: usize| {
            if down {
                index + count
            } else {
                index.saturating_sub(count)
            }
        };
        self.chosen = shift(self.chosen).min(self.rows.len() - 1);
        self.first = shift(self.first).min(self.rows.len().saturating_sub(count));
        self.help_notice = None;
        self.choose_new_note();
        self.typeset(cx);
        self.tick_soon(window, cx);
        cx.notify();
    }

    /// The rows go with the wheel, and the choice stays where it is as long as it shows.
    pub(super) fn turn_wheel(
        &mut self,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.phase, Phase::Open)
            || self.wish.is_some()
            || self.fitting == 0
            || self.row_step <= px(0.)
        {
            return;
        }
        self.wheeled += event.delta.pixel_delta(window.line_height()).y;
        let rows = (self.wheeled / self.row_step) as i32;
        if rows == 0 {
            return;
        }
        self.wheeled -= self.row_step * rows as f32;
        let count = rows.unsigned_abs() as usize;
        let last_first = self.rows.len().saturating_sub(self.fitting);
        let first = if rows > 0 {
            self.first.saturating_sub(count)
        } else {
            (self.first + count).min(last_first).max(self.first)
        };
        if first == self.first {
            self.wheeled = px(0.);
            return;
        }
        self.first = first;
        self.chosen = self.chosen.max(first);
        self.choice_follows = true;
        self.help_notice = None;
        self.typeset(cx);
        self.tick_soon(window, cx);
        cx.notify();
    }

    /// A click on a hint does what it says.
    pub(super) fn press(&mut self, press: Press, window: &mut Window, cx: &mut Context<Self>) {
        match press {
            Press::Enter => self.confirm_in(Opens::Here, window, cx),
            Press::Escape => self.cancel(&menu::Cancel, window, cx),
            // The rest, and not only the next row.
            Press::Down if self.wish.is_none() && !self.new_note_waits => {
                self.move_page(true, window, cx)
            }
            Press::Down => self.select_next(window, cx),
            Press::Help => self
                .input
                .update(cx, |input, cx| input.set_text("?", window, cx)),
        }
    }

    pub(super) fn menu_next(
        &mut self,
        _: &menu::SelectNext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_next(window, cx);
    }

    pub(super) fn menu_previous(
        &mut self,
        _: &menu::SelectPrevious,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_previous(window, cx);
    }

    pub(super) fn cancel(&mut self, _: &menu::Cancel, window: &mut Window, cx: &mut Context<Self>) {
        self.take_back(window, cx);
        self.leave(window, cx);
        // Nothing was chosen, so what is typed next is for whoever had the keys.
        if let Some(side) = &self.side {
            side.focus(window, cx);
        }
    }

    pub(super) fn confirm(
        &mut self,
        _: &menu::Confirm,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.confirm_in(Opens::Here, window, cx);
    }

    pub(super) fn confirm_beside(
        &mut self,
        _: &menu::SecondaryConfirm,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.confirm_in(Opens::Beside, window, cx);
    }

    pub(super) fn confirm_in(&mut self, opens: Opens, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.phase, Phase::Open) {
            return;
        }
        if self.wish.is_some() {
            self.confirm_wish(window, cx);
            return;
        }
        if let Some(reply) = self.waiting.take() {
            // Enter says that the word is whole. What is not there is told, and not begun.
            let has_name = !reply.0.names.is_empty();
            self.show(reply, window, cx);
            if has_name {
                self.enter(self.chosen, opens, window, cx);
            }
            self.tick_soon(window, cx);
            return;
        }
        if self.is_asking {
            self.is_confirmed = Some(opens);
            return;
        }
        self.enter(self.chosen, opens, window, cx);
    }

    /// Goes where Enter leads, which is not to a new note that waits for Down.
    pub(super) fn enter(
        &mut self,
        index: usize,
        opens: Opens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A click has no key to let go of. Only Enter can stand in for holding Space.
        if let Some(Target::Help(item)) = self.rows.get(index).map(|row| &row.target)
            && matches!(item.entry, help::Entry::Hint(hint) if hint.action == "study::LookAtRow")
            && item.why_not.is_none()
            && let Some(page) = self.page.as_ref().filter(|page| page.has_choice())
        {
            let note = page.note.clone();
            self.end(window, cx);
            window.defer(cx, move |window, cx| {
                suzuri_study::hold_row(&note, window, cx);
            });
            return;
        }
        if !(self.new_note_waits && self.is_new_note(index)) {
            self.go(index, opens, window, cx);
        }
    }

    fn confirm_wish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = &mut self.wish else {
            return;
        };
        let deed = shown.wish.deed;
        if (deed == wishes::RENAME || deed == wishes::DELETE) && shown.nothing.is_none() {
            // The file can disappear between typing the command and pressing Enter.
            shown.nothing = wishes::hindrance(deed, window, cx);
            cx.notify();
        }
        if shown.nothing.is_some() {
            // The next words are meant for the name field, never the note.
            if deed != wishes::RENAME {
                self.leave(window, cx);
            }
        } else if let Some((deed, granted)) = self.granted.take() {
            granted.keep(deed, self.fs.clone(), cx);
            if let Some(page) = &mut self.page {
                page.is_laid_out_anew |= matches!(deed, Deed::Letters(_) | Deed::Width(_));
                if deed == Deed::Cover {
                    page.forget_choice();
                }
            }
            self.leave(window, cx);
        } else if matches!(deed, Deed::List(_)) {
            let word = shown.wish.phrases.first().copied().unwrap_or_default();
            self.input
                .update(cx, |input, cx| input.set_text(word, window, cx));
        } else if wishes::is_seen(deed) {
            // Keep the preview until Enter or Escape. A new command
            // replaces the old one instead of becoming a new note name.
            self.grant(window, cx);
            if matches!(deed, Deed::Letters(_) | Deed::Width(_)) {
                self.input.update(cx, |input, cx| {
                    input.select_all(&editor::actions::SelectAll, window, cx)
                });
            }
            self.tick_soon(window, cx);
            cx.notify();
        } else if deed == Deed::Uncover {
            if let Some(page) = &self.page {
                page.note.update(cx, |note, cx| {
                    uncover_below(note, window, cx);
                });
            }
            self.leave(window, cx);
        } else {
            self.do_command(deed, window, cx);
        }
    }

    pub(super) fn do_command(&mut self, deed: Deed, window: &mut Window, cx: &mut Context<Self>) {
        let Some(action) = wishes::action(deed, cx) else {
            return;
        };
        let workspace = self.workspace.clone();
        let has_page = self.page.is_some();
        self.end(window, cx);
        if deed == Deed::Command("markdown::AskMeLater")
            && let Some(page) = &self.page
        {
            // The question measures the last drawing. The first frame puts the row
            // back where it was before the line opened. Frame callbacks run before drawing.
            let focus = page.note.focus_handle(cx);
            window.on_next_frame(move |window, _| {
                window.on_next_frame(move |window, cx| {
                    if focus.is_focused(window) {
                        window.dispatch_action(action, cx);
                    }
                });
            });
            return;
        }
        window.defer(cx, move |window, cx| {
            // Without a note the keys may be at the side, where nobody knows the way back.
            if !has_page && let Some(workspace) = workspace.upgrade() {
                let pane = workspace.read(cx).active_pane().focus_handle(cx);
                pane.focus(window, cx);
            }
            if deed == wishes::RENAME || deed == wishes::DELETE {
                if let Some(workspace) = workspace.upgrade() {
                    workspace.update(cx, |workspace, cx| change_file(workspace, deed, window, cx));
                }
                return;
            }
            // Toggle closes only a focused chat. Do not open it or close a neighbouring panel.
            if deed == Deed::Command("agent::Toggle") {
                let Some(workspace) = workspace.upgrade() else {
                    return;
                };
                let chat = workspace.read(cx).all_docks().into_iter().find_map(|dock| {
                    let panel = dock.read(cx).visible_panel()?;
                    (panel.persistent_name() == "AgentPanel")
                        .then(|| panel.activation_focus_handle(cx))
                });
                let Some(chat) = chat else { return };
                chat.focus(window, cx);
            }
            window.dispatch_action(action, cx);
        });
    }
}
