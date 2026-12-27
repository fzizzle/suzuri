//! One run: the steps on a note in a window, and what is asked after each.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{Arc, mpsc::Sender},
    time::{Duration, Instant},
};

use editor::Editor;
use gpui::{
    App, Bounds, Entity, Focusable as _, ForegroundExecutor, Keystroke, Modifiers, MouseButton,
    Pixels, Point, ScrollDelta, ScrollEvent, TestAppContext, TestDispatcher, UpdateGlobal as _,
    point, px,
};
use markdown_live_preview::{
    covered_from,
    reading::{ToggleReadingMode, is_reading},
};
use multi_buffer::ToOffset as _;
use project::{FakeFs, Fs as _};
use serde_json::json;
use settings::{RootUserSettings as _, SettingsStore};
use util::test::TempTree;

use super::{Find, Kind, Run, Said, Step, Tally, known, notes};
use crate::tests::{desk::Desk, every_key};

pub(super) fn play(run: &Run, said: Sender<Said>) {
    let dispatcher = TestDispatcher::new(run.seed);
    let scheduler = dispatcher.scheduler().clone();
    let mut cx = TestAppContext::build(dispatcher.clone(), None);
    let executor = ForegroundExecutor::new(Arc::new(dispatcher.clone()));
    executor.block_test(async {
        let mut world = World::open(run, &mut cx).await;
        let find = world.all(run, &said).await.err();
        let tally = std::mem::take(&mut world.tally);
        said.send(Said::Done(find, tally)).ok();
    });
    cx.run_until_parked();
    cx.update(|cx| {
        cx.background_executor().forbid_parking();
        cx.quit();
    });
    cx.run_until_parked();
    drop(cx);
    dispatcher.drain_tasks();
    scheduler.end_test();
}

/// Where the text of the page was drawn: the rows by the place in the note where they start.
#[derive(Debug)]
struct Drawn {
    bounds: Bounds<Pixels>,
    /// How far down the page is, in rows.
    scroll: f64,
    /// The last row of all that there is to draw. It changes when a widget changes its height.
    last_row: u32,
    rows: Vec<(usize, Point<Pixels>)>,
}

impl Drawn {
    /// What moved from this frame to the next.
    fn moved(&self, next: &Drawn) -> Option<String> {
        if self.bounds != next.bounds {
            return Some(format!(
                "the text area was at {:?}, then at {:?}",
                self.bounds, next.bounds
            ));
        }
        let mut shared = 0;
        for (offset, at) in &self.rows {
            let Some((_, then)) = next.rows.iter().find(|(other, _)| other == offset) else {
                continue;
            };
            shared += 1;
            if (at.x - then.x).abs() > px(0.5) || (at.y - then.y).abs() > px(0.5) {
                let why = if self.last_row == next.last_row {
                    "a move"
                } else {
                    GREW
                };
                return Some(format!(
                    "{why}: the row at {offset} was drawn at {at:?}, then at {then:?}; the page was {} \
                     rows of {} down, then {} of {}",
                    self.scroll, self.last_row, next.scroll, next.last_row
                ));
            }
        }
        (shared == 0 && !self.rows.is_empty() && !next.rows.is_empty())
            .then(|| "no row of one frame is in the next".into())
    }
}

struct World {
    desk: Desk,
    /// The folder on the disk from which the pictures are drawn. The note itself is not there.
    folder: PathBuf,
    _on_disk: TempTree,
    /// What has the keys right after opening, with the cursor in the text.
    plain_keys: BTreeSet<String>,
    tally: Tally,
}

/// What the app shows while it waits for an answer about the two sides of a note.
const QUESTIONS: [&str; 3] = [
    "suzuri-double-stroke",
    "suzuri-two-versions",
    "suzuri-not-being-saved",
];

/// How the message of a move starts when a widget changed its height between the two frames.
pub(super) const GREW: &str = "a widget changed its height";

/// How the message of a move starts when the note is being read.
pub(super) const READING: &str = "while reading, ";

const VSYNC: Duration = Duration::from_millis(16);
const PATIENCE: Duration = Duration::from_millis(1500);
const AFTER_FIVE: Duration = Duration::from_millis(3500);

