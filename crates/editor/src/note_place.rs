//! SUZURI: The place in a note, kept from one day to the next: the line at the top of the screen
//! and the cursor. It is stored under the path of the note, for one that was closed, and under its
//! tab, for one that is open twice. A line is known by its text, as a fold is, so that the place is
//! found again when the note has changed meanwhile. The note itself is never written to.

mod store;
#[cfg(test)]
mod tests;

use std::{cmp::Reverse, future::Future, mem, time::Duration};

use anyhow::Result;
use collections::HashMap;
use gpui::{App, AppContext as _, Context, Pixels, Task, Window, point};
use language::Point;
use multi_buffer::{Anchor, MultiBufferRow, MultiBufferSnapshot, ToPoint as _};
use serde::{Deserialize, Serialize};
use settings::{RestoreOnStartupBehavior, Settings as _};
use text::Bias;
use util::ResultExt as _;
use workspace::{ItemId, WorkspaceId, WorkspaceSettings};

use crate::{
    DisplayPoint, Editor, RowExt as _, SelectionEffects, SelectionHistoryMode,
    display_map::{DisplayRow, DisplaySnapshot, ToDisplayPoint as _},
    scroll::{ScrollAnchor, ScrollOffset, WasScrolled},
};
use store::SuzuriNotePlacesDb;
pub(crate) use store::forget_closed_tabs;

/// How long after the student has moved the place is written. Meanwhile it goes on moving.
const SAVE_DELAY: Duration = Duration::from_millis(400);

/// Lines that are remembered on either side of one, and how far away they may be.
const NEIGHBORS: usize = 3;
const FARTHEST_NEIGHBOR: u32 = 30;

/// Letters and digits that a line has to have for its text to tell it from others.
const LEAST_LETTERS: usize = 3;

/// In a file longer than this a place is not looked for when it is not where it was.
const LONGEST_SEARCHED: usize = 8 * 1024 * 1024;

/// Finds the first text on the screen and how far below the top of the window it starts, or `None`
/// when the line at the top says as much. See `Addon::first_text_on_screen`.
pub type FirstTextOnScreen =
    fn(&mut Editor, &Window, &mut Context<Editor>) -> Option<(Anchor, Pixels)>;

/// See to it that [`Editor::opened_text`] gets to where it belongs.
pub type SettleOpenedPlace = fn(&mut Editor, &mut Window, &mut Context<Editor>);

/// Where a note was left.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct NotePlace {
    /// `None` at the very top, which stays the top whatever is written there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    top: Option<TopOfScreen>,
    cursor: Spot,
    /// The other end of what is selected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    selected_from: Option<Spot>,
    /// The line left lit when the reader said good night.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    worked_on: Option<Spot>,
    /// The words the reader left for their return.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    words: Option<String>,
}

/// What a `ScrollAnchor` says, with text in place of the anchor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct TopOfScreen {
    line: Spot,
    /// In rows. A widget that is drawn in place of several lines starts at the first of them.
    below_line: ScrollOffset,
    right: ScrollOffset,
    /// The first text on the screen, and how many lines below the top it starts, when the top is
    /// in the middle of a widget, or that of a page, whose rows are not as high as while writing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text: Option<(Spot, f64)>,
}

/// A position in a text that can change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Spot {
    row: u32,
    column: u32,
    /// The line itself and some around it: how many rows below this one, and a hash of the text.
    /// Lines with next to nothing on them are left out.
    lines: Vec<(i32, u32)>,
}

impl Spot {
    pub fn new(position: Point, text: &MultiBufferSnapshot) -> Self {
        let line = |row: u32| Some((row as i32 - position.row as i32, line_hash(row, text)?));
        let above = position.row.saturating_sub(FARTHEST_NEIGHBOR)..position.row;
        let last_below = text.max_row().0.min(position.row + FARTHEST_NEIGHBOR);
        Self {
            row: position.row,
            column: position.column,
            lines: line(position.row)
                .into_iter()
                .chain(above.rev().filter_map(line).take(NEIGHBORS))
                .chain(
                    (position.row + 1..=last_below)
                        .filter_map(line)
                        .take(NEIGHBORS),
                )
                .collect(),
        }
    }

