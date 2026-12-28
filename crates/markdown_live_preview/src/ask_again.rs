//! Asks a question about a line of a note again a week after it was written.
//!
//! The question shows in the strip at the top of the text. Going to its line
//! lays the sheet below it, so that the answer has to be uncovered.

mod persistence;

use std::{
    any::TypeId,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result};
use db::sqlez::connection::Connection;
use editor::{DisplayPoint, Editor, EditorEvent, actions::SelectAll};
use futures::{FutureExt as _, future::Shared};
use gpui::{
    App, Bounds, Context, DismissEvent, DispatchPhase, Entity, EventEmitter, FocusHandle,
    Focusable, Subscription, Task, WeakEntity, Window, actions, anchored, point, size,
};
use language::LocalFile;
use multi_buffer::{Anchor, MultiBufferRow, MultiBufferSnapshot, ToPoint as _};
use suzuri_kept::{KeptVersions, NoteHome};
use text::Point;
use ui::prelude::*;
use util::ResultExt as _;
use workspace::{DismissDecision, Item as _, ModalView, notifications::NotifyResultExt as _};
use zed_actions::editor::MoveUp;

use crate::{
    LivePreviewAddon, ToggleSheet,
    cells::{active_cell_editor, fill_field},
    field_source::OpenField,
    let_go::PageClick as _,
    question_strip::{self, Strip, show_asked_again},
    reading,
    sheet::{self, Sheet},
};
use persistence::{SuzuriAskedLinesDb, asked_lines, put};

actions!(
    markdown,
    [
        /// Writes down a question about the current line, to be asked when the note is opened a week or more later. On a line that has one, edits it, and clearing the text deletes it.
        AskMeLater
    ]
);

pub(crate) const WAIT_SECONDS: i64 = 7 * 24 * 60 * 60;
/// The end of the year 9999. An older version asks everything that is due, also without a question.
const NEVER: i64 = 253_402_300_799;
/// Unsaved words are written down when the typing stops for so long, and while it goes on after
/// so long.
const PAUSE: Duration = Duration::from_millis(400);
const AT_THE_LATEST: Duration = Duration::from_secs(2);

/// What there is about a line of a note.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct AskedLine {
    /// `None` until it is written down.
    pub id: Option<i64>,
    /// `None` as long as nobody could tell whose it is.
    pub home: Option<String>,
    /// Empty as long as there are only unsaved words.
    pub question: String,
    /// What was typed and neither saved nor given up.
    pub unsaved: Option<String>,
    pub mark: LineMark,
    /// In seconds since the start of 1970.
    pub due_at: i64,
}

#[derive(Default)]
pub(crate) struct AskAgain {
    /// Each editor asks at most once.
    looked_up: bool,
    /// The reader has gone from the question in the strip to its line, and is
    /// thinking of the answer.
    pub(crate) is_answering: bool,
    kept: Option<Kept>,
}

// --- Finding a line again ---

struct Place<'a> {
    row: u32,
    line: &'a str,
    before: &'a str,
    heading: &'a str,
}

/// Every line that is not blank.
fn places(text: &str) -> impl Iterator<Item = Place<'_>> {
    let mut before = "";
    let mut heading = "";
    text.split('\n').zip(0..).filter_map(move |(line, row)| {
        let line = line.trim();
        if line.is_empty() {
            return None;
        }
        let place = Place {
            row,
            line,
            before,
            heading,
        };
        before = line;
        if question_strip::heading(line).is_some() {
            heading = line;
        }
        Some(place)
    })
}

/// The row a question's line is on now, or `None` when it is gone or could be
/// any of several.
pub(crate) fn find_line(text: &str, asked: &LineMark) -> Option<u32> {
    let (before, heading) = (&asked.before, &asked.heading);
    let (row, same_heading) = find_place(text, asked)?;
    // A copy in another exercise is weaker evidence than an edit in
    // place under the original heading and after the original line.
    if !same_heading
        && !heading.is_empty()
        && row != asked.row
        && let Some(edited) = edited_line(text, asked)
        && places(text)
            .find(|place| place.row == edited)
            .is_some_and(|place| place.before == before)
    {
        return None;
    }
    Some(row)
}

/// The row and whether it is still under the same heading.
fn find_place(text: &str, sought: &LineMark) -> Option<(u32, bool)> {
    let mut found: Vec<Place> = places(text)
        .filter(|place| place.line == sought.line)
        .collect();
    let same_before = |place: &Place| place.before == sought.before;
    if found.iter().any(same_before) {
        found.retain(same_before);
    }
    let same_heading = |place: &Place| place.heading == sought.heading;
    if found.iter().any(same_heading) {
        found.retain(same_heading);
    }
    let distance = |place: &Place| place.row.abs_diff(sought.row);
    let shortest = found.iter().map(distance).min()?;
    let mut nearest = found.iter().filter(|place| distance(place) == shortest);
    let place = nearest.next()?;
    nearest
        .next()
        .is_none()
        .then_some((place.row, same_heading(place)))
}

/// Where to ask a question: on the row its line is on, or on the nearest one that is still there
/// when that was edited or has gone. Says whether it is another one. `None` for an empty note.
pub(crate) fn place_of(text: &str, asked: &LineMark) -> Option<(u32, bool)> {
    if let Some(row) = find_line(text, asked) {
        return Some((row, false));
    }
    if let Some(row) = edited_line(text, asked) {
        return Some((row, true));
    }
    let nearest = places(text).min_by_key(|place| {
        (
            place.heading != asked.heading,
            place.before != asked.before,
            place.row.abs_diff(asked.row),
        )
    });
    Some((nearest?.row, true))
}