impl World {
    async fn open(run: &Run, cx: &mut TestAppContext) -> Self {
        every_key::init(false, cx);
        cx.update(|cx| {
            SettingsStore::update_global(cx, |store, cx| {
                store.update_user_settings(cx, |settings| {
                    // The settings of tests say nothing of any language. The app's do: a note is
                    // wrapped, and saving changes none of its spaces.
                    let app = settings::default_settings();
                    let app = settings::SettingsContent::parse_json_with_comments(&app)
                        .expect("the app's settings");
                    settings.project.all_languages = app.project.all_languages;
                    settings.workspace.autosave = Some(settings::AutosaveSetting::AfterDelay {
                        milliseconds: settings::DelayMs(1000),
                    });
                });
            });
        });
        let on_disk = TempTree::new(json!({}));
        let folder = on_disk.path().canonicalize().expect("the folder");
        for (name, bytes) in notes::pictures() {
            std::fs::write(folder.join(name), bytes).expect("a picture");
        }
        let fs = FakeFs::new(cx.executor());
        fs.create_dir(&folder).await.expect("the folder");
        for (name, bytes) in notes::beside() {
            fs.insert_file(folder.join(name), bytes).await;
        }
        fs.insert_file(folder.join("note.md"), run.note.clone().into_bytes())
            .await;
        let mut desk = Desk::undrawn(fs, folder.to_str().expect("a path"), "note.md", cx).await;
        desk.pause(100);
        desk.workspace
            .update_in(&mut desk.cx, |workspace, window, cx| {
                let search_bar =
                    gpui::AppContext::new(cx, |cx| search::BufferSearchBar::new(None, window, cx));
                let toolbar = workspace.active_pane().read(cx).toolbar().clone();
                toolbar.update(cx, |toolbar, cx| toolbar.add_item(search_bar, window, cx));
            });
        desk.cx.update(|window, cx| {
            window.activate_window();
            cx.write_to_clipboard(gpui::ClipboardItem::new_string("pasted".into()));
        });
        desk.pause(300);
        desk.cx.executor().advance_clock(Duration::from_secs(5));
        desk.pause(300);
        let plain_keys = keys_of(&mut desk);
        Self {
            desk,
            folder,
            _on_disk: on_disk,
            plain_keys,
            tally: Tally::new(),
        }
    }

    fn count(&mut self, what: &'static str) {
        *self.tally.entry(what).or_default() += 1;
    }

    async fn all(&mut self, run: &Run, said: &Sender<Said>) -> Result<(), Find> {
        let written = self.text();
        // No field was opened and nothing else took the keys, so undo goes all the way back.
        let mut is_one_view = run.only_types;
        for (index, step) in run.steps.iter().enumerate() {
            said.send(Said::Step(index)).ok();
            eprintln!("seed {} step {index}: {step:?}", run.seed);
            self.count(step.name());
            let at = |kind, message: String| Find {
                kind,
                step: index,
                message,
            };
            self.back_to_the_note().await;
            self.act(*step).await.map_err(|(kind, why)| at(kind, why))?;
            let moved = self.stands_still().map_err(|(kind, why)| at(kind, why));
            self.go_on(run, moved)?;
            self.wait();
            let moved = self.stands_still().map_err(|(kind, why)| at(kind, why));
            self.go_on(run, moved)?;
            self.is_written()
                .await
                .map_err(|why| at(Kind::NotInFile, why))?;
            is_one_view &= self.is_note_focused();
        }
        if is_one_view {
            self.count("undone to the beginning");
            let end = run.steps.len();
            self.undo_all(&written).map_err(|message| Find {
                kind: Kind::Undo,
                step: end,
                message,
            })?;
        }
        Ok(())
    }

    /// A page that moved is as sound as before, so a run goes on past a move that is known.
    fn go_on(&mut self, run: &Run, asked: Result<(), Find>) -> Result<(), Find> {
        match asked {
            Err(find) if find.kind == Kind::Jump && run.goes_past_known => {
                match known::of(run, &find) {
                    Some(name) => {
                        eprintln!("seed {} step {}: known, {name}", run.seed, find.step);
                        self.count("a known move");
                        Ok(())
                    }
                    None => Err(find),
                }
            }
            other => other,
        }
    }

    fn text(&self) -> String {
        self.desk
            .editor
            .read_with(&self.desk.cx, |editor, cx| editor.text(cx))
    }