    /// `None` when the text has become so different that there is nothing to go by.
    pub fn find(&self, text: &MultiBufferSnapshot) -> Option<Point> {
        let row = self.moved_to(text).unwrap_or(self.row);
        (row <= text.max_row().0).then(|| text.clip_point(Point::new(row, self.column), Bias::Left))
    }

    /// The row it is in now, or `None` when it is where it was or nothing of it is left.
    fn moved_to(&self, text: &MultiBufferSnapshot) -> Option<u32> {
        let last_row = text.max_row().0;
        let is_there = self.lines.iter().all(|(below, hash)| {
            self.row
                .checked_add_signed(*below)
                .filter(|row| *row <= last_row)
                .and_then(|row| line_hash(row, text))
                == Some(*hash)
        });
        if is_there || text.len().0 > LONGEST_SEARCHED {
            return None;
        }

        // Every line that is still in the note says where the spot would be. The line itself
        // counts as much as all on one side of it.
        let mut votes = HashMap::<u32, usize>::default();
        for_each_line(text, |row, hash| {
            for (below, _) in self.lines.iter().filter(|(_, line)| *line == hash) {
                if let Some(row) = row.checked_add_signed(-below) {
                    *votes.entry(row).or_default() += if *below == 0 { NEIGHBORS } else { 1 };
                }
            }
        });
        votes
            .into_iter()
            .max_by_key(|(row, votes)| (*votes, Reverse((row.abs_diff(self.row), *row))))
            .map(|(row, _)| row)
    }
}

/// Written to the database, so it has to stay the same from one version to the next. The spaces
/// do not count: indenting a line does not make it another.
struct LineHash {
    hash: u32,
    letters: usize,
}

impl Default for LineHash {
    fn default() -> Self {
        Self {
            hash: 0x811c_9dc5,
            letters: 0,
        }
    }
}

impl LineHash {
    fn add(&mut self, text: &str) {
        for character in text.chars().filter(|character| !character.is_whitespace()) {
            self.letters += usize::from(character.is_alphanumeric());
            for byte in character.encode_utf8(&mut [0; 4]).bytes() {
                self.hash = (self.hash ^ u32::from(byte)).wrapping_mul(0x0100_0193);
            }
        }
    }

    fn finish(self) -> Option<u32> {
        (self.letters >= LEAST_LETTERS).then_some(self.hash)
    }
}

fn line_hash(row: u32, text: &MultiBufferSnapshot) -> Option<u32> {
    let end = Point::new(row, text.line_len(MultiBufferRow(row)));
    let mut line = LineHash::default();
    for chunk in text.text_for_range(Point::new(row, 0)..end) {
        line.add(chunk);
    }
    line.finish()
}

fn for_each_line(text: &MultiBufferSnapshot, mut act: impl FnMut(u32, u32)) {
    let mut row = 0;
    let mut line = LineHash::default();
    for chunk in text.text_for_range(Point::zero()..text.max_point()) {
        let mut parts = chunk.split('\n');
        line.add(parts.next().unwrap_or_default());
        for part in parts {
            if let Some(hash) = mem::take(&mut line).finish() {
                act(row, hash);
            }
            row += 1;
            line.add(part);
        }
    }
    if let Some(hash) = line.finish() {
        act(row, hash);
    }
}

/// Where a note was opened, for as long as nobody has moved it.
#[derive(Clone, Copy)]
pub(crate) struct OpenedAt {
    scroll: ScrollAnchor,
    text: Option<(Anchor, f64)>,
}

