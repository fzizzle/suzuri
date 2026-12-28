//! A field has its own cursor. Its letters and their undo steps must reach the
//! note before the next key, which might close the tab without a focus change.

mod unwritten;

use crate::{
    LivePreviewAddon, cell_bars,
    cells::{ActiveTableCell, fill_field},
    keys::{self, KeysAt},
    property_card::{ActivePropertyEdit, PropertyEditTarget, resolve_property_value_span},
    tables::parse_table_at,
};
use editor::{
    Editor, EditorEvent,
    display_map::{HighlightKey, ToDisplayPoint as _},
};
use gpui::{App, Context, Entity, Focusable as _, Subscription, Window};
use multi_buffer::{
    Anchor, MultiBuffer, MultiBufferOffset, MultiBufferRow, MultiBufferSnapshot, ToOffset as _,
    ToPoint as _,
};
use std::ops::Range;
use text::Point;
use workspace::{
    FormatAndSave, Save, SaveAll, SaveAs, SaveIntent, SaveWithoutFormat, Toast,
    notifications::NotificationId,
};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Asks {
    Field,
    Control,
    Tick,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Refusal {
    Locked,
    Covered,
    Changed,
    InvalidProperties,
}

pub(super) fn refusal(editor: &Editor, asks: Asks, cx: &App) -> Option<Refusal> {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return Some(Refusal::Locked);
    };
    // Exams and paper covers follow the note. A reader's sheet belongs to this view alone.
    if crate::page_layer::is_partly_off_page(editor) {
        return Some(Refusal::Covered);
    }
    // Reading itself makes the editor read-only. A task may still be ticked
    // there, but neither an editor lock nor a file lock may be bypassed.
    let tick_on_page = asks == Asks::Tick && addon.reading.on && editor.capability(cx).editable();
    (editor.read_only(cx) && !tick_on_page).then_some(Refusal::Locked)
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Exit {
    /// Finish writing. A click or motion chooses where the keys go next.
    Move,
    /// Finish before a command or focus change. Retire beside the drawing without scrolling.
    Command,
    /// Check a new property name. Enter or Tab opens its value, including an editable
    /// value already there. A name needing correction stays open.
    Submit,
    /// Restore the words from the start of this visit if the source still matches.
    /// One Undo brings the discarded words back.
    Cancel,
    /// An outside edit has removed the source, or replaced the whole row.
    Removed,
    /// The tab has gone. A kept copy will be announced on the next start.
    Closed,
}

#[derive(Default)]
pub(super) struct Left {
    pub at: Option<Anchor>,
    pub key: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, strum::EnumIter)]
pub enum FieldKind {
    Cell,
    Value,
    Name,
}

/// The note's own cursor, including in a formula, is not a separate field.
pub fn open_kind(editor: &Editor) -> Option<FieldKind> {
    Some(match editor.addon::<LivePreviewAddon>()?.open.as_ref()? {
        OpenField::Cell(_) => FieldKind::Cell,
        OpenField::Property(property) => match &property.target {
            PropertyEditTarget::Value { .. } => FieldKind::Value,
            PropertyEditTarget::NewKey => FieldKind::Name,
        },
    })
}

pub(super) enum OpenField {
    Cell(ActiveTableCell),
    Property(ActivePropertyEdit),
}

impl OpenField {
    pub(super) fn source_mut(&mut self) -> &mut FieldSource {
        match self {
            Self::Cell(cell) => &mut cell.source,
            Self::Property(property) => &mut property.source,
        }
    }
}

impl LivePreviewAddon {
    pub(super) fn open_cell(&self) -> Option<&ActiveTableCell> {
        match self.open.as_ref()? {
            OpenField::Cell(cell) => Some(cell),
            OpenField::Property(_) => None,
        }
    }

    pub(super) fn open_cell_mut(&mut self) -> Option<&mut ActiveTableCell> {
        match self.open.as_mut()? {
            OpenField::Cell(cell) => Some(cell),
            OpenField::Property(_) => None,
        }
    }

    pub(super) fn open_property(&self) -> Option<&ActivePropertyEdit> {
        match self.open.as_ref()? {
            OpenField::Property(property) => Some(property),
            OpenField::Cell(_) => None,
        }
    }
}

fn open_mut(editor: &mut Editor) -> Option<&mut OpenField> {
    editor.addon_mut::<LivePreviewAddon>()?.open.as_mut()
}