    fn is_note_focused(&mut self) -> bool {
        let editor = self.desk.editor.clone();
        self.desk
            .cx
            .update(|window, cx| editor.focus_handle(cx).is_focused(window))
    }

    /// The note's editor in the pane that has the keys, if the note is what it shows.
    fn shown(&mut self) -> Option<Entity<Editor>> {
        let note = self.folder.join("note.md");
        self.desk
            .workspace
            .read_with(&self.desk.cx, |workspace, cx| {
                let editor = workspace.active_item(cx)?.downcast::<Editor>()?;
                is_of(&editor, &note, cx).then_some(editor)
            })
    }

    /// Whether any column still has the note, so that nothing was closed for good.
    fn is_open(&mut self) -> bool {
        let note = self.folder.join("note.md");
        self.desk
            .workspace
            .read_with(&self.desk.cx, |workspace, cx| {
                workspace
                    .items_of_type::<Editor>(cx)
                    .any(|editor| is_of(&editor, &note, cx))
            })
    }

    async fn open_note(&mut self) {
        let note = self.folder.join("note.md");
        let opened = self
            .desk
            .workspace
            .update_in(&mut self.desk.cx, |workspace, window, cx| {
                workspace.open_abs_path(note, Default::default(), window, cx)
            })
            .await
            .expect("the note opens");
        self.desk.editor = opened.downcast::<Editor>().expect("an editor");
        self.desk.pause(200);
    }

    /// A click may have opened another note, and a key may have closed this one.
    async fn back_to_the_note(&mut self) {
        match self.shown() {
            Some(editor) => self.desk.editor = editor,
            None => {
                self.count("opened the note again");
                self.open_note().await;
            }
        }
        self.desk.frame();
    }

    /// Whatever the app asks is called off.
    fn answer(&mut self) {
        while let Some((question, _)) = self.desk.cx.pending_prompt() {
            eprintln!("called off: {question}");
            self.count("called off a prompt");
            self.desk.cx.simulate_prompt_answer("Cancel");
            self.desk.cx.run_until_parked();
        }
    }

    fn keystroke(&mut self, keystroke: Keystroke) {
        self.desk.cx.update(|window, cx| {
            window.dispatch_keystroke(keystroke, cx);
        });
    }

    fn types(&mut self, letter: char) {
        let mut keystroke = Keystroke::parse("a").expect("a key");
        keystroke.key = if letter == ' ' {
            "space".into()
        } else {
            letter.to_string()
        };
        keystroke.key_char = Some(letter.to_string());
        self.keystroke(keystroke);
    }

    /// A letter is typed. In plain text it stands there once, and nothing else changes.
    fn letter(&mut self, letter: char) -> Result<(), (Kind, String)> {
        let cursor = if letter.is_ascii_lowercase() {
            self.cursor_in_plain_text()
        } else {
            None
        };
        let before = cursor.map(|cursor| (cursor, self.text()));
        self.types(letter);
        self.desk.cx.run_until_parked();
        let Some((cursor, mut expected)) = before else {
            return Ok(());
        };
        self.count("letter looked for");
        expected.insert(cursor, letter);
        let text = self.text();
        if text == expected {
            return Ok(());
        }
        Err((
            Kind::Letter,
            format!("`{letter}` at {cursor}: {}", difference(&expected, &text)),
        ))
    }

    /// Where the cursor is, if it is a plain one in plain text, in sight, with nothing over the
    /// note and the keys in the note.
    fn cursor_in_plain_text(&mut self) -> Option<usize> {
        self.desk.frame();
        if !self.is_note_focused()
            || self.desk.cx.has_pending_prompt()
            || keys_of(&mut self.desk) != self.plain_keys
        {
            return None;
        }
        let has_modal = self
            .desk
            .workspace
            .update_in(&mut self.desk.cx, |workspace, window, cx| {
                workspace.has_active_modal(window, cx)
            });
        if has_modal {
            return None;
        }
        let cursor = self
            .desk
            .editor
            .update_in(&mut self.desk.cx, |editor, window, cx| {
                if editor.has_mouse_context_menu()
                    || editor.has_visible_completions_menu()
                    || editor.read_only(cx)
                    || covered_from(editor, cx).is_some()
                {
                    return None;
                }
                let selections = editor.selections.disjoint_anchors_arc();
                let [selection] = &selections[..] else {
                    return None;
                };
                let snapshot = editor.buffer().read(cx).snapshot(cx);
                let start = selection.start.to_offset(&snapshot).0;
                if start != selection.end.to_offset(&snapshot).0 {
                    return None;
                }
                let map = editor.display_snapshot(cx);
                let height = editor.window_y_of_text(selection.start, &map, window, cx)?;
                let drawn = editor.drawn_text()?;
                let bounds = drawn.bounds();
                (height.start >= bounds.top() && height.end <= bounds.bottom()).then_some(start)
            })?;
        is_plain(&self.text(), cursor).then_some(cursor)
    }

