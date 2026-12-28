//! Lets other crates draw over a note, together with the question strip. The
//! editor has room for one overlay, and Escape has to reach the topmost thing
//! first, so all of them go through here.

use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
};

use crate::{
    LivePreviewAddon, ToggleSheet,
    blocks::apply_decorations,
    callout_block::{note_editor, range_in_note},
    comments,
    folds::hidden_placeholder,
    formula_ink::LitPart,
    highlights::apply_heading_line_styles,
    markers::MarkerSet,
    math_rows::InlineMath,
    question_strip::DrawnStrip,
    reading::{self, measures::Measures, page::Look},
    sheet,
};
use editor::{
    Editor, SoftWrap, TextOverlayContext,
    display_map::{Concealment, ToDisplayPoint as _},
};
use gpui::{
    App, Bounds, Context, ElementId, Entity, Focusable as _, Font, Hsla, IntoElement, MouseButton,
    SharedString, Subscription, WeakEntity, Window, canvas, px, size,
};
use multi_buffer::{Anchor, MultiBufferOffset, MultiBufferSnapshot, ToOffset as _};
use strum::{EnumCount as _, IntoEnumIterator as _};
use ui::prelude::*;

/// Whose layer it is. Each owner has one place on a note, and the layers lie
/// over each other in this order, the lowest first.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, strum::EnumCount, strum::EnumIter)]
pub enum LayerOwner {
    /// The line beside the row that a key means.
    Row,
    /// The strokes beside what came into the note from somewhere else.
    Elsewhere,
    /// The strokes beside a paragraph of which there are two versions, and both of them.
    TwoVersions,
    /// The sheet of paper with the line that is typed on it.
    Lines,
    /// The look at a formula while a note is studied.
    Study,
    /// A question about a sign of a line, and the answers that were kept.
    Asked,
    /// A practice exam.
    Exam,
    /// The covers over what a sheet leaves empty.
    Paper,
    /// The stand: one step at a time over the note.
    Stand,
    /// The voice mode, below Evening.
    Voice,
    /// Good Night, on top.
    Evening,
}

impl LayerOwner {
    fn is_transient(self) -> bool {
        matches!(self, Self::Study | Self::Asked)
    }
}

/// The layers of a note, each in the place of its owner.
#[derive(Clone, Default)]
pub(crate) struct PageLayers {
    by_owner: [Option<Rc<dyn PageLayer>>; LayerOwner::COUNT],
    hung: Vec<LayerOwner>,
    /// A layer can stay on the page between uses of its foot. Remember when
    /// the foot appeared, independently of the order of painting the page.
    foot: Rc<RefCell<Foot>>,
}

#[derive(Default)]
struct Foot {
    order: Vec<LayerOwner>,
    // A tool can stop asking for the foot while it rests. It still
    // needs to hear that its wait has ended.
    resting: [bool; LayerOwner::COUNT],
}

impl PageLayers {
    pub(crate) fn is_none(&self) -> bool {
        self.by_owner.iter().all(Option::is_none)
    }

    fn lowest_first(&self) -> impl DoubleEndedIterator<Item = &Rc<dyn PageLayer>> {
        self.by_owner.iter().flatten()
    }

    fn choose_foot(
        &self,
        wanted: &[LayerOwner],
        window: &mut Window,
        cx: &mut App,
    ) -> Option<LayerOwner> {
        let Foot { order, resting } = &mut *self.foot.borrow_mut();
        order.retain(|owner| wanted.contains(owner));
        for &owner in &self.hung {
            if wanted.contains(&owner) && !order.contains(&owner) {
                // A notice waits for the reader, even if it just arrived.
                if owner == LayerOwner::TwoVersions {
                    order.insert(0, owner);
                } else {
                    order.push(owner);
                }
            }
        }
        let now = order.last().copied();
        for owner in LayerOwner::iter() {
            let covered = Some(owner) != now && order.contains(&owner);
            if covered == std::mem::replace(&mut resting[owner as usize], covered) {
                continue;
            }
            let Some(layer) = self.by_owner[owner as usize].clone() else {
                continue;
            };
            window.defer(cx, move |window, cx| {
                if covered && owner.is_transient() {
                    layer.put_aside(window, cx);
                } else {
                    layer.foot_changed(covered, window, cx);
                }
            });
        }
        now
    }

    fn dismiss(&self, window: &mut Window, cx: &mut App) -> bool {
        let order = self.foot.borrow().order.clone();
        if let Some(owner) = order.last()
            && let Some(layer) = &self.by_owner[*owner as usize]
            && layer.dismiss(window, cx)
        {
            return true;
        }
        let others = LayerOwner::iter()
            .rev()
            .filter(|owner| !order.contains(owner))
            .filter_map(|owner| self.by_owner[owner as usize].as_ref());
        for rests in [false, true] {
            if others
                .clone()
                .any(|layer| layer.rests_on_page() == rests && layer.dismiss(window, cx))
            {
                return true;
            }
        }
        false
    }
}

/// What a layer draws, each laid out with the whole text area to itself.
#[derive(Default)]
pub struct LayerElements {
    /// Starts at the top left of the text area, under the question strip.
    pub over_page: Option<AnyElement>,
    /// Only the last tool opened stands at the foot of the text area.
    pub foot: Option<AnyElement>,
}

/// What an open layer has to do with the line beside the row that a key means.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum RowLine {
    /// The mouse and the arrows move it.
    #[default]
    Free,
    /// It stays where it is.
    Held,
    /// It stays where it is, and is not drawn.
    Hidden,
}

