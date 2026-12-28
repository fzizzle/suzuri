//! SUZURI: One Quit at a time. A discard waits for the last answer.

use super::*;

struct ActiveQuit(std::rc::Weak<Quitting>);
impl Global for ActiveQuit {}

pub(super) fn current(intent: CloseIntent, cx: &App) -> Option<Rc<Quitting>> {
    if intent != CloseIntent::Quit {
        return None;
    }
    cx.try_global::<ActiveQuit>()?.0.upgrade()
}

impl Pane {
    pub(super) fn at_risk(&self, item: &dyn ItemHandle, disconnected: bool, cx: &App) -> bool {
        // A disconnected buffer is read-only, so is_dirty no longer tells us.
        self.would_be_lost(item, cx)
            || disconnected
                && item
                    .read_only_toggle_buffer(cx)
                    .is_some_and(|buffer| buffer.read(cx).has_unsaved_edits())
    }
}

impl Workspace {
    pub(super) fn at_risk<'a>(&'a self, cx: &'a App) -> impl Iterator<Item = &'a dyn ItemHandle> {
        let disconnected = self.project.read(cx).is_disconnected(cx);
        self.panes.iter().flat_map(move |pane| {
            let pane = pane.read(cx);
            pane.items()
                .map(Box::as_ref)
                .filter(move |item| pane.at_risk(*item, disconnected, cx))
        })
    }
}

#[derive(Default)]
pub(super) struct Quitting {
    pub(super) checked: RefCell<TextsThen>,
    pub(super) discard: RefCell<TextsThen>,
}

pub(super) async fn prepare_windows_to_quit(
    workspace_windows: &[WindowHandle<MultiWorkspace>],
    cx: &mut AsyncApp,
) -> bool {
    if cx.update(|cx| current(CloseIntent::Quit, cx).is_some()) {
        return false;
    }
    let quit = Rc::new(Quitting::default());
    cx.update(|cx| cx.set_global(ActiveQuit(Rc::downgrade(&quit))));
    let mut pending = workspace_windows.to_vec();
    while !pending.is_empty() {
        for window in pending.drain(..) {
            let ready = prepare_window_to_close(window, CloseIntent::Quit, cx).await;
            if ready.log_err() != Some(true) {
                return false;
            }
        }
        cx.update(flush_windows_serialization_on_quit).await;
        // A note could have changed or disappeared during another window's question.
        cx.update(|cx| {
            let checked = quit.checked.borrow();
            let discard = quit.discard.borrow();
            let mut given_up = Vec::new();
            for window in cx.windows() {
                let Some(window) = window.downcast::<MultiWorkspace>() else {
                    continue;
                };
                let Ok(root) = window.read(cx) else { continue };
                for item in root.workspaces().flat_map(|w| w.read(cx).at_risk(cx)) {
                    if !checked.has(item, cx) {
                        pending.push(window);
                        break;
                    }
                    if item.read_only_toggle_buffer(cx).is_some() && discard.has(item, cx) {
                        given_up.push(item.boxed_clone());
                    }
                }
            }
            if pending.is_empty() {
                for item in given_up {
                    item.give_up_unsaved(false, cx);
                }
            }
        });
    }
    true
}