pub(super) fn current(editor: &Editor) -> Option<&Entity<Editor>> {
    match editor.addon::<LivePreviewAddon>()?.open.as_ref()? {
        OpenField::Cell(cell) => Some(&cell.editor),
        OpenField::Property(property) => Some(&property.editor),
    }
}

/// A field mirrors each letter into the note. On the way out check the last
/// letter too. None means it still needs its field.
pub(super) fn leave(editor: &mut Editor, how: Exit, cx: &mut Context<Editor>) -> Option<Left> {
    if current(editor).is_none() {
        return Some(Left::default());
    }
    let cancel = how == Exit::Cancel;
    if !matches!(how, Exit::Cancel | Exit::Removed | Exit::Closed) {
        write(editor, cx).ok()?;
    }
    // A duplicate leaves no provisional line. Only Enter and Tab ask to
    // edit the value, and lists and mappings have no value field.
    if how == Exit::Submit
        && let Some(property) = editor.addon::<LivePreviewAddon>()?.open_property()
        && property.target == PropertyEditTarget::NewKey
        && property.source.text.is_empty()
    {
        let key = name(&property.editor.read(cx).text(cx));
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        if !key.is_empty()
            && resolve_property_value_span(
                &snapshot,
                &property.frontmatter_range,
                &key.as_str().into(),
            )
            .is_none()
        {
            say(
                editor,
                Some(format!("There is already a property called {key}.")),
                false,
                cx,
            );
            return None;
        }
    }
    let addon = editor.addon_mut::<LivePreviewAddon>()?;
    let (mut source, key) = match addon.open.take()? {
        OpenField::Cell(cell) => (cell.source, None),
        OpenField::Property(property) => {
            let key = (property.target == PropertyEditTarget::NewKey && !cancel)
                .then(|| name(&property.editor.read(cx).text(cx)))
                .filter(|key| !key.is_empty());
            (property.source, key)
        }
    };
    if matches!(how, Exit::Command | Exit::Removed) || matches!(keys::at(editor), KeysAt::Field) {
        keys::set(editor, KeysAt::Nowhere, cx);
    }
    if let Some(held) = source.pending.take() {
        if matches!(how, Exit::Removed | Exit::Closed) {
            held.finish(how == Exit::Removed, cx).detach();
        } else {
            held.resolved(cx);
        }
        say(editor, None, true, cx);
    }
    editor.finalize_last_transaction(cx);
    if cancel {
        source.restore(editor, cx);
    }
    editor.forget_focused_descendant();
    cx.notify();
    Some(Left {
        at: Some(source.span.start),
        key,
    })
}

/// Only a new edit (including a letter grouped with the previous one)
/// gives this view an undo step. A refused write has no result at all.
pub(super) enum Written {
    Already,
    Step(text::TransactionId),
}

pub(super) fn explain_read_only(editor: &mut Editor, _: &mut Window, cx: &mut Context<Editor>) {
    if let Some(reason) = refusal(editor, Asks::Control, cx) {
        explain(editor, reason, cx);
    }
}

pub(super) fn explain(editor: &Editor, why: Refusal, cx: &mut Context<Editor>) {
    let words = match why {
        Refusal::Locked => "This note is locked.",
        Refusal::Covered => "Not while part of the note is covered.",
        Refusal::Changed => "The note has changed.",
        Refusal::InvalidProperties => "The properties would no longer be readable.",
    };
    say(editor, Some(words.into()), false, cx);
}

pub(super) fn say(editor: &Editor, words: Option<String>, stays: bool, cx: &mut Context<Editor>) {
    let Some(workspace) = editor.workspace() else {
        return;
    };
    cx.defer(move |cx| {
        workspace.update(cx, |workspace, cx| {
            // A drag can meet the same refusal many times. Its timer must
            // never dismiss a later warning about words still in a field.
            let brief = NotificationId::Named("refused-edit".into());
            let id = if stays {
                workspace.dismiss_toast(&brief, cx);
                NotificationId::Named("unwritten-field".into())
            } else {
                if workspace.has_notification(&brief) {
                    return;
                }
                brief
            };
            if let Some(words) = words {
                let toast = Toast::new(id, words);
                workspace.show_toast(if stays { toast } else { toast.autohide() }, cx);
            } else {
                workspace.dismiss_toast(&id, cx);
            }
        });
    });
}