/// The line under the same heading that still has most of the words, once none reads the same.
fn edited_line(text: &str, asked: &LineMark) -> Option<u32> {
    places(text)
        .filter(|place| place.heading == asked.heading && has_most_words(place.line, &asked.line))
        .min_by_key(|place| (place.before != asked.before, place.row.abs_diff(asked.row)))
        .map(|place| place.row)
}

fn has_most_words(line: &str, sought: &str) -> bool {
    // The bars of a table and the signs of a list say nothing about a line.
    let words = |line: &str| {
        let words = line.split_whitespace();
        let words = words.filter(|word| word.contains(char::is_alphanumeric));
        words.map(str::to_string).collect::<Vec<_>>()
    };
    let (mut left, sought) = (words(line), words(sought));
    let longest = left.len().max(sought.len());
    let mut same = 0;
    for word in &sought {
        if let Some(at) = left.iter().position(|other| other == word) {
            left.swap_remove(at);
            same += 1;
        }
    }
    same > 0 && same * 2 >= longest
}

/// A line of a note, to be found again after the note has changed around it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LineMark {
    /// The line without the space around it, as `before` and `heading` are.
    pub line: String,
    /// The line above it that is not blank, or nothing.
    pub before: String,
    /// The heading it is under, or nothing.
    pub heading: String,
    pub row: u32,
}

impl LineMark {
    /// `None` for a blank line.
    pub fn at(text: &str, row: u32) -> Option<Self> {
        let place = places(text).find(|place| place.row == row)?;
        Some(Self {
            line: place.line.to_string(),
            before: place.before.to_string(),
            heading: place.heading.to_string(),
            row,
        })
    }

    /// The row it is on now, or `None` when it is gone or could be any of several.
    pub fn find(&self, text: &str) -> Option<u32> {
        find_place(text, self).map(|(row, _)| row)
    }
}

// --- A note and its questions ---

/// Said behind a question whose line no longer reads as it did.
const HAS_CHANGED: &str = "(The text here has changed.)";

/// A question to ask now, and the line it is asked at, as that reads now.
struct Due {
    id: Option<i64>,
    question: String,
    line: Anchor,
    line_text: String,
}

/// A note as it is now, to be compared with its questions in the background.
struct Note {
    database: SuzuriAskedLinesDb,
    /// Where an older version of the app looks for the questions.
    abs_path: String,
    home: Task<Result<Option<NoteHome>>>,
    snapshot: MultiBufferSnapshot,
}

impl Note {
    fn new(editor: &Editor, cx: &App) -> Option<Self> {
        let buffer = editor.buffer().read(cx).as_singleton()?;
        let read = buffer.read(cx).file_read(cx)?;
        Some(Self {
            database: SuzuriAskedLinesDb::try_global(cx)?,
            // A lossy copy of a path that is not UTF-8 would name another file.
            abs_path: local_file(editor, cx)?.abs_path(cx).to_str()?.to_string(),
            home: KeptVersions::home_of(buffer.entity_id(), read, cx),
            snapshot: editor.buffer().read(cx).snapshot(cx),
        })
    }

    /// What there is about the lines of the note, and its text. It is read in turn with what is
    /// written, so that a box finds what the one before it left.
    async fn read(self) -> Result<(Vec<AskedLine>, String)> {
        let (text, abs_path) = (self.snapshot.text(), self.abs_path);
        let home = self.home.await.log_err().flatten();
        let read = move |database: &Connection| {
            let asked = asked_lines(database, home.as_ref(), None, &abs_path, &text)?;
            Ok((asked, text))
        };
        self.database.write(read).await
    }

    /// The question that has been due the longest, with its line. It comes back with the day that
    /// was named when it was written, and not at the hour.
    async fn due(self, now: i64) -> Result<Option<Due>> {
        let snapshot = self.snapshot.clone();
        let (mut asked, text) = self.read().await?;
        asked.retain(|asked| !asked.question.is_empty() && day(asked.due_at) <= day(now));
        Ok(asked.into_iter().find_map(|asked| {
            let (row, has_changed) = place_of(&text, &asked.mark)?;
            let line_text = text.split('\n').nth(row as usize)?.trim().to_string();
            let question = if has_changed {
                format!("{} {HAS_CHANGED}", asked.question)
            } else {
                asked.question
            };
            Some(Due {
                id: asked.id,
                question,
                line: snapshot.anchor_after(Point::new(row, 0)),
                line_text,
            })
        }))
    }

    /// The row about a line, or else `own`, and a row with unsaved words of which the line is gone.
    async fn find(self, own: AskedLine, line: Anchor) -> Result<(AskedLine, Option<AskedLine>)> {
        let row = line.to_point(&self.snapshot).row;
        let (mut asked, text) = self.read().await?;
        if let Some(own) = about(&asked, &text, row) {
            return Ok((own.clone(), None));
        }
        asked.retain(|asked| asked.unsaved.is_some() && row_now(&text, &asked.mark).is_none());
        Ok((own, asked.into_iter().next()))
    }