/// The text a note was opened at. See [`Editor::opened_text`].
pub struct OpenedText {
    pub text: Anchor,
    /// How many lines below the top of the editor the text belongs.
    pub lines: f64,
    /// Whether the line at the top of the editor is enough to have it there. The text can still be
    /// in a widget now.
    pub is_top_line: bool,
}

/// What an editor knows of the place in its note.
#[derive(Default)]
pub(crate) struct PlaceMemory {
    /// As it was read or written last.
    known: Option<NotePlace>,
    has_moved: bool,
    save_soon: Option<Task<()>>,
}

impl Editor {
    fn keeps_place(&self, cx: &App) -> bool {
        self.workspace.is_some()
            && self.mode.is_full()
            && self.buffer.read(cx).is_singleton()
            && SuzuriNotePlacesDb::try_global(cx).is_some()
    }

    /// The path a place is stored under. A remote file has none, which is a path on another
    /// machine.
    fn note_path(&self, cx: &App) -> Option<String> {
        if !WorkspaceSettings::get(None, cx).restore_on_file_reopen {
            return None;
        }
        let buffer = self.buffer.read(cx).as_singleton()?;
        let file = buffer.read(cx).file()?.as_local()?;
        // A lossy copy of a path that is not UTF-8 would name another file.
        file.abs_path(cx).to_str().map(str::to_owned)
    }

