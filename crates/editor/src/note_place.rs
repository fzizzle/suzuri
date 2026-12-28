//! SUZURI: The place in a note, kept from one day to the next: the line at the top of the screen
//! and the cursor. It is stored under the path of the note, for one that was closed, and under its
//! tab, for one that is open twice. A line is known by its text, as a fold is, so that the place is
//! found again when the note has changed meanwhile. The note itself is never written to.

mod store;
#[cfg(test)]
mod tests;

use std::{
    cmp::Reverse,
    future::Future,
    mem,
    time::{Duration, SystemTime},
};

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
    DisplayPoint, Editor, EditorEvent, RowExt as _, SelectionEffects, SelectionHistoryMode,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    selection_digest: Option<String>,
    #[serde(flatten)]
    marks: PageMarks,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct PageMarks {
    #[serde(flatten)]
    work: NoteWork,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sheet: Option<SavedSheet>,
}

/// The last line worked on and anything deliberately left there for the next opening.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NoteWork {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worked_on: Option<Spot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub words: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worked_at: Option<SystemTime>,
    /// The words that were there before, kept for whoever wants them back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub put_away: Option<LeftWords>,
    /// Words that are being written and were not said yet. The note can close over them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<LeftWords>,
}

/// Words left at a line of a note, and when.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LeftWords {
    pub at: Spot,
    pub words: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_at: Option<SystemTime>,
}

impl NoteWork {
    /// The words that are to be read there.
    pub fn left_words(&self) -> Option<LeftWords> {
        Some(LeftWords {
            at: self.worked_on.clone()?,
            words: self.words.clone()?,
            left_at: self.worked_at,
        })
    }

    /// Words that the note closed over count as said.
    pub fn say_draft(&mut self) {
        if let Some(draft) = self.draft.take() {
            self.put_words_away();
            self.worked_on = Some(draft.at);
            self.words = Some(draft.words);
            self.worked_at = draft.left_at;
        }
    }

    fn put_words_away(&mut self) {
        let words = self.draft.take().or_else(|| self.left_words());
        if words.is_some() {
            self.put_away = words;
        }
        self.words = None;
    }
}