/// Something drawn over a note that moves none of its text.
pub trait PageLayer: 'static {
    /// Whether what it draws over the note keeps a part of it from view now. See
    /// [`is_partly_off_page`]. `editor` is its note.
    fn keeps_from_view(&self, _editor: &Editor) -> bool {
        false
    }

    /// While a line is being written, its paper takes the place of the blank sheet.
    fn draws_sheet(&self, _cx: &App) -> bool {
        false
    }

    /// Whether it ends the page itself, with a whole line and a word about what follows. Then
    /// nothing at the foot is covered because it belongs to the next screen.
    fn ends_the_page(&self) -> bool {
        false
    }

    /// Whether the note stays a page to read while this layer is on it, also when its window goes
    /// to writing from another note. Call [`crate::reading::follow_window`] once it is gone.
    fn keeps_reading(&self) -> bool {
        false
    }

    /// Whether it only lies on the page, as something written there, and nobody is in the middle
    /// of it. Escape is then first for all other layers.
    fn rests_on_page(&self) -> bool {
        false
    }

    /// The parts of the note that it covers now, besides what it keeps off the page with
    /// [`hide_on_page`]. See [`ranges_kept_from_view`].
    fn covered_ranges(&self, _editor: &Editor) -> Vec<Range<Anchor>> {
        Vec::new()
    }

    /// Some tools put their words in the page itself, or show only a line.
    /// They still need to give way to the next tool.
    fn holds_foot(&self, _cx: &App) -> bool {
        false
    }

    /// The foot has gone to another tool, or has come back.
    fn foot_changed(&self, _covered: bool, _window: &mut Window, _cx: &mut App) {}

    /// Called on every layout with the whole text area. Must not notify.
    fn draw(
        &self,
        page: &TextOverlayContext,
        editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut App,
    ) -> LayerElements;

    /// Whether a click at `position` is one for this layer, so that nothing under it answers it
    /// too. No view of the note may be in an update.
    fn takes_click(&self, _position: gpui::Point<Pixels>, _cx: &App) -> bool {
        false
    }

    /// What it does with the line beside the row that a key means. The editor can be in an update:
    /// look only at the layer's own state.
    fn row_line(&self, _cx: &App) -> RowLine {
        RowLine::Free
    }

    /// Whether it has a line of its own beside something at `range` now. Then that shows which row
    /// a key means, and the line that does so otherwise is not drawn. The mouse and the arrows go
    /// on as they do. As with [`PageLayer::row_line`], look only at the layer's own state.
    fn has_line_beside(
        &self,
        _range: &Range<Anchor>,
        _snapshot: &MultiBufferSnapshot,
        _cx: &App,
    ) -> bool {
        false
    }

    /// What it has drawn in the margin of the page, in the window, for a layer above to stand
    /// clear of. See [`drawn_beside`].
    fn drawn_beside(&self, _cx: &App) -> Vec<gpui::Bounds<Pixels>> {
        Vec::new()
    }

    /// Another view of the page is taking the place of this one.
    fn put_aside(&self, window: &mut Window, cx: &mut App) {
        self.dismiss(window, cx);
    }

    /// Escape was pressed. Returns whether that put something away.
    fn dismiss(&self, window: &mut Window, cx: &mut App) -> bool;
}

/// Hangs a layer on a note in place of the one its owner had, or takes that away
/// with `None`, together with the formulas it asked for. The layers of other
/// owners stay. What draws the body of a callout is not a note and gets none.
pub fn set_page_layer(
    editor: &mut Editor,
    owner: LayerOwner,
    layer: Option<Rc<dyn PageLayer>>,
    cx: &mut Context<Editor>,
) {
    let Some(addon) = editor
        .addon_mut::<LivePreviewAddon>()
        .filter(|addon| addon.callout.is_none())
    else {
        return;
    };
    if layer.is_none() {
        addon.layer_formulas.retain(|(of, _)| *of != owner);
    }
    let layers = &mut addon.page_layer;
    let slot = &mut layers.by_owner[owner as usize];
    if layer.is_none() {
        layers.hung.retain(|other| *other != owner);
        let mut foot = layers.foot.borrow_mut();
        foot.order.retain(|other| *other != owner);
        foot.resting[owner as usize] = false;
    } else if slot.is_none() {
        layers.hung.push(owner);
    }
    *slot = layer;
    if owner == LayerOwner::Exam {
        limit_selections(editor, cx);
    }
    cx.notify();
}

/// Whether a layer keeps a part of the note from the reader now: off the page, see
/// [`hide_on_page`], or under what it draws, see [`PageLayer::keeps_from_view`].
pub fn is_partly_off_page(editor: &Editor) -> bool {
    editor.addon::<LivePreviewAddon>().is_some_and(|addon| {
        !addon.hidden_by_layer.is_empty()
            || addon.other_views.keep_something_off()
            || addon
                .page_layer
                .lowest_first()
                .any(|layer| layer.keeps_from_view(editor))
    })
}

/// Whether a layer keeps the page from the reader without a word about which part of it, as Good
/// Night does with all of it.
pub fn is_wholly_off_page(editor: &Editor) -> bool {
    editor.addon::<LivePreviewAddon>().is_some_and(|addon| {
        let mut layers = addon.page_layer.lowest_first();
        layers.any(|layer| layer.keeps_from_view(editor) && layer.covered_ranges(editor).is_empty())
    })
}

