//! Where the note of a talk is: before the student, somewhere behind, or gone.
//! It is looked for anew whenever something may have changed, so that nothing
//! depends on which of the many ways to another note was taken.

use editor::Editor;
use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, EntityId, EventEmitter, Subscription,
    WeakEntity,
};
use pdf_viewer::PdfViewer;
use workspace::{GlobalAnyActiveCall, MultiWorkspace, MultiWorkspaceEvent, Pane, Workspace, pane};

use crate::{can_be_talked_about, is_enabled, note_in_front};

/// Watches everything that can bring a note to the front or take it from there.
/// When it is dropped, nothing listens to the note any more.
pub(crate) struct Following {
    note: WeakEntity<Editor>,
    buffer: EntityId,
    window: AnyWindowHandle,
    workspace: WeakEntity<Workspace>,
    _subscriptions: Vec<Subscription>,
}

pub(crate) enum Followed {
    PlaceMayHaveChanged,
    ComputerWoke,
}

/// The editor in it is the one with the note that the talk belongs on.
pub(crate) enum Place {
    InFront(Entity<Editor>),
    Behind(Entity<Editor>),
    /// It is closed, or cannot be talked about any more.
    Gone,
}

impl EventEmitter<Followed> for Following {}

impl Following {
    /// `None` for a note that is in no window.
    pub(crate) fn new(note: &Entity<Editor>, cx: &mut App) -> Option<Entity<Self>> {
        let following = cx.with_window(note.entity_id(), |window, cx| {
            let workspace = note.read(cx).workspace()?;
            let projects = window.root::<MultiWorkspace>().flatten()?;
            let buffer = note.read(cx).buffer().read(cx).as_singleton()?.entity_id();
            let panes = workspace.read(cx).panes().to_vec();
            let window_handle = window.window_handle();
            Some(cx.new(|cx| {
                let this = cx.weak_entity();
                let mut subscriptions = vec![
                    cx.observe_window_activation(window, |_, _, cx| Self::changed(cx)),
                    cx.observe_window_visibility(window, |_, _, _, cx| Self::changed(cx)),
                    cx.on_window_closed(move |cx, closed| {
                        if closed == window_handle.window_id() {
                            // Fails only when nobody follows the note any more.
                            this.update(cx, |_, cx| Self::changed(cx)).ok();
                        }
                    }),
                    cx.subscribe(&projects, |_, _, _: &MultiWorkspaceEvent, cx| {
                        Self::changed(cx)
                    }),
                    cx.observe_release(&workspace, |_, _, cx| Self::changed(cx)),
                    // That a pane takes all the room is not told by an event.
                    cx.observe(&workspace, |_, _, cx| Self::changed(cx)),
                    cx.subscribe(&workspace, |this, _, event, cx| {
                        if let workspace::Event::PaneAdded(pane) = event {
                            this.follow_pane(pane, cx);
                        }
                        Self::changed(cx);
                    }),
                    cx.observe_release(note, |_, _, cx| Self::changed(cx)),
                    // This runs as often as the note is drawn.
                    cx.observe(note, |_, note, cx| {
                        if !can_be_talked_about(&note, cx) {
                            Self::changed(cx);
                        }
                    }),
                ];
                let this = cx.weak_entity();
                subscriptions.push(cx.on_system_wake(move |cx| {
                    this.update(cx, |_, cx| cx.emit(Followed::ComputerWoke))
                        .ok();
                }));
                let mut following = Self {
                    note: note.downgrade(),
                    buffer,
                    window: window_handle,
                    workspace: workspace.downgrade(),
                    _subscriptions: subscriptions,
                };
                for pane in &panes {
                    following.follow_pane(pane, cx);
                }
                following
            }))
        });
        following.flatten()
    }

    /// The workspace does not tell when another tab comes to the front in a pane
    /// that is not the active one.
    fn follow_pane(&mut self, pane: &Entity<Pane>, cx: &mut Context<Self>) {
        let follow = cx.subscribe(pane, |_, _, _: &pane::Event, cx| Self::changed(cx));
        self._subscriptions.push(follow);
    }

    fn changed(cx: &mut Context<Self>) {
        cx.emit(Followed::PlaceMayHaveChanged);
    }
}