fn write(editor: &mut Editor, cx: &mut Context<Editor>) -> Result<Written, Refusal> {
    let buffer = editor.buffer().clone();
    let blocked = refusal(editor, Asks::Field, cx);
    let field = current(editor).ok_or(Refusal::Changed)?.clone();
    // Only uninterrupted typing here can join the preceding step.
    if !crate::cell_steps::continues(editor, field.entity_id(), cx) {
        editor.finalize_last_transaction(cx);
    }
    let open = open_mut(editor).ok_or(Refusal::Changed)?;
    let before = open.source_mut().pending.as_ref().map(|held| held.reason);
    let result = match open {
        OpenField::Cell(cell) => crate::cells::write_active_cell(cell, &buffer, blocked, cx),
        OpenField::Property(property) => {
            crate::property_card::write_active_value(property, &buffer, blocked, cx)
        }
    };
    match result {
        Err(why) if Some(why) != before => {
            let words = match why {
                Refusal::Locked => {
                    "This note is locked. The words in the open field are not in it yet."
                }
                Refusal::Covered => {
                    "Part of this note is covered. The words in the open field are not in it yet."
                }
                Refusal::InvalidProperties => {
                    "This would make the properties unreadable. Your words are still in the field. Change them or press Escape."
                }
                Refusal::Changed => {
                    "This place was changed somewhere else. Your words are still in the open field. Copy them, or press Escape to give them up."
                }
            };
            say(editor, Some(words.to_owned()), true, cx);
        }
        Ok(_) => {
            if let Some(held) = open.source_mut().pending.take() {
                held.resolved(cx);
                say(editor, None, true, cx);
            }
            if let Ok(Written::Step(step)) = result {
                crate::sheet::wrote_here(editor);
                forget_written(&field, cx);
                crate::cell_steps::remember(editor, step, Some(field.entity_id()), cx);
                cx.notify();
            }
        }
        Err(_) => {}
    }
    result
}

/// A click in another field must also finish the previous one.
pub(super) fn begin(note: &Entity<Editor>, at: Anchor, cx: &mut App) -> bool {
    note.update(cx, |editor, cx| {
        if crate::sheet::covered_from(editor, cx)
            .is_some_and(|from| at.to_point(&editor.buffer().read(cx).snapshot(cx)) >= from)
        {
            return false;
        }
        refusal(editor, Asks::Field, cx).is_none() && leave(editor, Exit::Move, cx).is_some()
    })
}

/// A lock or another view's cover can arrive without a change of focus.
/// Give up the keys only if this field still has them.
fn check(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let pending = open_mut(editor)
        .and_then(|open| open.source_mut().pending.as_ref())
        .map(|held| held.reason);
    if let Some(reason) = refusal(editor, Asks::Field, cx) {
        if pending.is_none() {
            retire(editor, Exit::Command, window, cx);
        } else if pending != Some(reason) && pending != Some(Refusal::Changed) {
            write(editor, cx).ok();
        }
    } else if matches!(pending, Some(Refusal::Locked | Refusal::Covered))
        && write(editor, cx).is_ok()
        && !current(editor).is_some_and(|field| field.read(cx).is_focused(window))
    {
        // The click that took focus already put the cursor where it belongs.
        leave(editor, Exit::Move, cx);
    }
}