/// See [`PageLayer::keeps_reading`].
pub(crate) fn keeps_reading(addon: &LivePreviewAddon) -> bool {
    let mut layers = addon.page_layer.lowest_first();
    addon.other_views.keep_something_off() || layers.any(|layer| layer.keeps_reading())
}

/// See [`PageLayer::ends_the_page`].
pub(crate) fn ends_the_page(editor: &Editor) -> bool {
    editor.addon::<LivePreviewAddon>().is_some_and(|addon| {
        let mut layers = addon.page_layer.lowest_first();
        layers.any(|layer| layer.ends_the_page())
    })
}

/// Which parts of the note are kept from the reader now, off the page or under what a layer
/// draws. See [`is_partly_off_page`].
pub fn ranges_kept_from_view(editor: &Editor) -> Vec<Range<Anchor>> {
    let mut ranges = ranges_kept_by_layers(editor);
    if let Some(addon) = editor.addon::<LivePreviewAddon>() {
        ranges.extend_from_slice(addon.other_views.hidden());
    }
    ranges
}

/// The same without what is off this page because it is covered in another view.
pub(crate) fn ranges_kept_by_layers(editor: &Editor) -> Vec<Range<Anchor>> {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return Vec::new();
    };
    let layers = addon.page_layer.lowest_first();
    let covered = layers.flat_map(|layer| layer.covered_ranges(editor));
    addon
        .hidden_by_layer
        .iter()
        .cloned()
        .chain(covered)
        .collect()
}

/// Whether the note of `editor` is partly kept from the reader, in this view of it or in another.
/// What quotes a note asks this, since what it shows could be what is kept. No view of the note may
/// be in an update.
pub fn is_note_partly_off_page(editor: &Entity<Editor>, cx: &App) -> bool {
    let buffer = |editor: &Editor| editor.buffer().read(cx).as_singleton();
    let own = buffer(editor.read(cx));
    is_partly_off_page(editor.read(cx))
        || own.is_some()
            && note_editors(cx).iter().any(|other| {
                let other = other.read(cx);
                buffer(other) == own && is_partly_off_page(other)
            })
}

/// Whether the layer of `owner` takes a click at `position`, see [`PageLayer::takes_click`].
pub fn layer_takes_click(
    editor: &Editor,
    owner: LayerOwner,
    position: gpui::Point<Pixels>,
    cx: &App,
) -> bool {
    layers(editor).by_owner[owner as usize]
        .as_ref()
        .is_some_and(|layer| layer.takes_click(position, cx))
}

/// The same of all the layers.
pub(crate) fn any_takes_click(editor: &Editor, position: gpui::Point<Pixels>, cx: &App) -> bool {
    layers(editor)
        .lowest_first()
        .any(|layer| layer.takes_click(position, cx))
}

/// What the layers have to do with the line beside a row. The most that one of them asks for goes.
pub(crate) fn row_line(editor: &Editor, cx: &App) -> RowLine {
    layers(editor)
        .lowest_first()
        .map(|layer| layer.row_line(cx))
        .max()
        .unwrap_or_default()
}

/// Whether a layer has a line of its own beside a row, see [`PageLayer::has_line_beside`].
pub(crate) fn has_line_beside(
    editor: &Editor,
    range: &Range<Anchor>,
    snapshot: &MultiBufferSnapshot,
    cx: &App,
) -> bool {
    layers(editor)
        .lowest_first()
        .any(|layer| layer.has_line_beside(range, snapshot, cx))
}

/// Where the layer of `owner` stands in the margin, see [`PageLayer::drawn_beside`]. No view of
/// the note may be in an update.
pub fn drawn_beside(editor: &Editor, owner: LayerOwner, cx: &App) -> Vec<gpui::Bounds<Pixels>> {
    let layer = layers(editor).by_owner[owner as usize].clone();
    layer.map_or_else(Vec::new, |layer| layer.drawn_beside(cx))
}

/// The margin already drawn under this layer.
pub fn margin_below(editor: &Editor, owner: LayerOwner, cx: &App) -> Vec<Bounds<Pixels>> {
    layers(editor).by_owner[..owner as usize]
        .iter()
        .flatten()
        .flat_map(|layer| layer.drawn_beside(cx))
        .collect()
}

/// The tool that has the foot, including during a change of focus.
pub fn layer_at_foot(editor: &Editor) -> Option<LayerOwner> {
    let addon = editor.addon::<LivePreviewAddon>()?;
    addon.page_layer.foot.borrow().order.last().copied()
}

/// Opening a resting tool again gives it the same turn as a newly opened one.
pub fn bring_to_foot(editor: &Editor, owner: LayerOwner, cx: &mut Context<Editor>) {
    if let Some(addon) = editor.addon::<LivePreviewAddon>() {
        let mut foot = addon.page_layer.foot.borrow_mut();
        if let Some(index) = foot.order.iter().position(|other| *other == owner) {
            foot.order.remove(index);
            foot.order.push(owner);
        }
        cx.notify();
    }
}

/// A tool with its own Escape binding lets the one over it hear Escape first.
pub fn dismiss_above(
    editor: &Entity<Editor>,
    owner: LayerOwner,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    layer_at_foot(editor.read(cx))
        .is_some_and(|top| top != owner && dismiss_page_layer(editor, top, window, cx))
}

/// Whether the layer of `owner` has something on the note now.
pub fn has_page_layer(editor: &Editor, owner: LayerOwner) -> bool {
    layers(editor).by_owner[owner as usize].is_some()
}