/// The last visible piece and any visible rows of the formula at its foot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedSheet {
    pub from: Spot,
    pub shown_rows: Option<usize>,
    /// A boundary before the whole formula, safe even without the preview.
    pub before_formula: Option<Spot>,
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

    /// Finds a place for a visual cue only with enough surviving context to identify its line.
    pub fn find_for_certain(&self, text: &MultiBufferSnapshot) -> Option<Point> {
        let row = if self.lines_match_at(self.row, text) {
            self.row
        } else {
            let votes = self.votes(text);
            let (&row, &count) = votes.iter().max_by_key(|(_, count)| *count)?;
            if votes
                .values()
                .filter(|votes| **votes == count)
                .nth(1)
                .is_some()
            {
                return None;
            }
            row
        };
        let stands = |(below, hash): &(i32, u32)| {
            row.checked_add_signed(*below)
                .filter(|row| *row <= text.max_row().0)
                .and_then(|row| line_hash(row, text))
                == Some(*hash)
        };
        let own = self.lines.iter().find(|(below, _)| *below == 0);
        let around = self.lines.iter().filter(|(below, _)| *below != 0);
        let certain = if own.is_some_and(stands) {
            let count = around.clone().count();
            around.filter(|line| stands(line)).count() * 2 >= count
        } else {
            let above = around.clone().find(|(below, _)| *below < 0);
            let below = around.clone().find(|(below, _)| *below > 0);
            above.is_some_and(stands)
                && below.is_some_and(stands)
                && row <= text.max_row().0
                && text
                    .text_for_range(
                        Point::new(row, 0)..Point::new(row, text.line_len(MultiBufferRow(row))),
                    )
                    .any(|chunk| !chunk.trim().is_empty())
        };
        certain.then(|| text.clip_point(Point::new(row, self.column), Bias::Left))
    }

    /// One exact line can carry the words without being a reliable destination for a light.
    pub fn same_line_at(&self, at: Point, text: &MultiBufferSnapshot) -> bool {
        let Some((_, hash)) = self.lines.iter().find(|(below, _)| *below == 0) else {
            return false;
        };
        if text.len().0 > LONGEST_SEARCHED || line_hash(at.row, text) != Some(*hash) {
            return false;
        }
        let neighbor_stands = self.lines.iter().any(|(below, hash)| {
            *below != 0
                && at
                    .row
                    .checked_add_signed(*below)
                    .filter(|row| *row <= text.max_row().0)
                    .and_then(|row| line_hash(row, text))
                    == Some(*hash)
        });
        if !neighbor_stands {
            return false;
        }
        let mut repeated = false;
        for_each_line(text, |row, known| {
            repeated |= row != at.row && known == *hash
        });
        !repeated
    }

    /// Finds the precise boundary of a saved cover, falling back when its line was replaced.
    pub fn find_cover_boundary(&self, text: &MultiBufferSnapshot) -> Option<Point> {
        if self.row <= text.max_row().0
            && !self.lines.is_empty()
            && self.lines_match_at(self.row, text)
            && self.column <= text.line_len(MultiBufferRow(self.row))
        {
            return Some(text.clip_point(Point::new(self.row, self.column), Bias::Left));
        }
        let point = self.find_for_certain(text)?;
        let own = self.lines.iter().find(|(below, _)| *below == 0);
        let same = if let Some((_, hash)) = own {
            line_hash(point.row, text) == Some(*hash)
        } else {
            // Formula delimiters have too few letters to contribute a hash.
            self.lines_match_at(point.row, text)
                && self.column <= text.line_len(MultiBufferRow(point.row))
        };
        same.then_some(point)
    }

    /// The nearest surviving line from before this spot. A repeated line is unsafe as a cover.
    pub fn known_line_above(&self, text: &MultiBufferSnapshot) -> Option<Point> {
        if text.len().0 > LONGEST_SEARCHED {
            return None;
        }
        let mut matches = [None; NEIGHBORS];
        let mut repeated = [false; NEIGHBORS];
        let above = self.lines.iter().filter(|(below, _)| *below < 0);
        for_each_line(text, |row, hash| {
            for (index, (_, original)) in above.clone().enumerate() {
                if hash == *original {
                    repeated[index] |= matches[index].replace(row).is_some();
                }
            }
        });
        matches
            .into_iter()
            .zip(repeated)
            .find_map(|(row, repeated)| {
                let row = row.filter(|_| !repeated)?;
                Some(Point::new(row, text.line_len(MultiBufferRow(row))))
            })
    }

    fn lines_match_at(&self, at: u32, text: &MultiBufferSnapshot) -> bool {
        self.lines.iter().all(|(below, hash)| {
            at.checked_add_signed(*below)
                .filter(|row| *row <= text.max_row().0)
                .and_then(|row| line_hash(row, text))
                == Some(*hash)
        })
    }

    /// The row it is in now, or `None` when it is where it was or nothing of it is left.
    fn moved_to(&self, text: &MultiBufferSnapshot) -> Option<u32> {
        if self.lines_match_at(self.row, text) {
            return None;
        }
        self.votes(text)
            .into_iter()
            .max_by_key(|(row, votes)| (*votes, Reverse((row.abs_diff(self.row), *row))))
            .map(|(row, _)| row)
    }

    fn votes(&self, text: &MultiBufferSnapshot) -> HashMap<u32, usize> {
        let mut votes = HashMap::default();
        if text.len().0 > LONGEST_SEARCHED {
            return votes;
        }
        // Every line that is still in the note says where the spot would be. The line itself
        // counts as much as all on one side of it.
        for_each_line(text, |row, hash| {
            for (below, _) in self.lines.iter().filter(|(_, line)| *line == hash) {
                if let Some(row) = row.checked_add_signed(-below) {
                    *votes.entry(row).or_default() += if *below == 0 { NEIGHBORS } else { 1 };
                }
            }
        });
        votes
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
    opened: Option<PageMarks>,
    /// The text as it was last, so that the place can be told in it once it is gone.
    text_before: Option<MultiBufferSnapshot>,
    /// Where the student was when a program emptied the file, until there is text in it again.
    emptied: Option<NotePlace>,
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
        WorkspaceSettings::get(None, cx)
            .restore_on_file_reopen
            .then(|| self.path_of_marks(cx))
            .flatten()
    }

    /// The path under which words are kept. They were left on purpose, so they are kept too where
    /// notes open at their top.
    fn path_of_marks(&self, cx: &App) -> Option<String> {
        let buffer = self.buffer.read(cx).as_singleton()?;
        let file = buffer.read(cx).file()?.as_local()?;
        // A lossy copy of a path that is not UTF-8 would name another file.
        file.abs_path(cx).to_str().map(str::to_owned)
    }

    /// Opens a note where it was left, whichever way it is opened. What leads to a place of its
    /// own, such as a link to a heading, scrolls there afterwards.
    pub(crate) fn open_note_at_kept_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.note_path(cx) else {
            let work = self.note_work(cx);
            if work.words.is_some() || work.draft.is_some() {
                self.place.opened = Some(PageMarks { work, sheet: None });
                cx.emit(EditorEvent::NotePlaceOpened);
            }
            return;
        };
        let staged = store::staged_marks(&path, cx).cloned();
        if let Some(mut place) = store::place_of_note(&path, cx) {
            if let Some(staged) = staged {
                place.marks = staged;
            }
            self.open_at(place, window, cx);
        } else if let Some(staged) = staged {
            self.place.opened = Some(staged);
            cx.emit(EditorEvent::NotePlaceOpened);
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
        if let Some(mut place) = store::place_of_tab(item_id, workspace_id, cx) {
            if let Some(latest) = self.page_marks(cx) {
                place.marks = latest;
            }
            self.open_at(place, window, cx);
        } else if self.scroll_position(cx).y == 0. {
            self.open_note_at_kept_place(window, cx);
        }
    }

    fn open_at(&mut self, place: NotePlace, window: &mut Window, cx: &mut Context<Self>) {
        self.go_to_place(&place, window, cx);
        // It can be opened in the very moment in which its file is empty.
        if self.buffer.read(cx).snapshot(cx).len().0 == 0 {
            self.place.emptied = Some(place.clone());
        }
        self.place.opened = Some(place.marks.clone());
        self.place.known = Some(place);
        cx.emit(EditorEvent::NotePlaceOpened);
    }

    // The lines around both ends can still be there even after a rewrite in between.
    // The next keystroke must not replace words the student never selected.
    fn selection_digest(
        &self,
        head: Point,
        tail: Point,
        text: &MultiBufferSnapshot,
        cx: &App,
    ) -> Option<String> {
        if head == tail || !suzuri_kept::is_markdown(self.path_of_marks(cx)?.as_ref()) {
            return None;
        }
        let selected = text
            .text_for_range(head.min(tail)..head.max(tail))
            .collect::<String>();
        Some(suzuri_kept::base_digest(&selected))
    }

    /// Puts the cursor and the page where `place` says, as far as its lines can still be found.
    fn go_to_place(&mut self, place: &NotePlace, window: &mut Window, cx: &mut Context<Self>) {
        let map = self.display_snapshot(cx);
        let text = map.buffer_snapshot();
        let head = place.cursor.find(text).unwrap_or_default();
        let tail = place
            .selected_from
            .as_ref()
            .and_then(|spot| spot.find(text))
            .filter(|tail| place.selection_digest == self.selection_digest(head, *tail, text, cx))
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
    }

    /// From now on the place can be told in the text as it is now, whatever a program does to it.
    pub(crate) fn remember_text(&mut self, cx: &App) {
        if self.mode.is_full() && self.buffer.read(cx).is_singleton() {
            self.place.text_before = Some(self.buffer.read(cx).snapshot(cx));
        }
    }

    /// A program that writes a file anew can leave it empty for a moment. The place from before is
    /// held, as text, and gone back to when there is text again. What the student takes out leaves
    /// the file unsaved, and is not held.
    pub(crate) fn hold_place_while_emptied(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(before) = self.place.text_before.take() else {
            return;
        };
        self.remember_text(cx);
        let is_from_the_file = self
            .buffer
            .read(cx)
            .as_singleton()
            .is_some_and(|buffer| !buffer.read(cx).is_dirty());
        if !is_from_the_file {
            self.place.emptied = None;
            return;
        }
        let is_blank = |text: &MultiBufferSnapshot| {
            text.text_for_range(Point::zero()..text.max_point())
                .all(|chunk| chunk.trim().is_empty())
        };
        let Some(text) = &self.place.text_before else {
            return;
        };
        if is_blank(text) {
            if self.place.emptied.is_none() && !is_blank(&before) {
                self.place.emptied = Some(self.place_in(&before, cx));
            }
        } else if let Some(place) = self.place.emptied.take() {
            self.go_to_place(&place, window, cx);
            self.place.known = Some(place);
        }
    }

    /// Where the student was in `text`, which is no longer what the editor shows.
    fn place_in(&self, text: &MultiBufferSnapshot, cx: &App) -> NotePlace {
        let scroll = self.scroll_manager.shared_scroll_anchor(cx).scroll_anchor;
        let line = scroll.anchor.to_point(text);
        let selection = self.selections.newest_anchor();
        let (head, tail) = (
            selection.head().to_point(text),
            selection.tail().to_point(text),
        );
        NotePlace {
            top: (line.row > 0 || scroll.offset.y > 0.).then(|| TopOfScreen {
                line: Spot::new(line, text),
                below_line: scroll.offset.y,
                right: scroll.offset.x,
                text: None,
            }),
            cursor: Spot::new(head, text),
            selected_from: (head != tail).then(|| Spot::new(tail, text)),
            selection_digest: self.selection_digest(head, tail, text, cx),
            marks: self.page_marks(cx).unwrap_or_default(),
        }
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

    /// Whether the page is where the note was opened, or at its very top.
    pub fn is_as_opened(&self, cx: &App) -> bool {
        let scroll = self.scroll_manager.shared_scroll_anchor(cx).scroll_anchor;
        let text = self.buffer.read(cx).snapshot(cx);
        self.scroll_manager.opened_at.is_some()
            || (scroll.anchor.to_point(&text) == Point::zero() && scroll.offset.y <= 0.)
    }

    /// Opens the note so many lines further down than it was left, as for words that wait for the
    /// reader there. That does not count as moving it either.
    pub fn open_further_down(&mut self, lines: f64, window: &mut Window, cx: &mut Context<Self>) {
        if self.scroll_manager.opened_at.is_none() {
            // Nothing holds a note that opens at its very top.
            let scroll = self
                .scroll_manager
                .native_anchor(&self.display_snapshot(cx), cx);
            self.scroll_manager.opened_at = Some(OpenedAt { scroll, text: None });
        }
        self.correct_opened_place(lines, window, cx);
        if let Some(opened_at) = &mut self.scroll_manager.opened_at {
            // The top line is what holds the place from now on.
            opened_at.text = None;
        }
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

    /// The line and words last left in the note, including work from another tab.
    pub fn evening_place(&self, cx: &App) -> (Option<Spot>, Option<String>) {
        let work = self.note_work(cx);
        (work.worked_on, work.words)
    }

    /// The words that were last left in the note, whether they are still to be read or were put
    /// away.
    pub fn last_left_words(&self, cx: &App) -> Option<LeftWords> {
        let work = self.note_work(cx);
        work.left_words().or(work.put_away)
    }

    pub fn note_work(&self, cx: &App) -> NoteWork {
        self.page_marks(cx).unwrap_or_default().work
    }

    pub fn take_opened_work(&mut self) -> Option<NoteWork> {
        let work = &mut self.place.opened.as_mut()?.work;
        (work.worked_on.is_some() || work.draft.is_some()).then(|| mem::take(work))
    }

    pub fn take_opened_sheet(&mut self) -> Option<SavedSheet> {
        self.place.opened.as_mut()?.sheet.take()
    }

    fn page_marks(&self, cx: &App) -> Option<PageMarks> {
        let known = self.place.known.as_ref().map(|place| &place.marks);
        let stored = self.path_of_marks(cx).and_then(|path| {
            let staged = store::staged_marks(&path, cx).cloned();
            staged.or_else(|| Some(store::place_of_note(&path, cx)?.marks))
        });
        match stored {
            Some(marks) if self.note_path(cx).is_some() => Some(marks),
            Some(PageMarks { work, .. }) => Some(PageMarks {
                work,
                sheet: known.and_then(|marks| marks.sheet.clone()),
            }),
            None => known.cloned(),
        }
    }

    pub fn set_evening_place(
        &mut self,
        worked_on: Option<Spot>,
        words: Option<String>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let mut before = self.note_work(cx);
        before.draft = None;
        before.put_words_away();
        self.set_note_work(
            NoteWork {
                worked_at: worked_on.as_ref().map(|_| SystemTime::now()),
                worked_on,
                words: words.filter(|words| !words.trim().is_empty()),
                put_away: before.put_away,
                draft: None,
            },
            window,
            cx,
        );
    }

    /// Replaces the work without a scroll debounce. Also used to undo a tentative Good Night.
    pub fn set_note_work(&mut self, work: NoteWork, window: &Window, cx: &mut Context<Self>) {
        self.place.save_soon.take();
        let first_text = self.first_text_on_screen(window, cx);
        let mut place = self.current_place(first_text, cx);
        place.marks.work = work;
        if self.keeps_place(cx)
            && let Some(path) = self.path_of_marks(cx)
        {
            store::stage_marks(path, place.marks.clone(), cx);
        }
        self.place.known = Some(place);
        self.place.has_moved = false;
        if self.keeps_place(cx) {
            self.write_place(cx);
        }
    }

    /// Words that are being written, or `None` once they are said or given up. They are written
    /// down with the place, also when the note, its window or the app closes.
    pub fn set_evening_draft(
        &mut self,
        draft: Option<LeftWords>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut marks = self.page_marks(cx).unwrap_or_default();
        if !self.keeps_place(cx) || marks.work.draft == draft {
            return;
        }
        marks.work.draft = draft;
        if let Some(path) = self.path_of_marks(cx) {
            store::stage_marks(path, marks, cx);
        } else {
            let mut place = self.current_place(None, cx);
            place.marks = marks;
            self.place.known = Some(place);
        }
        self.place_changed(window, cx);
    }

    /// Takes the words off the page. They can be had back from [`NoteWork::put_away`].
    pub fn put_evening_words_away(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let mut work = self.note_work(cx);
        let words = work.words.clone()?;
        work.put_words_away();
        self.set_note_work(work, window, cx);
        Some(words)
    }

    pub fn remember_sheet(
        &mut self,
        sheet: Option<SavedSheet>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self.keeps_place(cx) {
            return;
        }
        let first_text = self.first_text_on_screen(window, cx);
        let mut place = self.current_place(first_text, cx);
        place.marks.sheet = sheet;
        self.place.known = Some(place);
        self.place.has_moved = false;
        self.place.save_soon.take();
        self.write_place(cx);
    }

    pub(crate) fn typed_in_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.keeps_place(cx) {
            return;
        }
        let Some(path) = self.note_path(cx) else {
            self.put_evening_words_away(window, cx);
            return;
        };
        let is_markdown = self
            .buffer
            .read(cx)
            .as_singleton()
            .and_then(|buffer| buffer.read(cx).language())
            .is_some_and(|language| language.name().as_ref() == "Markdown")
            || suzuri_kept::is_markdown(std::path::Path::new(&path));
        if !is_markdown {
            return;
        }
        let map = self.display_snapshot(cx);
        let cursor = self.selections.newest::<Point>(&map).head();
        let mut marks = self.page_marks(cx).unwrap_or_default();
        marks.work.put_words_away();
        marks.work.worked_on = Some(Spot::new(cursor, map.buffer_snapshot()));
        marks.work.worked_at = Some(SystemTime::now());
        store::stage_marks(path, marks, cx);
        self.place.save_soon.take();
        self.place_changed(window, cx);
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
        if !self.keeps_place(cx) {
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
            self.path_of_marks(cx)
                .and_then(|path| store::flush_place_of_note(path, cx))
        };
        let place = self.place.known.as_ref()?;
        // A start with an empty tab brings no tab back. The note keeps its place all the same.
        let write_tab = (WorkspaceSettings::get(None, cx).restore_on_startup
            != RestoreOnStartupBehavior::EmptyTab)
            .then(|| store::write_place_of_tab(item_id, workspace_id, place, cx));
        Some(async move {
            if let Some(write_note) = write_note {
                write_note.await;
            }
            futures::future::OptionFuture::from(write_tab)
                .await
                .unwrap_or(Ok(()))
        })
    }

    fn write_place_of_note(&self, cx: &mut App) -> Task<()> {
        let Some((path, place)) = self.path_of_marks(cx).zip(self.place.known.as_ref()) else {
            return Task::ready(());
        };
        let is_wanted = self.note_path(cx).is_some() || store::staged_marks(&path, cx).is_some();
        if !is_wanted {
            return Task::ready(());
        }
        store::write_place_of_note(path, place.clone(), cx)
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
        // What is seen of an emptied file is no place in the note.
        if let Some(emptied) = &self.place.emptied {
            return NotePlace {
                marks: self.page_marks(cx).unwrap_or_default(),
                ..emptied.clone()
            };
        }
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
                let line = map.text_at_top(top_row);
                Some(TopOfScreen {
                    line: Spot::new(line, text),
                    below_line: scrolled - line.to_display_point(&map).row().as_f64(),
                    right: self.scroll_manager.native_anchor(&map, cx).offset.x,
                    text: first_text
                        .map(|(anchor, lines)| (Spot::new(anchor.to_point(text), text), lines)),
                })
            }
        };
        let marks = self.page_marks(cx).unwrap_or_default();
        // By its anchors: resolved for the display, a cursor alone in a widget is a selection of all
        // that the widget stands for, and would come back as one.
        let selection = self.selections.newest_anchor();
        let (head, tail) = (
            selection.head().to_point(text),
            selection.tail().to_point(text),
        );
        if let Some(cursor) = self.cursor_for_page(head, scrolled, &map) {
            return NotePlace {
                top,
                cursor: Spot::new(cursor, text),
                selected_from: None,
                selection_digest: None,
                marks,
            };
        }
        NotePlace {
            top,
            cursor: Spot::new(head, text),
            selected_from: (head != tail).then(|| Spot::new(tail, text)),
            selection_digest: self.selection_digest(head, tail, text, cx),
            marks,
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