pub(super) fn retire(
    editor: &mut Editor,
    how: Exit,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> Option<Left> {
    let focused = current(editor).is_some_and(|field| field.read(cx).is_focused(window));
    // Keep the end of the card as an anchor. Escape can remove a new property line.
    let card = editor
        .addon::<LivePreviewAddon>()
        .and_then(LivePreviewAddon::open_property)
        .map(|property| property.frontmatter_range.end);
    let left = leave(editor, how, cx)?;
    if let Some(at) = left.at
        && how != Exit::Removed
        && refusal(editor, Asks::Control, cx).is_none()
    {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let end = if let Some(end) = card {
            end.to_offset(&snapshot)
        } else {
            let at = at.to_offset(&snapshot);
            parse_table_at(&snapshot, at).map_or(at, |(table, _)| table.end)
        };
        put_beside(editor, end.to_point(&snapshot).row, true, how, window, cx);
    }
    if focused {
        crate::callout_block::refocus_main_editor(editor, window, cx);
    }
    Some(left)
}

/// Leave a line already in use alone. At the end of the drawing, beside::Room
/// will make a paragraph when the writer types, without an edit on leaving.
pub(super) fn put_beside(
    editor: &mut Editor,
    row: u32,
    onward: bool,
    how: Exit,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let end = Point::new(row, snapshot.line_len(MultiBufferRow(row)));
    let place = if onward {
        if row < snapshot.max_point().row && snapshot.line_len(MultiBufferRow(row + 1)) == 0 {
            Point::new(row + 1, 0)
        } else {
            end
        }
    } else if row == 0 {
        Point::zero()
    } else {
        Point::new(row - 1, snapshot.line_len(MultiBufferRow(row - 1)))
    };
    // A command or a change of focus has not asked to see the next line.
    // The first letter typed there will bring it into view.
    let effects = if how == Exit::Command {
        editor::SelectionEffects::no_scroll()
    } else {
        crate::clicked_in_sight()
    };
    editor.change_selections(effects, window, cx, |selections| {
        selections.select_ranges([place..place]);
    });
    let places = onward.then(|| [snapshot.anchor_after(end), snapshot.anchor_after(place)]);
    keys::beside(editor, places, cx);
}

/// Undo and a new paragraph always bring their destination into view.
pub(super) fn put_cursor(
    editor: &mut Editor,
    place: impl multi_buffer::ToOffset + Copy,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    editor.change_selections(crate::clicked_in_sight(), window, cx, |selections| {
        selections.select_ranges([place..place]);
    });
    keys::set(editor, KeysAt::Note, cx);
}

/// Only an explicit save starts another visit. By the time the file is written
/// the writer may already have typed more in this field.
fn save_by_hand(editor: &mut Editor, cx: &mut Context<Editor>) {
    if write(editor, cx).is_err() {
        return;
    }
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    let (source, span) = match &mut addon.open {
        Some(OpenField::Cell(cell)) => {
            // An empty first cell may have acquired a leading table separator.
            (&mut cell.source, cell.cell_range.clone())
        }
        Some(OpenField::Property(property)) => {
            let span = property.source.span.clone();
            (&mut property.source, span)
        }
        None => return,
    };
    *source = FieldSource::new(
        &snapshot,
        span.start.to_offset(&snapshot)..span.end.to_offset(&snapshot),
    );
    editor.finalize_last_transaction(cx);
}

fn on_save<A: gpui::Action>(
    field: &Entity<Editor>,
    intent: fn(&A) -> Option<SaveIntent>,
    cx: &mut Context<Editor>,
) -> Subscription {
    let save = cx.listener(move |editor, action: &A, _, cx| {
        cx.propagate();
        if !matches!(intent(action), Some(SaveIntent::Skip | SaveIntent::Close)) {
            save_by_hand(editor, cx);
        }
    });
    field.update(cx, |field, _| field.register_action(save))
}

/// Both kinds of field have the same lifetime. A blur of the previous field
/// may arrive after Tab has opened the next one.
pub(super) fn watch(
    editor: &mut Editor,
    field: &Entity<Editor>,
    at: Anchor,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> Vec<Subscription> {
    let opening = field.downgrade();
    editor.hold_measured::<OpenField>(at, cx, move |editor, page, cx| {
        current(editor).filter(|field| field.downgrade() == opening)?;
        let addon = editor.addon::<LivePreviewAddon>()?;
        let snapshot = page.map.buffer_snapshot();
        let offset = at.to_offset(snapshot);
        let block = addon.applied_blocks.iter().find(|block| {
            block.range.start.to_offset(snapshot) <= offset
                && offset <= block.range.end.to_offset(snapshot)
        })?;
        let Some(field) = addon.heights.measured_row(block.block_id, None) else {
            return Some(page.scrolled);
        };
        let row = block.range.start.to_display_point(page.map).row();
        let top = page.map.visual_y_for_row(f64::from(row.0));
        let span = top + page.lines(field.start)..top + page.lines(field.end);
        let covered =
            crate::question_strip::covered_at(editor, f64::from(row.0), page.line_height, cx);
        Some(page.fit(span, covered, crate::page_layer::covered_foot(editor)))
    });
    let mut watching = unwritten::watch(editor, window, cx);
    let mut composing = false;
    watching.extend([
        // An input method may commit by clearing the mark without editing
        // the field again. This notifies the view but sends no BufferEdited.
        cx.observe(field, move |editor, field, cx| {
            let marked = field
                .read(cx)
                .text_highlights(HighlightKey::InputComposition, cx)
                .is_some();
            if composing && !marked && current(editor) == Some(&field) {
                write(editor, cx).ok();
            }
            composing = marked;
        }),
        on_save(field, |action: &Save| action.save_intent, cx),
        on_save(field, |action: &SaveAll| action.save_intent, cx),
        on_save(field, |_: &SaveWithoutFormat| None, cx),
        on_save(field, |_: &FormatAndSave| None, cx),
        on_save(field, |_: &SaveAs| None, cx),
        cx.on_focus(&editor.focus_handle(cx), window, |editor, window, cx| {
            keys::selection_changed(editor, cx);
            if matches!(keys::at(editor), KeysAt::Field) {
                retire(editor, Exit::Command, window, cx);
            } else {
                leave(editor, Exit::Move, cx);
            }
        }),
        cx.observe_in(&cx.entity(), window, |editor, _, window, cx| {
            check(editor, window, cx)
        }),
        cx.observe_global_in::<crate::other_views::NoteCovers>(window, check),
        cx.subscribe_in(
            field,
            window,
            |editor, field, event: &EditorEvent, window, cx| {
                if current(editor) != Some(&field) {
                    return;
                }
                match event {
                    EditorEvent::Focused => keys::set(editor, KeysAt::Field, cx),
                    // An input method marks provisional letters in the field's
                    // own buffer. Only copy its committed spelling to the note.
                    EditorEvent::BufferEdited
                        if field
                            .read(cx)
                            .text_highlights(HighlightKey::InputComposition, cx)
                            .is_none() =>
                    {
                        write(editor, cx).ok();
                    }
                    EditorEvent::Blurred if window.is_window_active() => {
                        // A right click has chosen its own place. Moving the cursor
                        // again would dismiss the menu that just took focus.
                        if editor.mouse_menu_is_focused(window, cx)
                            || editor.has_pending_selection()
                        {
                            keys::selection_changed(editor, cx);
                            leave(editor, Exit::Move, cx);
                        } else if !editor.is_focused(window) {
                            // A palette took focus. Choose where the keys return without taking focus back.
                            retire(editor, Exit::Command, window, cx);
                        }
                    }
                    _ => {}
                }
            },
        ),
    ]);
    watching
}

pub(super) struct FieldSource {
    pending: Option<Box<unwritten::Pending>>,
    span: Range<Anchor>,
    pub(super) text: String,
    pub(super) original: String,
}

impl FieldSource {
    pub(super) fn new(snapshot: &MultiBufferSnapshot, span: Range<MultiBufferOffset>) -> Self {
        let text: String = snapshot.text_for_range(span.clone()).collect();
        Self {
            span: snapshot.anchor_before(span.start)..snapshot.anchor_after(span.end),
            original: text.clone(),
            text,
            pending: None,
        }
    }

    pub(super) fn offsets(&self, snapshot: &MultiBufferSnapshot) -> Range<MultiBufferOffset> {
        self.span.start.to_offset(snapshot)..self.span.end.to_offset(snapshot)
    }

    /// The anchors follow edits elsewhere. Never overwrite another writer's
    /// change, even on Escape or when the field finally loses focus.
    pub(super) fn place(&self, snapshot: &MultiBufferSnapshot) -> Option<Range<MultiBufferOffset>> {
        if !self.span.start.is_valid(snapshot) || !self.span.end.is_valid(snapshot) {
            return None;
        }
        let span = self.offsets(snapshot);
        (span.end.0.checked_sub(span.start.0)? == self.text.len()
            && snapshot.text_for_range(span.clone()).collect::<String>() == self.text)
            .then_some(span)
    }

    pub(super) fn write(
        &mut self,
        buffer: &Entity<MultiBuffer>,
        span: Range<MultiBufferOffset>,
        replacement: String,
        blocked: Option<Refusal>,
        cx: &mut Context<Editor>,
    ) -> Result<Written, Refusal> {
        if replacement == self.text {
            return Ok(Written::Already);
        }
        let snapshot = buffer.read(cx).snapshot(cx);
        let reason = if self.place(&snapshot).is_none() {
            Some(Refusal::Changed)
        } else {
            blocked
        };
        if let Some(reason) = reason {
            let held = self.pending.get_or_insert_with(|| {
                let path = buffer
                    .read(cx)
                    .as_singleton()
                    .and_then(|buffer| Some(buffer.read(cx).file()?.as_local()?.abs_path(cx)));
                Box::new(unwritten::Pending::new(reason, path))
            });
            held.reason = reason;
            held.changed(snapshot, span.start.0..span.end.0, replacement, cx);
            return Err(reason);
        }
        let step = buffer
            .update(cx, |buffer, cx| {
                buffer.start_transaction(cx);
                buffer.edit([(span, replacement.clone())], None, cx);
                buffer.end_transaction(cx)
            })
            .ok_or(Refusal::Changed)?;
        self.text = replacement;
        Ok(Written::Step(step))
    }

    /// Escape is a new edit. Undoing the visit here would put the words
    /// on the redo stack, where the next letter would erase them.
    fn restore(&self, editor: &mut Editor, cx: &mut Context<Editor>) {
        if self.text == self.original {
            return;
        }
        let Some(span) = self.place(&editor.buffer().read(cx).snapshot(cx)) else {
            return;
        };
        crate::cell_steps::change_note(editor, Asks::Field, cx, |note| {
            note.replace([(span, self.original.as_str())]);
        })
        .ok();
    }
}

/// A final colon separates the value. Quote a colon within the name,
/// or a name that would start a comment, a list or another YAML construct.
pub(super) fn name(text: &str) -> String {
    let key = text.trim().trim_end_matches(':').trim_end();
    if key.contains(':')
        || key.contains(" #")
        || key.starts_with("- ")
        || key.starts_with("? ")
        || key.starts_with([
            '#', '"', '\'', '[', ']', '{', '}', '&', '*', '!', '|', '>', '%', '@', '`',
        ])
    {
        serde_json::Value::String(key.to_owned()).to_string()
    } else {
        key.to_owned()
    }
}

/// The field's blur arrives after drawing. When focus has already moved
/// and the name is safely in the note, measure and draw its ordinary row.
pub(super) fn leaving_new_key(property: &ActivePropertyEdit, window: &Window, cx: &App) -> bool {
    property.target == PropertyEditTarget::NewKey
        && window.is_window_active()
        && !property.editor.read(cx).is_focused(window)
        && property.source.pending.is_none()
        && new_key(&property.source.text)
            .is_some_and(|key| key == name(&property.editor.read(cx).text(cx)))
}

/// Saving may trim the space after the colon.
pub(super) fn new_key(line: &str) -> Option<&str> {
    let (key, value) = line.strip_suffix('\n')?.rsplit_once(':')?;
    (!key.is_empty() && !key.contains('\n') && value.trim().is_empty()).then_some(key)
}

/// Only a field whose words reached the note can start a new visit
/// with the words that arrived on reload or from another view.
pub(super) fn refresh(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let buffer = editor.buffer().clone();
    let Some(open) = open_mut(editor) else {
        return;
    };
    let snapshot = buffer.read(cx).snapshot(cx);
    if matches!(open, OpenField::Cell(cell) if cell.checked_at == snapshot.edit_count()) {
        return;
    }
    // The change of the note can be heard before the last letter in the
    // field. At a changed place, write can only say Already or Changed.
    if open.source_mut().place(&snapshot).is_none() {
        write(editor, cx).ok();
    }
    let Some(open) = open_mut(editor) else {
        return;
    };
    let refreshed = match open {
        OpenField::Cell(cell) => refresh_cell(cell, &snapshot, window, cx),
        OpenField::Property(property) => refresh_property(property, &snapshot, window, cx),
    };
    if refreshed.is_none() {
        retire(editor, Exit::Removed, window, cx);
    }
}

fn refresh_cell(
    cell: &mut ActiveTableCell,
    snapshot: &MultiBufferSnapshot,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> Option<()> {
    // A change elsewhere can remove the table without touching these words.
    let start = cell.cell_range.start.to_offset(snapshot);
    let end = cell.cell_range.end.to_offset(snapshot);
    // Both edges must still belong to one cell. A removed row can
    // leave its anchors pointing at the next row.
    let (_, table) = parse_table_at(snapshot, start)?;
    cell.cell_range = table.cells_in_order().into_iter().find(|range| {
        *range != (Anchor::Min..Anchor::Min)
            && range.start.to_offset(snapshot) == start
            && range.end.to_offset(snapshot) == end
    })?;
    cell.checked_at = snapshot.edit_count();
    if cell.source.pending.is_some() || cell.source.place(snapshot).is_some() {
        return Some(());
    }
    cell.source = FieldSource::new(snapshot, start..end);
    refill_cell(cell, false, window, cx);
    cx.notify();
    Some(())
}

fn refresh_property(
    property: &mut ActivePropertyEdit,
    snapshot: &MultiBufferSnapshot,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> Option<()> {
    let range = &property.frontmatter_range;
    if !range.start.is_valid(snapshot) || !range.end.is_valid(snapshot) {
        return None;
    }
    let source = &property.source;
    let span = match &property.target {
        PropertyEditTarget::Value { key } => {
            let (span, _) = property.value(snapshot, key)?;
            if source.place(snapshot).as_ref() == Some(&span) {
                return Some(());
            }
            span
        }
        PropertyEditTarget::NewKey => {
            if source.place(snapshot).is_some() {
                return Some(());
            }
            let end = Point::new(range.end.to_point(snapshot).row, 0).to_offset(snapshot);
            if source.text.is_empty() {
                // Nothing has been inserted yet. Stay just above the closing line.
                if property.source.pending.is_none() {
                    property.source = FieldSource::new(snapshot, end..end);
                }
                return Some(());
            }
            let start = source.span.start.to_offset(snapshot);
            if start >= end {
                return None;
            }
            let line: String = snapshot.text_for_range(start..end).collect();
            new_key(&line)?;
            start..end
        }
    };
    if property.source.pending.is_some() {
        return Some(());
    }
    property.source = FieldSource::new(snapshot, span);
    refill_property(property, snapshot, false, window, cx);
    cx.notify();
    Some(())
}

fn refill(
    field: &Entity<Editor>,
    words: &str,
    own_step: bool,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    forget_written(field, cx);
    field.update(cx, |field, cx| {
        let snapshot = field.buffer().read(cx).snapshot(cx);
        let head = field.selections.newest_anchor().head().to_offset(&snapshot);
        let before = snapshot.text();
        let at = if own_step {
            crate::cell_steps::changed_text(&before, words).map_or(head, |range| range.end)
        } else if words.starts_with(&before[..head.0]) {
            head
        } else {
            MultiBufferOffset(words.len())
        };
        fill_field(field, words, window, cx);
        field.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([at..at]);
        });
    });
}

/// Only unwritten words (for instance after a refused write) need local Undo.
fn forget_written(field: &Entity<Editor>, cx: &mut App) {
    field.read(cx).buffer().clone().update(cx, |buffer, cx| {
        while let Some(last) = buffer.last_transaction_id(cx) {
            buffer.forget_transaction(last, cx);
        }
    });
}

/// Undo and Redo during this visit keep its cursor and its starting point for Escape.
pub(super) fn show_step(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let Some(open) = open_mut(editor) else { return };
    let source = open.source_mut();
    let span = source.offsets(&snapshot);
    source.text = snapshot.text_for_range(span.clone()).collect();
    match open {
        OpenField::Cell(cell) => {
            let start = span.start + usize::from(cell.source.text.starts_with('|'));
            cell.cell_range = snapshot.anchor_before(start)..snapshot.anchor_after(span.end);
            cell.checked_at = snapshot.edit_count();
            refill_cell(cell, true, window, cx);
        }
        OpenField::Property(property) => refill_property(property, &snapshot, true, window, cx),
    }
}

fn refill_cell(
    cell: &mut ActiveTableCell,
    own_step: bool,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let raw = cell.source.text.trim_start_matches('|').trim();
    refill(&cell.editor, &raw.replace(r"\|", "|"), own_step, window, cx);
    cell.bars = cell_bars::OriginalBars::new(raw, cell.editor.read(cx), cx);
}

fn refill_property(
    property: &ActivePropertyEdit,
    snapshot: &MultiBufferSnapshot,
    own_step: bool,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let words = match &property.target {
        PropertyEditTarget::Value { key } => {
            let Some((_, words)) = property.value(snapshot, key) else {
                return;
            };
            words
        }
        PropertyEditTarget::NewKey => {
            let key = new_key(&property.source.text).unwrap_or_default();
            serde_json::from_str::<String>(key).unwrap_or_else(|_| key.to_owned())
        }
    };
    refill(&property.editor, &words, own_step, window, cx);
}