/// The editors of notes, open or gone, for [`note_editors`].
#[derive(Default)]
pub(crate) struct NoteEditors(Vec<WeakEntity<Editor>>);

impl gpui::Global for NoteEditors {}

pub(crate) fn remember_note_editor(editor: WeakEntity<Editor>, cx: &mut App) {
    let editors = &mut cx.default_global::<NoteEditors>().0;
    editors.retain(|other| other != &editor && other.upgrade().is_some());
    editors.push(editor);
}

pub(crate) fn forget_note_editor(view: &WeakEntity<Editor>, cx: &mut App) {
    cx.default_global::<NoteEditors>()
        .0
        .retain(|editor| editor != view);
}

/// The open editors, in whatever window, that can show a note. Ask [`is_partly_off_page`] of each.
/// They must not be read while one of them is in an update.
pub fn note_editors(cx: &App) -> Vec<Entity<Editor>> {
    cx.try_global::<NoteEditors>()
        .into_iter()
        .flat_map(|editors| editors.0.iter())
        .filter_map(|editor| editor.upgrade())
        .collect()
}

/// The offer to install the printer, or a message about a sheet.
pub struct SheetToast;

/// Put away the previous question and the messages of the page before studying.
/// Warnings about other work, such as a failure to save, stay.
pub fn prepare_for_study(editor: &Entity<Editor>, window: &mut Window, cx: &mut App) {
    if let Some(layer) = &layers(editor.read(cx)).by_owner[LayerOwner::Asked as usize] {
        layer.put_aside(window, cx);
    }
    if let Some(workspace) = editor.read(cx).workspace() {
        // The workspace itself can be opening the stand or asking how long the exam is.
        cx.defer(move |cx| {
            use workspace::notifications::NotificationId;
            workspace.update(cx, |workspace, cx| {
                workspace.dismiss_toast(&NotificationId::unique::<SheetToast>(), cx);
                for name in [
                    "markdown-live-preview-wikilink",
                    "markdown-live-preview-link",
                    "markdown-live-preview-diagram",
                    "the-stand",
                ] {
                    workspace.dismiss_toast(&NotificationId::Named(name.into()), cx);
                }
            });
        });
    }
}

/// Puts away what the layer of `owner` has, as Escape on it would. Returns whether it had
/// something. The layer may change the note, so `editor` must not be in an update.
pub fn dismiss_page_layer(
    editor: &Entity<Editor>,
    owner: LayerOwner,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let layer = layers(editor.read(cx)).by_owner[owner as usize].clone();
    layer.is_some_and(|layer| layer.dismiss(window, cx))
}

/// Keeps `ranges` off the page until the next call, for a layer that shows only a part of the
/// note. The text, its folds and what is saved stay as they are. A sheet on the page is put
/// aside, since it would cover the part that shows. See [`crate::lay_sheet_again`].
pub fn hide_on_page(
    editor: &mut Editor,
    ranges: Vec<Range<Anchor>>,
    window: &Window,
    cx: &mut Context<Editor>,
) {
    let Some(addon) = editor
        .addon_mut::<LivePreviewAddon>()
        .filter(|addon| addon.callout.is_none() && addon.hidden_by_layer != ranges)
    else {
        return;
    };
    addon.hidden_by_layer = ranges;
    off_page_changed(editor, window, cx);
}

fn limit_selections(editor: &mut Editor, cx: &mut Context<Editor>) {
    editor.set_excluded_ranges(ranges_kept_from_view(editor), cx);
}

/// Draws the page anew once something else of it is off the page.
pub(crate) fn off_page_changed(editor: &mut Editor, window: &Window, cx: &mut Context<Editor>) {
    limit_selections(editor, cx);
    let markers = sheet::markers(editor);
    reading::forget_screens(editor);
    sheet::put_sheet_aside(editor, window, cx);
    apply_heading_line_styles(editor, markers.as_deref(), cx);
    apply_decorations(editor, cx);
    cx.notify();
}

/// What a layer keeps off the page now, in the order of the note and with gaps between.
pub(crate) struct OffPage {
    hidden: Vec<Range<usize>>,
    note_end: usize,
}

impl OffPage {
    pub(crate) fn new(editor: &Editor, snapshot: &MultiBufferSnapshot) -> Self {
        let mut ranges: Vec<Range<usize>> = editor
            .addon::<LivePreviewAddon>()
            .into_iter()
            .flat_map(|addon| {
                addon
                    .hidden_by_layer
                    .iter()
                    .chain(addon.other_views.hidden())
            })
            .map(|range| range.start.to_offset(snapshot).0..range.end.to_offset(snapshot).0)
            .filter(|range| !range.is_empty())
            .collect();
        ranges.sort_by_key(|range| range.start);
        ranges.dedup_by(|next, last| {
            let touches = next.start <= last.end;
            if touches {
                last.end = last.end.max(next.end);
            }
            touches
        });
        Self {
            hidden: ranges,
            note_end: snapshot.len().0,
        }
    }

    /// Whether nothing of `range` is on the page.
    pub(crate) fn has_all(&self, range: &Range<usize>) -> bool {
        let is_in = |hidden: &Range<usize>| hidden.start <= range.start && range.end <= hidden.end;
        range.is_empty() || self.hidden.iter().any(is_in)
    }

    /// Whether the line that starts at `offset` is off the page. The empty one at the end of a note
    /// goes with the line break before it.
    pub(crate) fn has(&self, offset: usize) -> bool {
        let is_end = offset == self.note_end;
        self.overlaps(&(offset.saturating_sub(usize::from(is_end))..offset + 1))
    }