    /// Puts the words of a box into its row. With a time they are the question, and no words delete
    /// it. Otherwise they stay unsaved. `own` has the unsaved words that the box has read or written
    /// itself: those of another window are not its own to take away.
    async fn write(
        self,
        own: AskedLine,
        line: Anchor,
        words: String,
        due_at: Option<i64>,
    ) -> Result<AskedLine> {
        let text = self.snapshot.text();
        let row = line.to_point(&self.snapshot).row;
        // Another program can have taken the line away while the box was open.
        let now = LineMark::at(&text, row)
            .filter(|now| now.line == own.mark.line || has_most_words(&now.line, &own.mark.line));
        anyhow::ensure!(
            now.is_some() || due_at.is_none() || words.is_empty(),
            "The line for this question is gone."
        );
        // Words are also safe while the record of the names cannot be read. They get a home later.
        let home = self.home.await.transpose();
        let home = home.context("It is not clear yet whose note this is.")?;
        let (home, abs_path) = (home.log_err(), self.abs_path);
        // Two windows with the same box meet in one row, as nothing comes in between.
        let write = move |database: &Connection| {
            let asked = asked_lines(database, home.as_ref(), own.id, &abs_path, &text)?;
            let row = asked.iter().find(|asked| asked.id == own.id);
            let row = row.or_else(|| about(&asked, &text, now.as_ref()?.row));
            let mut asked = row.cloned().unwrap_or_default();
            asked.home = asked.home.or(home.map(|home| home.folder));
            if asked.unsaved == own.unsaved {
                asked.unsaved = None;
            }
            let mut unsaved = None;
            if due_at.is_some() {
                asked.question = words;
            } else if !words.is_empty() && words != asked.question {
                unsaved = Some(words);
                asked.unsaved = unsaved.clone();
            }
            if due_at.is_some() || asked.question.is_empty() {
                asked.mark = now.unwrap_or(own.mark);
                let due_at = due_at.filter(|_| !asked.question.is_empty());
                asked.due_at = due_at.unwrap_or(NEVER);
            }
            asked.id = put(database, &abs_path, &asked)?;
            Ok(AskedLine { unsaved, ..asked })
        };
        self.database.write(write).await
    }
}

/// The row a line is on now, also if it was edited.
fn row_now(text: &str, asked: &LineMark) -> Option<u32> {
    find_line(text, asked).or_else(|| edited_line(text, asked))
}

/// What there is about the line on this row. One about the line as it is comes before one about
/// the line as it was.
fn about<'a>(asked: &'a [AskedLine], text: &str, row: u32) -> Option<&'a AskedLine> {
    let find = |row_of: fn(&str, &LineMark) -> Option<u32>| {
        let mut asked = asked.iter();
        asked.find(|asked| row_of(text, &asked.mark) == Some(row))
    };
    find(find_line).or_else(|| find(row_now))
}

/// `None` for a note that was never saved, or that is on another machine,
/// where its path can name a different file.
fn local_file<'a>(editor: &Editor, cx: &'a App) -> Option<&'a dyn LocalFile> {
    let buffer = editor.buffer().read(cx).as_singleton()?;
    buffer.read(cx).file()?.as_local()
}

#[cfg(test)]
pub(crate) struct TestClock(pub i64);

#[cfg(test)]
impl gpui::Global for TestClock {}

fn now(_cx: &App) -> i64 {
    #[cfg(test)]
    if let Some(clock) = _cx.try_global::<TestClock>() {
        return clock.0;
    }
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() as i64)
}

/// The day of a time, where the computer is.
fn day(time: i64) -> Option<chrono::NaiveDate> {
    let time = chrono::DateTime::from_timestamp(time, 0)?;
    Some(time.with_timezone(&chrono::Local).date_naive())
}

// --- Asking again ---

/// Call it when the note has changed, and when it has just opened.
pub(crate) fn refresh(editor: &mut Editor, cx: &mut Context<Editor>) {
    if let Some(Strip::AskedAgain {
        line, line_text, ..
    }) = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.question_strip.asked_again.as_ref())
        && !still_reads(*line, line_text, &editor.buffer().read(cx).snapshot(cx))
    {
        put_away(editor, cx);
    }
    // Turning the preview off took the sheet away, and the answer shows.
    let has_no_page = editor
        .addon::<LivePreviewAddon>()
        .is_some_and(|addon| addon.ask_again.is_answering && addon.markers.is_none());
    if has_no_page {
        put_away(editor, cx);
    }
    look_up(editor, cx);
}

/// Once its line is edited or deleted, a question would lead to some other
/// text, as if it were about that.
fn still_reads(line: Anchor, text: &str, snapshot: &MultiBufferSnapshot) -> bool {
    let row = line.to_point(snapshot).row;
    let end = Point::new(row, snapshot.line_len(MultiBufferRow(row)));
    let now = snapshot
        .text_for_range(Point::new(row, 0)..end)
        .collect::<String>();
    now.trim() == text
}

/// Asks what is due once the note is first drawn. The strip draws over the
/// page, so the note opens as it would without a question.
fn look_up(editor: &mut Editor, cx: &mut Context<Editor>) {
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    if addon.markers.is_none() || addon.callout.is_some() || addon.ask_again.looked_up {
        return;
    }
    addon.ask_again.looked_up = true;
    let Some(note) = Note::new(editor, cx) else {
        return;
    };
    let now = now(cx);
    let due = cx.background_spawn(note.due(now));
    cx.spawn(async move |editor, cx| {
        let Some(due) = due.await.log_err().flatten() else {
            return;
        };
        editor
            .update(cx, |editor, cx| {
                // The note can have been edited in the meantime.
                let snapshot = editor.buffer().read(cx).snapshot(cx);
                if !still_reads(due.line, &due.line_text, &snapshot) {
                    return;
                }
                let strip = Strip::AskedAgain {
                    question: due.question.into(),
                    line: due.line,
                    line_text: due.line_text.into(),
                };
                show_asked_again(editor, Some(strip), cx);
                if let Some(database) = SuzuriAskedLinesDb::try_global(cx) {
                    db::write_and_log(cx, move || async move {
                        database.postpone(now + WAIT_SECONDS, due.id).await
                    });
                }
            })
            // The note was closed in the meantime.
            .ok();
    })
    .detach();
}