    async fn act(&mut self, step: Step) -> Result<(), (Kind, String)> {
        self.answer();
        match step {
            Step::Key(key) => self.desk.one_key(key),
            Step::Letter(letter) => self.letter(letter)?,
            Step::Click(x, y) => {
                if let Some(at) = self.in_text(x, y) {
                    self.desk.cx.simulate_click(at, Modifiers::default());
                }
            }
            Step::WindowClick(x, y) => {
                let at = point(px(1320. * x as f32 / 1000.), px(800. * y as f32 / 1000.));
                self.desk.cx.simulate_click(at, Modifiers::default());
            }
            Step::Drag(x, y, other_x, other_y) => {
                let ends = self.in_text(x, y).zip(self.in_text(other_x, other_y));
                if let Some((from, to)) = ends {
                    let left = MouseButton::Left;
                    let none = Modifiers::default();
                    self.desk.cx.simulate_mouse_down(from, left, none);
                    self.desk.cx.simulate_mouse_move(to, left, none);
                    self.desk.cx.simulate_mouse_up(to, left, none);
                }
            }
            Step::Scroll(lines) => {
                if let Some(position) = self.in_text(500, 500) {
                    self.desk.cx.simulate_event(ScrollEvent {
                        position,
                        delta: ScrollDelta::Lines(point(0., lines as f32)),
                        ..Default::default()
                    });
                }
            }
            Step::Save => self.desk.one_key("ctrl-s"),
            Step::Reopen(after_a_letter) => {
                if after_a_letter {
                    self.letter('q')?;
                }
                let written = self.text();
                self.desk.one_key("ctrl-w");
                self.desk.cx.run_until_parked();
                self.answer();
                self.wait();
                if !self.is_open() {
                    self.count("closed");
                    let file = self.file().await;
                    if file != written.replace("\r\n", "\n") {
                        let message = format!("closed: {}", difference(&written, &file));
                        return Err((Kind::NotInFile, message));
                    }
                }
                self.back_to_the_note().await;
            }
            Step::Outside(way, after_a_letter) => {
                if after_a_letter {
                    self.letter('q')?;
                }
                let path = self.folder.join("note.md");
                let text = self.desk.fs.load(&path).await.unwrap_or_default();
                let text = written_elsewhere(&text, way);
                self.desk
                    .fs
                    .write(&path, text.as_bytes())
                    .await
                    .expect("written elsewhere");
            }
            Step::Column(what) => {
                let columns = self
                    .desk
                    .workspace
                    .read_with(&self.desk.cx, |workspace, _| workspace.panes().len());
                if columns == 1 {
                    self.desk
                        .cx
                        .dispatch_action(workspace::SplitRight::default());
                } else if what == 0 {
                    self.desk.cx.dispatch_action(workspace::ActivateNextPane);
                } else {
                    self.desk.one_key("ctrl-w");
                }
            }
            Step::Undo => self.desk.one_key("ctrl-z"),
            Step::Cover => self.desk.one_key("f7"),
            Step::Reading => self.desk.cx.dispatch_action(ToggleReadingMode),
            Step::Exam => {
                if !self.is_reading() {
                    self.desk.cx.dispatch_action(ToggleReadingMode);
                    self.desk.frame();
                }
                self.desk.cx.dispatch_action(suzuri_clock::AnExam);
                self.desk.frame();
                self.desk.one_key("enter");
            }
            Step::Stand => {
                if !self.is_reading() {
                    self.desk.cx.dispatch_action(ToggleReadingMode);
                    self.desk.frame();
                }
                self.desk.one_key("f9");
            }
            Step::Line => self.desk.one_key("ctrl-p"),
            Step::Leave => {
                for _ in 0..3 {
                    self.desk.one_key("escape");
                    self.desk.frame();
                }
                if self.is_reading() {
                    self.desk.cx.dispatch_action(ToggleReadingMode);
                }
            }
        }
        Ok(())
    }