    pub(crate) fn overlaps(&self, range: &Range<usize>) -> bool {
        let next = self
            .hidden
            .partition_point(|hidden| hidden.end <= range.start);
        self.hidden
            .get(next)
            .is_some_and(|hidden| hidden.start < range.end)
    }

    fn shows_in_part(&self, range: &Range<usize>) -> bool {
        self.overlaps(range) && !self.has_all(range)
    }

    /// `text`, which starts at `start` in the note, without what is off the page.
    pub(crate) fn remove_from(&self, text: String, start: usize) -> String {
        match comments::without_ranges(&text, start, &self.hidden) {
            Cow::Borrowed(_) => text,
            Cow::Owned(shown) => shown,
        }
    }

    /// Replaces what a pass would conceal in these places with the places as a whole. A widget
    /// that shows in part leaves out the rest itself, and what comes after it has to start a line
    /// of its own.
    pub(crate) fn conceal(
        &self,
        markers: &MarkerSet,
        concealments: &mut Vec<Concealment>,
        inline_math: &mut Vec<InlineMath>,
        snapshot: &MultiBufferSnapshot,
    ) {
        if self.hidden.is_empty() {
            return;
        }
        let is_shown = |range: &Range<Anchor>| {
            !self.overlaps(&(range.start.to_offset(snapshot).0..range.end.to_offset(snapshot).0))
        };
        concealments.retain(|concealment| is_shown(&concealment.range));
        inline_math.retain(|formula| is_shown(&formula.range));
        let shown_in_part: Vec<Range<usize>> = markers
            .blocks
            .iter()
            .map(|marker| {
                marker.range.start.to_offset(snapshot).0..marker.range.end.to_offset(snapshot).0
            })
            .filter(|widget| self.shows_in_part(widget))
            .collect();
        let mut hidden = Vec::new();
        for range in &self.hidden {
            let mut start = range.start;
            for widget in &shown_in_part {
                if widget.start >= range.end || widget.end <= start {
                    continue;
                }
                if start < widget.start {
                    hidden.push(start..widget.start);
                }
                // The blank lines below it stay, for the room there.
                let below = snapshot.text_for_range(
                    MultiBufferOffset(widget.end.min(range.end))..MultiBufferOffset(range.end),
                );
                let blank: String = below
                    .flat_map(str::chars)
                    .take_while(|character| character.is_whitespace())
                    .collect();
                start = widget.end + blank.rfind('\n').map_or(0, |line_break| line_break + 1);
            }
            if start < range.end {
                hidden.push(start..range.end);
            }
        }
        concealments.extend(hidden.into_iter().map(|range| Concealment {
            range: snapshot.anchor_after(MultiBufferOffset(range.start))
                ..snapshot.anchor_before(MultiBufferOffset(range.end)),
            placeholder: hidden_placeholder(),
            content_key: 0,
        }));
    }
}

/// A formula in the text that is drawn in the colour of what is meant.
#[derive(Clone, Debug, PartialEq)]
pub struct LitFormula {
    pub start: Anchor,
    /// `None` for all of it.
    pub part: Option<LitPart>,
}

/// Has these formulas in the text lit, instead of those that were before.
pub fn light_formulas(editor: &mut Editor, formulas: Vec<LitFormula>, cx: &mut Context<Editor>) {
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>()
        && addon.lit_formulas != formulas
    {
        addon.lit_formulas = formulas;
        cx.notify();
    }
}

/// The colour of a formula in the text of `editor`, and the part of it that is lit if not all of it
/// is. It is quiet in the reason for a step of a derivation, as the words around it are.
pub(crate) fn formula_color(
    editor: &WeakEntity<Editor>,
    range: &Range<Anchor>,
    is_quiet: bool,
    cx: &App,
) -> (Hsla, Option<LitPart>) {
    let lit = note_editor(editor, cx).upgrade().and_then(|note| {
        let note = note.read(cx);
        let lit = &note.addon::<LivePreviewAddon>()?.lit_formulas;
        if lit.is_empty() {
            return None;
        }
        // The text of a callout is in an editor of its own.
        let (_, range) = range_in_note(editor, range.clone(), cx);
        let snapshot = note.buffer().read(cx).snapshot(cx);
        let start = range.start.to_offset(&snapshot);
        lit.iter()
            .find(|lit| lit.start.to_offset(&snapshot) == start)
            .cloned()
    });
    let colors = cx.theme().colors();
    let color = if is_quiet {
        colors.text_muted
    } else {
        colors.editor_foreground
    };
    match lit {
        Some(LitFormula { part: None, .. }) => (colors.text_accent, None),
        Some(LitFormula { part, .. }) => (color, part),
        None => (color, None),
    }
}

/// Where the lines of a note are drawn, and what they look like.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextColumn {
    /// From the left of the text area to where a line starts.
    pub left: Pixels,
    /// The width that text is wrapped to.
    pub width: Pixels,
    pub(crate) look: Look,
}

impl TextColumn {
    /// Paper reaches a little beyond each side of the text.
    pub fn sheet_sides(&self, area: Bounds<Pixels>) -> (Pixels, Pixels) {
        let beside = px(44.);
        let start = area.left() + self.left;
        (
            (start - beside).max(area.left()),
            (start + self.width + beside).min(area.right()),
        )
    }