/// The question in the strip, if one is being asked and can be seen.
fn showing(editor: &Editor) -> Option<Strip> {
    let addon = editor.addon::<LivePreviewAddon>()?;
    addon.markers.as_ref()?;
    addon.question_strip.asked_again.clone()
}

fn put_away(editor: &mut Editor, cx: &mut Context<Editor>) {
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.ask_again.is_answering = false;
    }
    show_asked_again(editor, None, cx);
}

/// Covers what follows the line of the question in the strip, which stays up
/// to be read while the answer is thought of.
pub(crate) fn cover_answer(
    editor: &mut Editor,
    line: Anchor,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.ask_again.is_answering = false;
    }
    sheet::lay_sheet(editor, line, window, cx);
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.ask_again.is_answering = true;
    }
}

/// Once some of the answer is uncovered, the question has been answered.
pub(crate) fn sheet_changed(editor: &mut Editor, cx: &mut Context<Editor>) {
    if editor
        .addon::<LivePreviewAddon>()
        .is_some_and(|addon| addon.ask_again.is_answering)
    {
        put_away(editor, cx);
    }
}

/// Whether the cursor is on the line in question with the answer right below.
/// The line can be wrapped onto several rows, with the cursor on the first, and
/// moving down should still uncover the answer.
pub(crate) fn is_above_answer(editor: &Editor, sheet: &Sheet, cx: &App) -> bool {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return false;
    };
    let Some(Strip::AskedAgain { line, .. }) = &addon.question_strip.asked_again else {
        return false;
    };
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let row = line.to_point(&snapshot).row;
    let cursor = editor.selections.newest_anchor().head();
    addon.ask_again.is_answering
        && cursor.to_point(&snapshot).row == row
        && sheet.from.to_point(&snapshot).row == row
}

/// Call it before [`sheet::register`], whose listeners for the same actions
/// have to come second.
pub(crate) fn register(editor: &mut Editor, cx: &mut Context<Editor>) -> Vec<Subscription> {
    let mut subscriptions = Vec::new();
    subscriptions.push(
        cx.subscribe(&cx.entity(), |editor, _, event: &EditorEvent, cx| {
            if matches!(
                event,
                EditorEvent::ScrollPositionChanged { .. } | EditorEvent::BufferEdited
            ) {
                clear_kept(editor, cx);
            }
        }),
    );

    // Like the sheet's, these are there only while they apply, so that the
    // Document menu greys out what would do nothing.
    let weak_editor = cx.weak_entity();
    subscriptions.push(editor.register_action_renderer(move |editor, window, cx| {
        if line_to_ask_about(editor, cx).is_some() {
            let weak_editor = weak_editor.clone();
            window.on_action(TypeId::of::<AskMeLater>(), move |_, phase, window, cx| {
                if phase == DispatchPhase::Bubble
                    && let Some(editor) = weak_editor.upgrade()
                {
                    if crate::keys::table(editor.read(cx)).is_none()
                        && reading::chosen_row(editor.read(cx)).is_none()
                    {
                        editor.update(cx, |editor, cx| reading::settle_cursor(editor, window, cx));
                    }
                    QuestionBox::open(editor, window, cx);
                }
            });
        }
        let has_sheet = editor
            .addon::<LivePreviewAddon>()
            .is_some_and(|addon| addon.sheet.is_some());
        // Nor while an exam has the page, which going to the question would move.
        let is_whole = !crate::page_layer::is_partly_off_page(editor);
        if !has_sheet
            && is_whole
            && crate::keys::table(editor).is_none()
            && showing(editor).is_some()
        {
            let weak_editor = weak_editor.clone();
            window.on_action(TypeId::of::<ToggleSheet>(), move |_, phase, window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                weak_editor
                    .update(cx, |editor, cx| match showing(editor) {
                        Some(strip) => question_strip::go_to(editor, &strip, window, cx),
                        None => cx.propagate(),
                    })
                    .log_err();
            });
        }
    }));

    let weak_editor = cx.weak_entity();
    subscriptions.push(
        editor.register_action::<editor::actions::Cancel>(move |_, window, cx| {
            let is_done = weak_editor
                .update(cx, |editor, cx| {
                    if showing(editor).is_none() {
                        return false;
                    }
                    // Escape is first of all for what the reader is in the
                    // middle of, as it is without a question.
                    if editor.dismiss_menus_and_popups(true, window, cx) {
                        cx.notify();
                        return true;
                    }
                    if reading::is_selecting(editor, cx) {
                        return false;
                    }
                    put_away(editor, cx);
                    // The same press lifts the sheet laid for the question.
                    editor
                        .addon::<LivePreviewAddon>()
                        .is_none_or(|addon| addon.sheet.is_none())
                })
                .unwrap_or(false);
            if !is_done {
                cx.propagate();
            }
        }),
    );

    subscriptions
}