    /// Also when something else than the note has the keys.
    fn is_reading(&mut self) -> bool {
        self.desk
            .editor
            .read_with(&self.desk.cx, |editor, _| is_reading(editor))
    }

    fn in_text(&mut self, x: u16, y: u16) -> Option<Point<Pixels>> {
        let bounds = self.desk.editor.read_with(&self.desk.cx, |editor, _| {
            editor.drawn_text().map(|drawn| drawn.bounds())
        })?;
        Some(point(
            bounds.left() + bounds.size.width * (x as f32 / 1000.),
            bounds.top() + bounds.size.height * (y as f32 / 1000.),
        ))
    }

    /// Draws one frame and says where the text is.
    fn drawn(&mut self) -> Result<Option<Drawn>, (Kind, String)> {
        // Only the drawing is timed. What runs beside the window in the app, such as typesetting,
        // runs on this thread in a test and is done first.
        self.desk.cx.run_until_parked();
        let taken = self.desk.cx.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            let started = Instant::now();
            window.draw(cx).clear(cx);
            started.elapsed()
        });
        if super::number("ANY_NOTE_RUNS").is_some() && taken > Duration::from_secs(2) {
            return Err((Kind::Slow, format!("a frame took {taken:?}")));
        }
        let Some(editor) = self.shown() else {
            return Ok(None);
        };
        Ok(editor.read_with(&self.desk.cx, |editor, _| {
            let drawn = editor.drawn_text()?;
            let snapshot = drawn.snapshot();
            let mut rows = Vec::new();
            let mut row = drawn.visible_rows().start;
            while row < drawn.visible_rows().end {
                if let Some(bounds) = drawn.row_bounds(row) {
                    let at = editor::DisplayPoint::new(row, 0)
                        .to_offset(&snapshot.display_snapshot, editor::Bias::Left);
                    rows.push((at.0, bounds.origin));
                }
                row.0 += 1;
            }
            Some(Drawn {
                bounds: drawn.bounds(),
                scroll: drawn.snapshot().scroll_position().y,
                last_row: drawn.snapshot().max_point().row().0,
                rows,
            })
        }))
    }

    fn stands_still(&mut self) -> Result<(), (Kind, String)> {
        let first = self.drawn()?;
        let second = self.drawn()?;
        if let (Some(first), Some(second)) = (first, second) {
            self.count("two frames compared");
            if let Some(moved) = first.moved(&second) {
                let mode = if self.is_reading() { READING } else { "" };
                return Err((Kind::Jump, format!("{mode}{moved}")));
            }
        }
        Ok(())
    }

    /// Five seconds in which nobody does anything. The app draws for as long as it asks to, so
    /// that nothing of this step is still on its way at the next.
    fn wait(&mut self) {
        for time in [PATIENCE, AFTER_FIVE] {
            self.desk.cx.executor().advance_clock(time);
            self.desk.frame();
        }
        for _ in 0..40 {
            if self.desk.frame() == 0 {
                break;
            }
            self.desk.cx.executor().advance_clock(VSYNC);
        }
    }

    async fn file(&mut self) -> String {
        let path = self.folder.join("note.md");
        let file = self.desk.fs.load(&path).await.unwrap_or_default();
        file.replace("\r\n", "\n")
    }

    /// Without an open question, the file says what the page says.
    async fn is_written(&mut self) -> Result<(), String> {
        let Some(editor) = self.shown() else {
            return Ok(());
        };
        self.desk.editor = editor;
        for selector in QUESTIONS {
            if self.desk.cx.debug_bounds(selector).is_some() {
                eprintln!("asked: {selector}");
            }
        }
        let is_asked = QUESTIONS
            .iter()
            .any(|selector| self.desk.cx.debug_bounds(selector).is_some());
        if self.desk.cx.has_pending_prompt() || is_asked {
            self.count("a question was open");
            return Ok(());
        }
        self.count("file compared with page");
        let page = self.text().replace("\r\n", "\n");
        let file = self.file().await;
        if page == file {
            return Ok(());
        }
        let editor = self.desk.editor.clone();
        let state = editor.read_with(&self.desk.cx, |editor, cx| {
            let buffer = editor.buffer().read(cx).as_singleton().expect("one note");
            let buffer = buffer.read(cx);
            format!(
                "unsaved: {}, in conflict: {}",
                buffer.is_dirty(),
                buffer.has_conflict()
            )
        });
        Err(format!("{}; {state}", difference(&page, &file)))
    }

    fn undo_all(&mut self, written: &str) -> Result<(), String> {
        let mut still = 0;
        let mut text = self.text();
        for _ in 0..400 {
            self.desk.one_key("ctrl-z");
            self.desk.frame();
            let now = self.text();
            still = if now == text { still + 1 } else { 0 };
            text = now;
            if still == 3 {
                break;
            }
        }
        if text == written {
            Ok(())
        } else {
            Err(difference(written, &text))
        }
    }
}