    /// The same paper before and after the first letter.
    pub fn sheet_paper(&self, area: Bounds<Pixels>, edge: Pixels, cx: &App) -> gpui::Div {
        let colors = cx.theme().colors();
        let ink = colors.editor_foreground;
        let (left, right) = self.sheet_sides(area);
        div()
            .absolute()
            .left(left - area.left())
            .top(edge)
            .w(right - left)
            .h((area.size.height - edge).max(px(0.)))
            .overflow_hidden()
            .bg(colors.editor_background.blend(ink.opacity(0.035)))
            .border_t_1()
            .border_color(colors.editor_background.blend(ink.opacity(0.14)))
    }

    /// The font of the note, which on a page is another one than in writing.
    pub fn font(&self, cx: &App) -> Font {
        self.look.font(cx)
    }

    pub fn text_size(&self, cx: &App) -> Pixels {
        self.look.text_size(cx)
    }

    /// The height of a line of its text.
    pub fn line_height(&self, cx: &App) -> Pixels {
        (self.look.text_size(cx) * self.look.line_height(cx)).round()
    }

    /// An em of a formula on a line of its own. It is smaller than that of the text if the letters
    /// of the text are smaller for their size.
    pub fn formula_em(&self, cx: &App) -> Pixels {
        self.look.text_size(cx) * self.look.formula_scale(cx)
    }

    /// The size of the letters of a heading, and the height of its lines.
    pub fn heading_size(&self, level: u8, cx: &App) -> (Pixels, Pixels) {
        let heading = self.look.heading(level, cx);
        (heading.font_size, heading.content_line_height)
    }
}

/// The size of a formula's em on a note as it is now, where the formula has room.
pub fn formula_em(editor: &Entity<Editor>, cx: &App) -> Pixels {
    let look = Look::of(editor.read(cx));
    look.text_size(cx) * look.formula_scale(cx)
}

/// The font of a note's text as it is now, and its size.
pub fn text_font(editor: &Entity<Editor>, cx: &App) -> (Font, Pixels) {
    let look = Look::of(editor.read(cx));
    (look.font(cx), look.text_size(cx))
}

/// The column of a note as it was drawn last, for what is drawn over it from outside. Its `left`
/// is from the left edge of the window.
pub fn drawn_column(editor: &Entity<Editor>, window: &Window, cx: &App) -> Option<TextColumn> {
    let editor = editor.read(cx);
    let look = Look::of(editor);
    let drawn = editor.drawn_text()?;
    let font_size = look.text_size(cx);
    let font_id = window.text_system().resolve_font(&look.font(cx));
    let em = window.text_system().em_layout_width(font_id, font_size);
    let left = drawn.text_left();
    let to_the_edge = drawn.bounds().right() - left;
    let width = match editor.page_column(cx) {
        Some(column) => column.text_width(drawn.bounds().size.width),
        None => match editor.soft_wrap_mode(cx) {
            SoftWrap::Bounded(columns) => (to_the_edge - em * 2.).min(em * columns as f32),
            _ => to_the_edge - em * 2.,
        },
    };
    Some(TextColumn {
        left,
        width: width.max(px(0.)),
        look,
    })
}

/// The column that a note would have in the middle of a page with nothing on it.
pub fn empty_column(page: Bounds<Pixels>, cx: &App) -> TextColumn {
    let width = Measures::new(cx)
        .column()
        .text_width(page.size.width)
        .max(px(0.));
    TextColumn {
        left: page.left() + (page.size.width - width) / 2.,
        width,
        look: Look::Reading,
    }
}

/// The column of the note's own text, in the text style `window` has now.
pub fn text_column(
    page: &TextOverlayContext,
    editor: &Entity<Editor>,
    window: &Window,
    cx: &App,
) -> TextColumn {
    let editor = editor.read(cx);
    let look = Look::of(editor);
    let font_size = window.text_style().font_size.to_pixels(window.rem_size());
    let font_id = window.text_system().resolve_font(&look.font(cx));
    let em = window.text_system().em_layout_width(font_id, font_size);
    let in_the_middle = editor.page_column(cx).zip(editor.last_bounds());
    let width = if let Some((column, bounds)) = in_the_middle {
        column.text_width(bounds.size.width)
    } else {
        // The editor wraps lines two characters short of its edge.
        let width = page.text_bounds.size.width - page.margin - em * 2.;
        match editor.soft_wrap_mode(cx) {
            SoftWrap::Bounded(columns) => width.min(em * columns as f32),
            _ => width,
        }
    };
    TextColumn {
        left: page.margin,
        width: width.max(px(0.)),
        look,
    }
}

/// How much of the foot of the page was under layers and a question asked again when it was
/// drawn last.
pub(crate) fn covered_foot(editor: &Editor) -> Pixels {
    editor
        .addon::<LivePreviewAddon>()
        .map_or(px(0.), |addon| addon.covered_foot.get())
}

fn layers(editor: &Editor) -> PageLayers {
    editor
        .addon::<LivePreviewAddon>()
        .map_or_else(PageLayers::default, |addon| addon.page_layer.clone())
}