    /// Opens a note where it was left, whichever way it is opened. What leads to a place of its
    /// own, such as a link to a heading, scrolls there afterwards.
    pub(crate) fn open_note_at_kept_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.note_path(cx)
            && let Some(place) = store::place_of_note(&path, cx)
        {
            self.open_at(place, window, cx);
        }
    }

    /// Restores a tab where it was left. The other tabs of the note can be elsewhere in it.
    pub(crate) fn open_tab_at_kept_place(
        &mut self,
        item_id: ItemId,
        workspace_id: WorkspaceId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(place) = store::place_of_tab(item_id, workspace_id, cx) {
            self.open_at(place, window, cx);
        } else if self.scroll_position(cx).y == 0. {
            self.open_note_at_kept_place(window, cx);
        }
    }

    fn open_at(&mut self, place: NotePlace, window: &mut Window, cx: &mut Context<Self>) {
        let map = self.display_snapshot(cx);
        let text = map.buffer_snapshot();
        let head = place.cursor.find(text).unwrap_or_default();
        let tail = place
            .selected_from
            .as_ref()
            .and_then(|spot| spot.find(text))
            .unwrap_or(head);
        let is_selected = self
            .selections
            .all::<Point>(&map)
            .iter()
            .any(|selection| selection.head() == head && selection.tail() == tail);
        let opened_at = place.top.as_ref().and_then(|top| {
            Some(OpenedAt {
                scroll: ScrollAnchor {
                    anchor: text.anchor_before(top.line.find(text)?),
                    offset: point(top.right, top.below_line),
                },
                text: top
                    .text
                    .as_ref()
                    .and_then(|(spot, lines)| Some((text.anchor_after(spot.find(text)?), *lines))),
            })
        });

        if !is_selected {
            // Going back through the selections does not lead to the start of the note.
            self.selection_history.mode = SelectionHistoryMode::Skipping;
            self.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
                selections.select_ranges([tail..head])
            });
            self.selection_history.mode = SelectionHistoryMode::Normal;
        }
        let scroll = opened_at.map_or_else(ScrollAnchor::new, |opened_at| opened_at.scroll);
        self.set_scroll_anchor(scroll, window, cx);
        self.scroll_manager.opened_at = opened_at;
        self.place.known = Some(place);
    }

    /// The text the note was opened at, or `None` once somebody has moved the page. A widget is
    /// measured while it is drawn, so whoever draws text in one has to see to it that this text
    /// gets to where it belongs.
    pub fn opened_text(&self) -> Option<OpenedText> {
        let opened_at = self.scroll_manager.opened_at?;
        let (text, lines) = opened_at
            .text
            .unwrap_or((opened_at.scroll.anchor, -opened_at.scroll.offset.y));
        Some(OpenedText {
            text,
            lines,
            is_top_line: opened_at.text.is_none(),
        })
    }

    /// Runs when the note is drawn for the first time, which can be long after it was opened in a
    /// tab behind another one.
    pub(crate) fn settle_opened_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.scroll_manager.opened_at.is_some()
            && let Some(settle) = self
                .addons
                .values()
                .find_map(|addon| addon.settle_opened_place())
        {
            settle(self, window, cx);
        }
    }

    /// Scrolls a note that has just been opened, which does not count as moving it.
    pub fn correct_opened_place(
        &mut self,
        lines: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut opened_at) = self.scroll_manager.opened_at else {
            return;
        };
        let map = self.display_snapshot(cx);
        let mut position = self.scroll_manager.scroll_position(&map, cx);
        position.y = map.row_after_visual_offset(position.y, lines);
        self.set_scroll_position(position, window, cx);
        opened_at.scroll = self
            .scroll_manager
            .native_anchor(&self.display_snapshot(cx), cx);
        self.scroll_manager.opened_at = Some(opened_at);
    }

    /// Says that the page is on its way to somewhere else.
    pub fn leave_opened_place(&mut self) {
        self.scroll_manager.opened_at = None;
    }

    /// Goes on showing the place the note was opened at while the widgets there are drawn and get
    /// their height. Until then one can be lower than the place in it is deep, or the note can end
    /// above it.
    pub(crate) fn hold_opened_place(
        &mut self,
        map: &DisplaySnapshot,
        max_scroll_top: ScrollOffset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> WasScrolled {
        let Some(opened_at) = self.scroll_manager.opened_at else {
            return WasScrolled(false);
        };
        let row = opened_at.scroll.anchor.to_display_point(map).row();
        let mut y = row.as_f64() + opened_at.scroll.offset.y;
        if opened_at.scroll.offset.y >= 1. {
            // Its last row is enough for a widget to be drawn, and measured.
            y = y.min(last_row_of_widgets(row, y, map).as_f64());
        }
        y = y.min(max_scroll_top);

        let mut position = self.scroll_manager.scroll_position(map, cx);
        if (position.y - y).abs() < 1e-3 {
            return WasScrolled(false);
        }
        position.y = y;
        let was_scrolled = self.set_scroll_position(position, window, cx);
        self.scroll_manager.opened_at = Some(opened_at);
        was_scrolled
    }

    /// The line and words left by Good Night. A second tab may have left newer words.
    pub fn evening_place(&self, cx: &App) -> (Option<Spot>, Option<String>) {
        let saved = self
            .note_path(cx)
            .and_then(|path| store::place_of_note(&path, cx));
        saved
            .as_ref()
            .or(self.place.known.as_ref())
            .map(|place| (place.worked_on.clone(), place.words.clone()))
            .unwrap_or_default()
    }

    /// Replaces the evening's line and words, submitting the write without a scroll debounce.
    pub fn set_evening_place(
        &mut self,
        worked_on: Option<Spot>,
        words: Option<String>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.place.has_moved = true;
        self.place.save_soon.take();
        let first_text = self.first_text_on_screen(window, cx);
        let mut place = self.current_place(first_text, cx);
        place.worked_on = worked_on;
        place.words = words.filter(|words| !words.trim().is_empty());
        self.place.known = Some(place);
        self.place.has_moved = false;
        if self.keeps_place(cx) {
            self.write_place(cx);
        }
    }

    /// Takes the words away, keeping the line where they were left.
    pub fn take_evening_words(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let (worked_on, words) = self.evening_place(cx);
        if words.is_some() {
            self.set_evening_place(worked_on, None, window, cx);
        }
        words
    }

    /// Call it when the student has scrolled or moved the cursor.
    pub(crate) fn place_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.keeps_place(cx) {
            return;
        }
        self.place.has_moved = true;
        if self.place.save_soon.is_none() {
            self.place.save_soon = Some(cx.spawn_in(window, async move |editor, cx| {
                cx.background_executor().timer(SAVE_DELAY).await;
                editor
                    .update_in(cx, |editor, window, cx| {
                        editor.place.save_soon = None;
                        editor.save_place(window, cx);
                    })
                    .ok();
            }));
        }
    }

    /// Writes the place down if it has changed since it was written last.
    pub(crate) fn save_place(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.place.has_moved || !self.keeps_place(cx) {
            return;
        }
        let first_text = self.first_text_on_screen(window, cx);
        if !self.take_place(first_text, cx) {
            return;
        }
        self.write_place(cx);
    }

    fn write_place(&self, cx: &mut Context<Self>) {
        self.write_place_of_note(cx).detach();
        if let Some(workspace_id) = self.workspace_serialization_id(cx)
            && let Some(place) = &self.place.known
        {
            let item_id = cx.entity_id().as_u64() as ItemId;
            let write = store::write_place_of_tab(item_id, workspace_id, place, cx);
            cx.background_spawn(async move { write.await.log_err() })
                .detach();
        }
    }

    /// For a note that goes away without its window saying so.
    pub(crate) fn save_place_on_release(&mut self, cx: &mut App) {
        if self.place.has_moved && self.keeps_place(cx) && self.take_place(None, cx) {
            self.write_place_of_note(cx).detach();
        }
    }

    /// Writes the place down along with the tab, also when nobody has touched the note since it was
    /// opened: a tab that was restored has a new number, and the old one is forgotten.
    pub(crate) fn place_for_tab(
        &mut self,
        item_id: ItemId,
        workspace_id: WorkspaceId,
        cx: &mut Context<Self>,
    ) -> Option<impl Future<Output = Result<()>> + use<>> {
        if !self.keeps_place(cx)
            || WorkspaceSettings::get(None, cx).restore_on_startup
                == RestoreOnStartupBehavior::EmptyTab
        {
            return None;
        }
        // It is saved again, with what only the window knows, when it is time for that. This can be
        // the last chance, though.
        let mut has_moved = self.place.has_moved;
        if has_moved || self.place.known.is_none() {
            has_moved &= self.take_place(None, cx);
            self.place.has_moved = self.place.save_soon.is_some();
        }
        let write_note = if has_moved {
            Some(self.write_place_of_note(cx))
        } else {
            // Enter can have queued the write just before the window asked to close.
            self.note_path(cx)
                .and_then(|path| store::flush_place_of_note(path, cx))
        };
        let place = self.place.known.as_ref()?;
        let write_tab = store::write_place_of_tab(item_id, workspace_id, place, cx);
        Some(async move {
            if let Some(write_note) = write_note {
                write_note.await;
            }
            write_tab.await
        })
    }

    fn write_place_of_note(&self, cx: &mut App) -> Task<()> {
        match (self.note_path(cx), &self.place.known) {
            (Some(path), Some(place)) => store::write_place_of_note(path, place.clone(), cx),
            _ => Task::ready(()),
        }
    }

    /// Notes where the student is. Returns whether that is somewhere else than before.
    fn take_place(&mut self, first_text: Option<(Anchor, f64)>, cx: &mut App) -> bool {
        self.place.has_moved = false;
        let place = self.current_place(first_text, cx);
        let has_changed = self.place.known.as_ref() != Some(&place);
        self.place.known = Some(place);
        has_changed
    }

    fn current_place(&self, first_text: Option<(Anchor, f64)>, cx: &mut App) -> NotePlace {
        let map = self.display_snapshot(cx);
        let text = map.buffer_snapshot();
        let scrolled = self.scroll_manager.scroll_position(&map, cx).y;
        let top = match &self.place.known {
            // The page can still be on its way there.
            Some(known) if self.scroll_manager.opened_at.is_some() => known.top.clone(),
            _ if scrolled <= 0. => None,
            _ => {
                // Not the line the page was scrolled to: when that was in a widget, a click there
                // has put the source in its place since, whose lines are found on their own.
                let top_row = DisplayPoint::new(DisplayRow(scrolled as u32), 0);
                let line = map.clip_point(top_row, Bias::Left).to_point(&map);
                Some(TopOfScreen {
                    line: Spot::new(line, text),
                    below_line: scrolled - line.to_display_point(&map).row().as_f64(),
                    right: self.scroll_manager.native_anchor(&map, cx).offset.x,
                    text: first_text
                        .map(|(anchor, lines)| (Spot::new(anchor.to_point(text), text), lines)),
                })
            }
        };
        let (worked_on, words) = self.evening_place(cx);
        let selection = self.selections.newest::<Point>(&map);
        if let Some(cursor) = self.cursor_for_page(selection.head(), scrolled, &map) {
            return NotePlace {
                top,
                cursor: Spot::new(cursor, text),
                selected_from: None,
                worked_on,
                words,
            };
        }
        NotePlace {
            top,
            cursor: Spot::new(selection.head(), text),
            selected_from: (!selection.is_empty()).then(|| Spot::new(selection.tail(), text)),
            worked_on,
            words,
        }
    }

    /// Nobody sees the cursor of a page, and it stays behind when the page is scrolled. The first
    /// arrow key would lead back to it the next day, so it is remembered on a line that is on the
    /// screen. In a widget it would open the source, so there it is a line beside it.
    fn cursor_for_page(
        &self,
        cursor: Point,
        scrolled: ScrollOffset,
        map: &DisplaySnapshot,
    ) -> Option<Point> {
        if !self.is_page() {
            return None;
        }
        let top = map.visual_y_for_row(scrolled);
        let screen = top..top + self.visible_line_count()?;
        let is_on_screen = |position: Point| {
            screen.contains(&map.visual_y_for_row(position.to_display_point(map).row().as_f64()))
        };
        if is_on_screen(cursor) {
            return None;
        }
        let row_at = |row: ScrollOffset| {
            let start = DisplayPoint::new(DisplayRow(row as u32).min(map.max_point().row()), 0);
            map.display_point_to_point(start, Bias::Left).row
        };
        let top_row = row_at(scrolled);
        let bottom_row = row_at(map.row_for_visual_y(screen.end));
        let start_of =
            |row: u32| (!map.is_line_folded(MultiBufferRow(row))).then(|| Point::new(row, 0));
        (top_row..=bottom_row)
            .filter_map(start_of)
            .find(|start| is_on_screen(*start))
            .or_else(|| (0..=top_row).rev().find_map(start_of))
    }

    fn first_text_on_screen(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<(Anchor, f64)> {
        let map = self.display_snapshot(cx);
        let is_top_line =
            !self.is_page() && self.scroll_manager.native_anchor(&map, cx).offset.y < 1.;
        if self.scroll_manager.opened_at.is_some() || is_top_line {
            return None;
        }
        let find = self
            .addons
            .values()
            .find_map(|addon| addon.first_text_on_screen())?;
        let (text, y) = find(self, window, cx)?;
        let line_height = self
            .style
            .as_ref()?
            .text
            .line_height_in_pixels(window.rem_size());
        Some((
            text,
            f64::from((y - self.last_bounds()?.top()) / line_height),
        ))
    }
}

/// The last row of what is drawn below or in place of the line at `row`, as far as `y`.
fn last_row_of_widgets(row: DisplayRow, y: ScrollOffset, map: &DisplaySnapshot) -> DisplayRow {
    let end = (y.ceil() as u32).min(map.max_point().row().0) + 1;
    let mut last = row;
    for (start, block) in map.blocks_in_range(row..DisplayRow(end)) {
        if start > last.next_row() {
            break;
        }
        last = last.max(DisplayRow((start.0 + block.height()).saturating_sub(1)));
    }
    last
}
