//! Typing over the results of a folder search starts the next search.
//!
//! Enter in the search box moves the focus into the results, which show the
//! notes themselves. Whoever typed the next search without noticing replaced
//! the match in the note, and it was saved a second later. The results are
//! read only now (see `Editor::set_is_results_list`), and what is typed or
//! pasted there goes to the search box in place of the old search.

use super::ProjectSearchView;
use editor::{Editor, EditorEvent, actions::Paste};
use gpui::{Context, Entity, EntityInputHandler as _, Focusable as _, Subscription, Window};

impl ProjectSearchView {
    pub(super) fn send_typing_to_query(
        results_editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(
            results_editor,
            window,
            |this, results_editor, event, window, cx| {
                let EditorEvent::InputHandled { text, .. } = event else {
                    return;
                };
                if !results_editor.read(cx).read_only(cx) {
                    return;
                }
                // A dead key or an input method announces text before it is finished.
                let is_unfinished = results_editor.update(cx, |results_editor, cx| {
                    let is_marked = results_editor.marked_text_range(window, cx).is_some();
                    results_editor.unmark_text(window, cx);
                    is_marked
                });
                // Space is often pressed to scroll, and no search starts with it.
                if text.trim().is_empty() && !this.query_is_focused(window, cx) {
                    return;
                }
                this.focus_query_to_replace_it(window, cx);
                this.query_editor.update(cx, |query_editor, cx| {
                    if is_unfinished {
                        query_editor.replace_and_mark_text_in_range(None, text, None, window, cx);
                    } else {
                        query_editor.replace_text_in_range(None, text, window, cx);
                    }
                });
            },
        )
    }

    /// Only reached when the results did not take the paste themselves, which
    /// they do with the setting `edit_in_results`.
    pub(super) fn paste_into_query(
        &mut self,
        paste: &Paste,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_query_to_replace_it(window, cx);
        self.query_editor
            .update(cx, |query_editor, cx| query_editor.paste(paste, window, cx));
    }

    /// Quick typing reaches the results until the next frame is drawn, although
    /// the search box has the focus. That text belongs behind the first letter.
    fn focus_query_to_replace_it(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.query_is_focused(window, cx) {
            self.focus_query_editor(window, cx);
            // An opening bracket in a regex would be put around the old search.
            self.query_editor
                .update(cx, |query_editor, _| query_editor.suspend_auto_surround());
        }
    }

    fn query_is_focused(&self, window: &Window, cx: &Context<Self>) -> bool {
        self.query_editor.focus_handle(cx).is_focused(window)
    }
}