/// Call it before the listeners of what is drawn under a layer are registered.
pub(crate) fn register(editor: &mut Editor, cx: &mut Context<Editor>) -> Subscription {
    let weak_editor = cx.weak_entity();
    editor.register_action::<editor::actions::Cancel>(move |_, window, cx| {
        let layers = weak_editor.read_with(cx, |editor, _| layers(editor));
        let Some(layers) = layers.ok().filter(|layers| !layers.is_none()) else {
            cx.propagate();
            return;
        };
        // As with the question asked again, Escape is first of all for what the
        // reader is in the middle of.
        let is_done_before_layer = weak_editor.update(cx, |editor, cx| {
            if editor.dismiss_menus_and_popups(true, window, cx) {
                cx.notify();
                return Some(true);
            }
            reading::is_selecting(editor, cx).then_some(false)
        });
        // One press puts away one thing, so the topmost layer that has
        // something is the only one to hear of it.
        let is_done = is_done_before_layer
            .ok()
            .flatten()
            .unwrap_or_else(|| layers.dismiss(window, cx));
        if !is_done {
            cx.propagate();
        }
    })
}

/// The whole phrase in a hint does what it says. Its click is never also a page turn.
pub fn hint_words(
    id: &'static str,
    words: impl Into<SharedString>,
    cx: &App,
    act: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let color = cx.theme().colors().text;
    div()
        .id(id)
        .debug_selector(move || id.into())
        .text_color(cx.theme().colors().text_muted)
        .hover(move |style| style.text_color(color))
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_click(move |event, window, cx| {
            cx.stop_propagation();
            // A double click must not also answer what its first half asked.
            if event.click_count() == 1 {
                act(window, cx);
            }
        })
        .child(words.into())
}

/// What the edge of the sheet says to a reader, who would only see that the page ends.
pub(crate) fn sheet_words(editor: &Editor, window: &Window, cx: &App) -> [String; 2] {
    let focus = editor.focus_handle(cx);
    let key = |action: &dyn gpui::Action, default: &str| {
        let bindings = window.bindings_for_action_in(action, &focus);
        // Of several keys the plain one is known to everybody.
        let plain = bindings.iter().find(|binding| {
            matches!(binding.keystrokes(), [key]
                if key.inner().key == default && !key.inner().modifiers.modified())
        });
        plain
            .or(bindings.last())
            .map(|binding| ui::text_for_keybinding_keystrokes(binding.keystrokes(), cx))
            .unwrap_or_else(|| ui::text_for_keystroke(&Default::default(), default, cx))
    };
    let down = key(&zed_actions::editor::MoveDown, "down");
    let lift = key(&ToggleSheet, "f7");
    [
        format!("{down} or a click shows more."),
        format!("{lift} lifts the sheet."),
    ]
}

fn draw_sheet(
    editor: &Entity<Editor>,
    page: &TextOverlayContext,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let note = editor.read(cx);
    let addon = note.addon::<LivePreviewAddon>()?;
    addon.sheet.as_ref()?;
    if is_partly_off_page(note)
        || addon.page_layer.by_owner[LayerOwner::Lines as usize]
            .as_ref()
            .is_some_and(|layer| layer.draws_sheet(cx))
    {
        return None;
    }
    let foot = page.text_bounds.size.height - addon.covered_foot.get();
    let drawn = note.drawn_text()?;
    let map = drawn.snapshot();
    let end = f64::from(map.max_point().row().0) + 1.;
    let column = text_column(page, editor, window, cx);
    let top = map.visual_viewport_y(end, page.top_row, page.line_height);
    let note_to_uncover = editor.downgrade();
    let next = move |window: &mut Window, cx: &mut App| {
        note_to_uncover
            .update(cx, |editor, cx| {
                // The page below does not hear this click, and the next key belongs to it.
                window.focus(&editor.focus_handle(cx), cx);
                sheet::uncover_next(editor, window, cx);
            })
            .ok();
    };
    let click = next.clone();
    let surface = div()
        .size_full()
        .overflow_hidden()
        .child(column.sheet_paper(page.text_bounds, top, cx))
        .child(
            div()
                .id("sheet")
                .absolute()
                .top(top.max(px(0.)))
                .bottom_0()
                .w_full()
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    click(window, cx);
                }),
        );
    let Some(hint) = addon.sheet_hint.as_ref() else {
        return Some(surface.into_any_element());
    };
    let has_room = hint.has_room;
    let cursor = note.selections.newest_anchor().head();
    let row = f64::from(cursor.to_display_point(map).row().0);
    let piece_top = map.visual_viewport_y(row, page.top_row, page.line_height);

    let [more, lift] = sheet_words(note, window, cx);
    let words = |cx: &App| {
        let note = editor.downgrade();
        h_flex()
            .pt_1()
            .flex_wrap()
            .gap_x_2()
            .text_sm()
            .child(hint_words("sheet-next", more.clone(), cx, next.clone()))
            .child(hint_words(
                "sheet-lift",
                lift.clone(),
                cx,
                move |window, cx| {
                    note.update(cx, |editor, cx| {
                        sheet::lift_sheet(editor, window, cx);
                    })
                    .ok();
                },
            ))
    };
    let mut missing_lines = None;
    if !has_room {
        let width = (page.text_bounds.size.width - page.margin).max(px(0.));
        let height = div()
            .w(width)
            .child(words(cx))
            .into_any_element()
            .layout_as_root(size(width, page.text_bounds.size.height).into(), window, cx)
            .height;
        let missing = top + height - foot;
        // Only as far as all of the last piece stays in sight. It may be higher than the page.
        let is_near = piece_top >= px(0.) && piece_top < foot && missing <= piece_top;
        if missing > px(0.) && is_near {
            missing_lines = Some(f64::from(missing / page.line_height));
        }
    }
    let surface = surface
        .child(
            words(cx)
                .absolute()
                .top(top)
                .left(page.margin)
                .right_0()
                .debug_selector(|| "sheet-hint".into()),
        )
        .into_any_element();
    if let Some(lines) = missing_lines {
        bring_hint(editor, lines, window, cx);
    }
    Some(surface)
}