/// Must not run while the window of the note is being updated, as it would not be
/// found then.
pub(crate) fn place_of_note(following: &Entity<Following>, cx: &mut App) -> Place {
    let Following {
        note,
        buffer,
        window,
        workspace,
        ..
    } = following.read(cx);
    let (note, buffer, window) = (note.upgrade(), *buffer, *window);
    let workspace = workspace.upgrade();
    let place = window.update(cx, |_, window, cx| {
        let workspace = workspace?;
        let projects = window.root::<MultiWorkspace>().flatten()?;
        let projects = projects.read(cx);
        if !projects.workspaces().any(|open| *open == workspace) {
            return None;
        }
        let is_window_seen = window.is_window_active() && window.is_visible();
        let is_project_seen = *projects.workspace() == workspace;
        let workspace = workspace.read(cx);

        let has_note = |editor: &Entity<Editor>| {
            let own_buffer = editor.read(cx).buffer().read(cx).as_singleton();
            own_buffer.is_some_and(|own_buffer| own_buffer.entity_id() == buffer)
        };
        let panes = workspace.panes().iter();
        let editors: Vec<_> = panes
            .flat_map(|pane| pane.read(cx).items_of_type::<Editor>())
            .filter(has_note)
            .collect();
        let note = note.filter(|note| editors.contains(note));
        if note
            .as_ref()
            .is_some_and(|note| !can_be_talked_about(note, cx))
        {
            return None;
        }
        let front = editor_in_front(workspace, note.as_ref(), has_note, cx);
        let front = front.filter(|_| is_window_seen && is_project_seen);
        if let Some(front) = front.filter(|front| can_be_talked_about(front, cx)) {
            return Some(Place::InFront(front));
        }
        let mut others = editors.into_iter();
        note.or_else(|| others.find(|other| can_be_talked_about(other, cx)))
            .map(Place::Behind)
    });
    // Without the window there is no note in it either.
    place.ok().flatten().unwrap_or(Place::Gone)
}

/// The editor of the note that is active, or that one can see beside an active PDF.
fn editor_in_front(
    workspace: &Workspace,
    note: Option<&Entity<Editor>>,
    has_note: impl Fn(&Entity<Editor>) -> bool,
    cx: &App,
) -> Option<Entity<Editor>> {
    let active_pane = workspace.active_pane();
    // It lies over all the rest.
    let zoomed = workspace.zoomed_item().and_then(|zoomed| zoomed.upgrade());
    let active = active_pane.read(cx).active_item()?;
    if let Some(editor) = active.downcast::<Editor>() {
        let is_covered = zoomed.is_some_and(|zoomed| zoomed.entity_id() != active_pane.entity_id());
        return Some(editor).filter(|editor| !is_covered && has_note(editor));
    }
    if active.downcast::<PdfViewer>().is_none() || zoomed.is_some() || workspace.is_pane_maximized()
    {
        return None;
    }
    let beside: Vec<_> = workspace
        .panes()
        .iter()
        .filter_map(|pane| pane.read(cx).active_item()?.downcast::<Editor>())
        .filter(|editor| has_note(editor))
        .collect();
    let same = note.filter(|note| beside.contains(note)).cloned();
    same.or_else(|| beside.into_iter().next())
}

/// Whether two editors show the same note.
pub(crate) fn is_same_note(note: &Entity<Editor>, other: &Entity<Editor>, cx: &App) -> bool {
    let buffer = |note: &Entity<Editor>| note.read(cx).buffer().read(cx).as_singleton();
    note == other || buffer(note).is_some_and(|own| buffer(other) == Some(own))
}

/// The editor with this note that the student has before them, if a talk aloud can
/// begin there. Much can have changed since they asked for it.
pub(crate) fn note_to_start_with(note: &Entity<Editor>, cx: &mut App) -> Option<Entity<Editor>> {
    let front = cx.with_window(note.entity_id(), |window, cx| {
        let is_seen = is_enabled(cx) && window.is_window_active() && window.is_visible();
        let workspace = Workspace::for_window(window, cx).filter(|_| is_seen)?;
        note_in_front(workspace.read(cx), cx).filter(|front| is_same_note(front, note, cx))
    });
    front.flatten()
}

pub(crate) fn call_is_running(cx: &App) -> bool {
    cx.try_global::<GlobalAnyActiveCall>()
        .is_some_and(|call| call.0.is_in_room(cx))
}