// --- Writing a question ---

/// The start of the line `AskMeLater` is about, or `None` where it can do
/// nothing.
pub(crate) fn line_to_ask_about(editor: &Editor, cx: &App) -> Option<Anchor> {
    let addon = editor.addon::<LivePreviewAddon>()?;
    // The note's own cursor stays where it was while the reader types in one
    // of the note's properties, or in a cell of a table.
    let position = match &addon.open {
        Some(OpenField::Property(_)) => return None,
        Some(OpenField::Cell(cell)) => cell.cell_range.start,
        None => crate::keys::table(editor)
            .map(|(range, _)| range.start)
            .or_else(|| reading::chosen_row(editor).map(|row| row.range.start))
            .unwrap_or_else(|| editor.selections.newest_anchor().head()),
    };
    line_to_ask_about_at(editor, position, cx)
}

/// The start of the line that holds `position`, if there can be a question about it.
pub(crate) fn line_to_ask_about_at(editor: &Editor, position: Anchor, cx: &App) -> Option<Anchor> {
    editor.addon::<LivePreviewAddon>()?.markers.as_ref()?;
    local_file(editor, cx)?;
    SuzuriAskedLinesDb::try_global(cx)?;
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let row = position.to_point(&snapshot).row;
    (!snapshot.is_line_blank(MultiBufferRow(row)))
        .then(|| snapshot.anchor_after(Point::new(row, 0)))
}

/// Opens the box for a line that is drawn at `row`, wherever the cursor is.
pub(crate) fn ask_about(
    editor: Entity<Editor>,
    line: Anchor,
    row: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    QuestionBox::open_at(editor, line, row, None, window, cx);
}

#[derive(Clone, Copy)]
struct BoxPlace {
    row: Bounds<Pixels>,
    above: bool,
}

impl BoxPlace {
    /// Between the row and the box. A formula is drawn down to the edge of its row.
    const GAP: Pixels = px(8.);

    fn here(self) -> gpui::Anchored {
        let (row, field) = if self.above {
            (gpui::Anchor::TopLeft, gpui::Anchor::BottomLeft)
        } else {
            (gpui::Anchor::BottomLeft, gpui::Anchor::TopLeft)
        };
        let mut beside = self.row;
        beside.origin.y -= Self::GAP;
        beside.size.height += Self::GAP * 2.;
        anchored().attach(beside, row).anchor(field)
    }
}

/// Keep the gap until both the question and its reply have gone.
struct Room {
    /// The editor that draws the row, which in a callout is not that of the note.
    drawn_in: WeakEntity<Editor>,
    ours: (Anchor, f32),
    before: Option<(Anchor, f32)>,
    /// How far the note was scrolled before it was moved for this room, and since then.
    moved: Option<(gpui::Point<f64>, f64)>,
}

impl Room {
    fn open(
        note: &Entity<Editor>,
        below: Anchor,
        row: &mut Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let (drawn_in, below) = crate::page::drawn_in(note, below, cx);
        let height_of_line = |editor: &mut Editor, window: &Window, cx: &App| {
            let text = editor.style(cx).text.clone();
            text.line_height_in_pixels(window.rem_size())
        };
        let mut room = Self {
            drawn_in: drawn_in.downgrade(),
            ours: (below, 0.),
            before: None,
            moved: None,
        };
        let line = note.update(cx, |note, cx| height_of_line(note, window, cx));
        let height = line * 2. + window.rem_size();
        drawn_in.update(cx, |editor, cx| {
            room.ours.1 = height / height_of_line(editor, window, cx);
            room.before = editor.opening(cx);
            editor.set_opening(Some(room.ours), cx);
        });
        note.update(cx, |editor, cx| {
            let Some(page) = editor.drawn_text().map(|drawn| drawn.bounds()) else {
                return;
            };
            let overflow = row.bottom() + height - page.bottom();
            if overflow > px(0.) {
                let map = editor.display_snapshot(cx);
                let from = editor.scroll_position(cx);
                let was = map.visual_y_for_row(from.y);
                let mut scroll = from;
                scroll.y = map.row_after_visual_offset(scroll.y, f64::from(overflow / line));
                editor.set_scroll_position(scroll, window, cx);
                let to = editor.scroll_position(cx).y;
                room.moved = Some((from, to));
                row.origin.y -= line * (map.visual_y_for_row(to) - was) as f32;
            }
        });
        room
    }

    fn close(&self, note: &mut Editor, cx: &mut Context<Editor>) {
        let close = |editor: &mut Editor, cx: &mut Context<Editor>| {
            let opening = editor.opening(cx);
            if opening.is_some_and(|(anchor, _)| anchor == self.ours.0) {
                editor.set_opening(self.before, cx);
            }
        };
        if self.drawn_in.entity_id() == cx.entity_id() {
            close(note, cx);
        } else {
            self.drawn_in.update(cx, close).ok();
        }
    }

    /// The same when nothing was asked: the page is where it was before.
    fn undo(&self, note: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
        self.close(note, cx);
        if let Some((from, to)) = self.moved
            && note.scroll_position(cx).y == to
        {
            note.set_scroll_position(from, window, cx);
        }
    }
}

struct Kept {
    place: BoxPlace,
    room: Option<Room>,
    words: SharedString,
    _clear: Subscription,
    _timer: Task<()>,
}