/// Moves the page up by so many lines, for the words below the sheet's edge.
fn bring_hint(editor: &Entity<Editor>, lines: f64, window: &mut Window, cx: &mut App) {
    editor.update(cx, |editor, cx| {
        let hint = editor
            .addon_mut::<LivePreviewAddon>()
            .and_then(|addon| addon.sheet_hint.as_mut());
        if let Some(hint) = hint {
            hint.has_room = true;
            let map = editor.display_snapshot(cx);
            let mut position = editor.scroll_position(cx);
            position.y = map.row_after_visual_offset(position.y, lines);
            editor.set_scroll_position(position, window, cx);
        }
    });
}

/// The overlay of a note: the question strip, with the layers if there are any.
pub(crate) fn draw(
    editor: &Entity<Editor>,
    strip: Option<DrawnStrip>,
    page: &TextOverlayContext,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let mut over_page = Vec::new();
    over_page.extend(crate::ask_again::kept(editor.read(cx), cx));
    over_page.extend(draw_sheet(editor, page, window, cx));
    over_page.extend(reading::draw_edge(editor, page, window, cx));
    let layers = layers(editor.read(cx));
    let mut drawn = Vec::new();
    let mut wanted = Vec::new();
    for owner in LayerOwner::iter() {
        let Some(layer) = &layers.by_owner[owner as usize] else {
            continue;
        };
        let elements = layer.draw(page, editor, window, cx);
        if elements.foot.is_some() || layer.holds_foot(cx) {
            wanted.push(owner);
        }
        drawn.push((owner, elements));
    }
    let chosen = layers.choose_foot(&wanted, window, cx);
    let mut foot = None;
    for (owner, elements) in drawn {
        if Some(owner) == chosen {
            foot = elements.foot;
        } else if owner.is_transient() && wanted.contains(&owner) {
            // Its words can be part of the page, as with a citation in a narrow window.
            continue;
        }
        over_page.extend(elements.over_page);
    }
    let mut top = None;
    match strip {
        // The stand has the question in a line of its own there.
        Some(DrawnStrip::Top(_)) if layers.by_owner[LayerOwner::Stand as usize].is_some() => {}
        Some(DrawnStrip::Top(strip)) => top = Some(strip),
        Some(DrawnStrip::Foot(strip))
            if foot.is_none() && !chosen.is_some_and(LayerOwner::is_transient) =>
        {
            foot = Some(strip)
        }
        _ => {}
    }
    let covered = editor
        .read(cx)
        .addon::<LivePreviewAddon>()?
        .covered_foot
        .clone();
    covered.set(px(0.));
    let foot = foot.map(|foot| at_the_foot(foot, covered));
    let mut elements = over_page;
    elements.extend(top);
    elements.extend(foot);
    if elements.len() > 1 {
        return Some(
            Layers {
                bounds: page.text_bounds,
                elements,
            }
            .into_any_element(),
        );
    }
    elements.pop()
}

/// How high the foot of a layer was drawn last. Each layer of each note has its own.
pub type FootHeight = Rc<Cell<Pixels>>;

/// The foot of a layer that has the page above it end with a whole line: it also covers what is
/// left of one above it, which is `room` high. See [`crate::line_cut_at`]. That is found from
/// `height`, so the note is drawn once more when it changes.
pub fn foot_below_line(
    foot: AnyElement,
    height: FootHeight,
    room: Option<Pixels>,
    cx: &App,
) -> AnyElement {
    let measure = canvas(
        move |bounds, window, _| {
            if height.replace(bounds.size.height) != bounds.size.height {
                window.on_next_frame(|window, _| window.refresh());
            }
        },
        |_, _, _, _| {},
    );
    // It is not a part of the foot. A page is turned by what there is room for, and not by where
    // the lines are that stand on it now.
    // A see-through theme must not let the page show through.
    let background = Hsla {
        a: 1.,
        ..cx.theme().colors().editor_background
    };
    let rest_of_line = room.map(|room| {
        div()
            .debug_selector(|| "suzuri-rest-of-line".into())
            .absolute()
            .top(-room)
            .left_0()
            .w_full()
            .h(room)
            .bg(background)
    });
    div()
        .relative()
        .w_full()
        .children(rest_of_line)
        .child(foot)
        .child(measure.absolute().inset_0())
        .into_any_element()
}

/// `covered` is told how high the element is.
fn at_the_foot(element: AnyElement, covered: Rc<Cell<Pixels>>) -> AnyElement {
    let measure = canvas(
        move |bounds, _, _| covered.set(bounds.size.height),
        |_, _, _, _| {},
    );
    v_flex()
        .size_full()
        .justify_end()
        .child(
            div()
                .relative()
                .w_full()
                .child(element)
                .child(measure.absolute().inset_0()),
        )
        .into_any_element()
}

/// Elements on top of each other, each laid out as if it were alone. A flex
/// box would lay out the pinned question again, which is already measured.
struct Layers {
    bounds: Bounds<Pixels>,
    elements: Vec<AnyElement>,
}

impl gpui::Element for Layers {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        let mut style = gpui::Style::default();
        style.size.width = self.bounds.size.width.into();
        style.size.height = self.bounds.size.height.into();
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        for element in &mut self.elements {
            element.prepaint_as_root(self.bounds.origin, self.bounds.size.into(), window, cx);
        }
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        for element in &mut self.elements {
            element.paint(window, cx);
        }
    }
}