/// Whether the editor shows the file at `path`.
fn is_of(editor: &Entity<Editor>, path: &Path, cx: &App) -> bool {
    let buffer = editor.read(cx).buffer().read(cx).as_singleton();
    buffer.is_some_and(|buffer| {
        let file = buffer.read(cx).file().and_then(|file| file.as_local());
        file.is_some_and(|file| file.abs_path(cx) == path)
    })
}

/// What has the keys, and in which ways it is used.
fn keys_of(desk: &mut Desk) -> BTreeSet<String> {
    desk.cx.update(|window, _| {
        window
            .context_stack()
            .iter()
            .flat_map(|context| {
                format!("{context:?}")
                    .split(' ')
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .collect()
    })
}

/// Text in which a letter can only stand where it is typed: no property, formula, code, table,
/// comment or tag. Headings, lists, quotes, boxes and links are text.
fn is_plain(text: &str, cursor: usize) -> bool {
    let (before, after) = text.split_at(cursor);
    if let Some(properties) = text.strip_prefix("---\n") {
        match properties.find("\n---") {
            Some(end) if cursor > end + 8 => {}
            _ => return false,
        }
    }
    let is_open = |mark: &str| before.matches(mark).count() % 2 == 1;
    if ["```", "~~~", "$$", "%%"].into_iter().any(is_open)
        || before.matches("<!--").count() != before.matches("-->").count()
    {
        return false;
    }
    let line_start = before.rfind('\n').map_or(0, |at| at + 1);
    let line_end = cursor + after.find('\n').unwrap_or(after.len());
    let line = &text[line_start..line_end];
    let block_start = text[..line_start].rfind("\n\n").map_or(0, |at| at + 2);
    let block_end = text[line_end..]
        .find("\n\n")
        .map_or(text.len(), |at| line_end + at);
    let block = &text[block_start.min(line_start)..block_end.max(line_end)];
    !block.contains(['|', '<'])
        && !block.contains("$$")
        && !block.contains("```")
        && !line.contains(['$', '`'])
        && line.trim_start() != "---"
}

/// What another program writes.
fn written_elsewhere(text: &str, way: u8) -> String {
    let mut lines = text.split_inclusive('\n').collect::<Vec<_>>();
    let middle = lines.len() / 2;
    match way {
        0 => format!("{text}\nAdded elsewhere.\n"),
        1 => format!("Written first elsewhere.\n\n{text}"),
        2 => {
            if lines.is_empty() {
                return "Written elsewhere.".into();
            }
            let changed = format!("changed {}", lines[middle]);
            lines[middle] = &changed;
            lines.concat()
        }
        3 => {
            if !lines.is_empty() {
                lines.remove(middle);
            }
            lines.concat()
        }
        4 => text.replace("\r\n", "\n").replace('\n', "\r\n"),
        _ => String::new(),
    }
}

/// Where two texts part, with a little of each.
fn difference(expected: &str, found: &str) -> String {
    let same = expected
        .char_indices()
        .zip(found.chars())
        .find(|((_, one), other)| one != other)
        .map_or(expected.len().min(found.len()), |((at, _), _)| at);
    let around = |text: &str| {
        let from = text.floor_char_boundary(same.saturating_sub(40));
        let to = text.floor_char_boundary((same + 60).min(text.len()));
        format!("{:?}", &text[from..to])
    };
    format!(
        "they part at {same} ({} and {} bytes): {} and {}",
        expected.len(),
        found.len(),
        around(expected),
        around(found)
    )
}