fn clear_kept(editor: &mut Editor, cx: &mut Context<Editor>) {
    if let Some(kept) = editor
        .addon_mut::<LivePreviewAddon>()
        .and_then(|addon| addon.ask_again.kept.take())
    {
        if let Some(room) = kept.room {
            room.close(editor, cx);
        }
        cx.notify();
    }
}

impl AskAgain {
    pub(super) fn kept_words(&self) -> Option<SharedString> {
        Some(self.kept.as_ref()?.words.clone())
    }
}

fn kept_words(due_at: i64) -> SharedString {
    let Some(day) = chrono::DateTime::from_timestamp(due_at, 0) else {
        return "Kept.".into();
    };
    let day = day.with_timezone(&chrono::Local);
    format!("Kept. It comes back on {}.", day.format("%A, %-d %B")).into()
}

pub(crate) fn kept(editor: &Editor, cx: &App) -> Option<AnyElement> {
    let state = &editor.addon::<LivePreviewAddon>()?.ask_again;
    let kept = state.kept.as_ref()?;
    Some(
        kept.place
            .here()
            .child(
                div()
                    .debug_selector(|| "mdlp-question-kept".into())
                    .px_2()
                    .py_1()
                    .bg(cx.theme().colors().editor_background)
                    .text_sm()
                    .text_color(cx.theme().colors().text_muted)
                    .child(state.kept_words()?),
            )
            .into_any_element(),
    )
}

/// A modal rather than a part of the note's editor, where keys the box has no
/// use for, such as Tab, would go on to the note and change it.
pub(crate) struct QuestionBox {
    editor: Entity<Editor>,
    line: Anchor,
    place: BoxPlace,
    room: Option<Room>,
    pub(crate) input: Entity<Editor>,
    /// The line as it read when the box opened.
    mark: LineMark,
    /// Whether it is known what was there about the line.
    is_filled: bool,
    /// Unsaved words of which the line is gone, to be brought here.
    lost: Option<AskedLine>,
    brought: String,
    /// The row after the last write, and what went wrong with that. Each write waits for the one
    /// before.
    turn: Turn,
    /// What was read about the line when the box opened.
    loaded: Turn,
    /// The text of the field that needs no writing any more.
    written: String,
    /// Since when there are words that are not written down.
    typing: Option<(Instant, Task<()>)>,
    _watching: [Subscription; 2],
}

type Turn = Shared<Task<(AskedLine, Option<SharedString>)>>;

impl QuestionBox {
    fn open(editor: Entity<Editor>, window: &mut Window, cx: &mut App) {
        let Some(line) = line_to_ask_about(editor.read(cx), cx) else {
            return;
        };
        if let Some((range, _)) = crate::keys::table(editor.read(cx)) {
            let table = crate::page::Thing {
                range: range.clone(),
                kind: crate::page::ThingKind::Table,
            };
            if let Some(bounds) = crate::page::bounds_of(&editor, &table, cx) {
                Self::open_at(editor, line, bounds, Some(table.range.end), window, cx);
            }
            return;
        }
        let cell = active_cell_editor(editor.read(cx));
        if cell.is_none()
            && let Some(chosen) = reading::chosen_row(editor.read(cx))
        {
            // The chosen row can be in the middle of a formula. Leave all of it in view.
            let Some(mut row) = crate::page::evening_line_bounds(&editor, chosen, cx) else {
                return;
            };
            let mut below = chosen.range.start;
            if let Some(step) = crate::page::book_step(&editor, chosen, cx) {
                row = row.union(&step.bounds);
                below = step.formula;
            } else if chosen.kind == crate::page::ThingKind::Text {
                below = chosen.range.end;
            }
            Self::open_at(editor, line, row, Some(below), window, cx);
            return;
        }
        let has_cell = cell.is_some();
        // The row of a table cannot be parted from the next one.
        let mut below = (!has_cell).then(|| editor.read(cx).selections.newest_anchor().head());
        let mut row = cell
            .unwrap_or_else(|| editor.clone())
            .update(cx, |editor, cx| cursor_row_bounds(editor, window, cx));
        // Not in the middle of what the reader asks about.
        if let Some(at) = below
            && let Some((end, bottom)) = crate::page::end_of_paragraph(&editor, at, cx)
        {
            below = Some(end);
            row.size.height = row.size.height.max(bottom - row.top());
        }
        if has_cell
            && editor
                .update(cx, |editor, cx| {
                    crate::cells::leave_note_field(editor, window, cx)
                })
                .is_none()
        {
            return;
        }
        Self::open_at(editor, line, row, below, window, cx);
    }

    fn open_at(
        editor: Entity<Editor>,
        line: Anchor,
        mut row: Bounds<Pixels>,
        below: Option<Anchor>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(workspace) = editor.read(cx).workspace() else {
            return;
        };
        let Some(note) = Note::new(editor.read(cx), cx) else {
            return;
        };
        let asked = line.to_point(&note.snapshot).row;
        let Some(mark) = LineMark::at(&note.snapshot.text(), asked) else {
            return;
        };
        let own = AskedLine {
            mark: mark.clone(),
            ..Default::default()
        };
        editor.update(cx, clear_kept);
        let top = editor.read(cx).last_bounds().map_or(px(0.), Bounds::top);
        workspace.update(cx, |workspace, cx| {
            workspace.toggle_modal(window, cx, |window, cx| {
                let room = below.map(|below| Room::open(&editor, below, &mut row, window, cx));
                cx.on_release(|this: &mut Self, cx| {
                    this.keep(cx);
                    if let Some(room) = this.room.take() {
                        this.editor.update(cx, |editor, cx| room.close(editor, cx));
                    }
                })
                .detach();
                let input = cx.new(|cx| {
                    let mut input = Editor::single_line(window, cx);
                    input.set_placeholder_text("What should I ask you?", window, cx);
                    input
                });
                let quitting = cx.on_app_quit(|this, cx| {
                    this.keep(cx);
                    this.turn.clone().map(|_| ())
                });
                let _watching = [cx.subscribe(&input, Self::typed), quitting];
                let loaded = Self::load(note, own, line, window, cx);
                Self {
                    editor,
                    line,
                    mark,
                    place: BoxPlace {
                        row,
                        above: below.is_none() && row.top() - top >= row.size.height * 2.,
                    },
                    room,
                    input,
                    is_filled: false,
                    lost: None,
                    brought: String::new(),
                    turn: loaded.clone(),
                    loaded,
                    written: String::new(),
                    typing: None,
                    _watching,
                }
            })
        });
    }

    fn load(
        note: Note,
        own: AskedLine,
        line: Anchor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Turn {
        let found = note.find(own.clone(), line);
        let found = cx.background_spawn(async move { found.await.log_err() });
        let found = found.shared();
        let filling = found.clone();
        cx.spawn_in(window, async move |this, cx| {
            let Some((own, lost)) = filling.await else {
                return;
            };
            this.update_in(cx, |this, window, cx| {
                this.is_filled = true;
                this.lost = lost;
                let typed = this.input.read(cx).text(cx);
                if let Some(unsaved) = own.unsaved {
                    this.fill(&(unsaved.clone() + &typed), window, cx);
                    this.written = unsaved;
                } else if typed.is_empty() {
                    this.fill(&own.question, window, cx);
                    this.input
                        .update(cx, |input, cx| input.select_all(&SelectAll, window, cx));
                    this.written = own.question;
                }
                cx.notify();
            })
            // The box was closed in the meantime.
            .ok();
        })
        .detach();
        cx.background_spawn(async move { (found.await.map_or(own, |found| found.0), None) })
            .shared()
    }

    fn fill(&self, words: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| {
            fill_field(input, words, window, cx);
            input.move_to_end(&Default::default(), window, cx);
        });
    }

    fn typed(&mut self, _: Entity<Editor>, event: &EditorEvent, cx: &mut Context<Self>) {
        if !matches!(event, EditorEvent::BufferEdited) {
            return;
        }
        let now = cx.background_executor().now();
        let since = self.typing.as_ref().map_or(now, |(since, _)| *since);
        let wait = PAUSE.min((since + AT_THE_LATEST).saturating_duration_since(now));
        let keep = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |this, cx| this.keep(cx)).ok();
        });
        self.typing = Some((since, keep));
        cx.notify();
    }

    /// Writes down what stands in the field and is not saved, if that is not done yet.
    fn keep(&mut self, cx: &mut App) {
        self.typing = None;
        let words = self.input.read(cx).text(cx);
        let has_failed = self.turn.peek().is_some_and(|(_, error)| error.is_some());
        if words != self.written || has_failed {
            let is_blank = words.trim().is_empty();
            self.write(if is_blank { String::new() } else { words }, None, cx);
        }
    }

    fn write(&mut self, mut words: String, due_at: Option<i64>, cx: &mut App) {
        let note = Note::new(self.editor.read(cx), cx).context("The note has no file.");
        let (before, line) = (self.turn.clone(), self.line);
        self.written = self.input.read(cx).text(cx);
        // Words from before that the box does not show yet stay in front, as when it shows them.
        let unseen = (!self.is_filled).then(|| self.loaded.clone());
        let turn = cx.background_spawn(async move {
            let (own, _) = before.await;
            if let Some(unseen) = unseen {
                words.insert_str(0, &unseen.await.0.unsaved.unwrap_or_default());
            }
            let written = async { note?.write(own.clone(), line, words.clone(), due_at).await };
            match written.await {
                Ok(own) => (own, None),
                Err(error) => {
                    let what = match &*words {
                        "" => "The change".to_string(),
                        words => format!("“{words}”"),
                    };
                    let error = format!("{what} is not saved. {error}");
                    (own, Some(error.into()))
                }
            }
        });
        self.turn = turn.shared();
        let turn = self.turn.clone();
        // Also when the box has gone by then.
        let last = turn.clone();
        let quitting = cx.on_app_quit(move |_| last.clone().map(|_| ()));
        cx.spawn(async move |cx| {
            let (_, error) = turn.await;
            drop(quitting);
            if let Some(error) = error {
                cx.update(|cx| Err::<(), _>(error).notify_app_err(cx));
            }
        })
        .detach();
    }

    /// The words of a line that is gone, for the line of this box.
    fn take_lost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.input.read(cx).is_empty(cx) {
            return;
        }
        if let Some(lost) = self.lost.take() {
            self.keep(cx);
            self.brought = lost.unsaved.clone().unwrap_or_default();
            self.written = self.brought.clone();
            self.fill(&self.written, window, cx);
            let mark = self.mark.clone();
            self.turn = Task::ready((AskedLine { mark, ..lost }, None)).shared();
        }
    }

    fn confirm(&mut self, _: &menu::Confirm, window: &mut Window, cx: &mut Context<Self>) {
        let question = self.input.read(cx).text(cx).trim().to_string();
        // An empty box that has not been filled in yet was not cleared.
        if !self.is_filled && question.is_empty() {
            cx.emit(DismissEvent);
            return;
        }
        let due_at = now(cx) + WAIT_SECONDS;
        let words = (!question.is_empty()).then(|| kept_words(due_at));
        self.write(question, Some(due_at), cx);
        let turn = self.turn.clone();
        cx.spawn_in(window, async move |this, cx| {
            // The box stays, with the words in it, if they are not saved.
            if turn.await.1.is_some() {
                return;
            }
            this.update_in(cx, |this, window, cx| {
                let (line, place, room) = (this.line, this.place, this.room.take());
                this.editor.update(cx, |editor, cx| {
                    saved(editor, line, place, room, words, window, cx);
                });
                cx.emit(DismissEvent);
            })
            // It was closed in the meantime.
            .ok();
        })
        .detach();
    }

    fn cancel<A: gpui::Action>(&mut self, _: &A, window: &mut Window, cx: &mut Context<Self>) {
        // Words that were brought here stay until they are saved or cleared.
        let before = std::mem::take(&mut self.brought);
        self.fill(&before, window, cx);
        self.keep(cx);
        cx.emit(DismissEvent);
    }
}

/// Says in place of the box when the question comes back. Without `words` it was deleted.
fn saved(
    editor: &mut Editor,
    line: Anchor,
    place: BoxPlace,
    room: Option<Room>,
    words: Option<SharedString>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    // What the strip says about the line no longer stands.
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    if let Some(Strip::AskedAgain { line: shown, .. }) = showing(editor)
        && shown.to_point(&snapshot).row == line.to_point(&snapshot).row
    {
        put_away(editor, cx);
    }
    let Some(words) = words else {
        if let Some(room) = room {
            room.close(editor, cx);
        }
        return;
    };
    let id = window.window_handle();
    let weak = cx.weak_entity();
    let clear = cx.intercept_keystrokes(move |_, window, cx| {
        if window.window_handle() == id {
            weak.update(cx, clear_kept).ok();
        }
    });
    let timer = cx.spawn(async move |editor, cx| {
        cx.background_executor().timer(Duration::from_secs(4)).await;
        editor.update(cx, clear_kept).ok();
    });
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.ask_again.kept = Some(Kept {
            place,
            room,
            words,
            _clear: clear,
            _timer: timer,
        });
    }
    cx.notify();
}

/// The cursor's row, from where its text starts. It has no width.
fn cursor_row_bounds(
    editor: &mut Editor,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> Bounds<Pixels> {
    let line_height = editor
        .style(cx)
        .text
        .line_height_in_pixels(window.rem_size());
    // The cursor of a page is not drawn.
    if reading::is_reading(editor) {
        let head = editor.selections.newest_anchor().head();
        if let Some(x) = editor.window_x_of_lines()
            && let Some(y) = reading::screen_y(editor, head, window, cx)
        {
            return Bounds::new(point(x, y.start), size(px(0.), line_height));
        }
    }
    let cursor = editor.pixel_position_of_cursor(cx).unwrap_or_default();
    let snapshot = editor.snapshot(window, cx);
    let head = editor.selections.newest_display(&snapshot).head();
    let start = DisplayPoint::new(head.row(), 0);
    let mut x_of = |position| {
        editor
            .display_to_pixel_point(position, &snapshot, window, cx)
            .map_or(px(0.), |point| point.x)
    };
    let indent = x_of(head) - x_of(start);
    Bounds::new(
        point(cursor.x - indent, cursor.y - line_height / 2.),
        size(px(0.), line_height),
    )
}

impl EventEmitter<DismissEvent> for QuestionBox {}

impl ModalView for QuestionBox {
    fn on_before_dismiss(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DismissDecision {
        self.keep(cx);
        if let Some(room) = self.room.take() {
            self.editor
                .update(cx, |editor, cx| room.undo(editor, window, cx));
        }
        DismissDecision::Dismiss(true)
    }
}

impl Focusable for QuestionBox {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for QuestionBox {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lost = self.lost.as_ref();
        let lost = lost.filter(|_| self.input.read(cx).is_empty(cx));
        let lost = lost.and_then(|lost| {
            let words = lost.unsaved.as_ref()?;
            Some(format!(
                "↑ brings back “{words}”, about “{}”.",
                lost.mark.line
            ))
        });
        self.place.here().child(
            div()
                .debug_selector(|| "mdlp-question-box".into())
                .key_context("StudyDraft")
                .occlude()
                .on_action(cx.listener(Self::confirm))
                // Catch the input's Escape before the search bar puts the draft aside.
                .on_action(cx.listener(Self::cancel::<menu::Cancel>))
                .on_action(cx.listener(Self::cancel::<editor::actions::Cancel>))
                .on_action(cx.listener(|this, _: &MoveUp, window, cx| this.take_lost(window, cx)))
                .w(rems(28.))
                .px_2()
                .py_1()
                .elevation_2(cx)
                .child(self.input.clone())
                .children(lost.map(|lost| {
                    div()
                        .id("mdlp-question-lost")
                        .debug_selector(|| "mdlp-question-lost".into())
                        .text_sm()
                        .text_color(cx.theme().colors().text_muted)
                        .truncate()
                        .child(lost)
                        .on_page_click(
                            cx.listener(|this, _, window, cx| this.take_lost(window, cx)),
                        )
                })),
        )
    }
}
