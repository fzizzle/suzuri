//! One run: the steps on a note in a window, and what is asked after each.

mod input;
mod watched;

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{Arc, mpsc::Sender},
    time::{Duration, Instant},
};

use editor::{
    DrawnText, Editor,
    display_map::{Block, DisplayRow, DisplaySnapshot},
};
use gpui::{
    App, Bounds, Entity, EntityId, Focusable as _, ForegroundExecutor, Keystroke, Modifiers,
    MouseButton, MouseMoveEvent, Pixels, Point, ScrollDelta, ScrollEvent, TestAppContext,
    TestDispatcher, UpdateGlobal as _, point, px,
};
use markdown_live_preview::{
    LayerOwner, awaited, covered_from, has_page_layer, have_boxes_come_late,
    reading::{ToggleReadingMode, is_reading},
};
use multi_buffer::{
    Anchor, MultiBufferOffset, MultiBufferPoint, MultiBufferRow, ToOffset as _, ToPoint as _,
};
use project::{FakeFs, Fs as _};
use serde_json::json;
use settings::{RootUserSettings as _, SettingsStore};
use util::test::TempTree;
use workspace::Workspace;

use input::Frames;

use watched::{Watched, WentToMatch};

use super::{Find, Kind, Moved, Played, Run, STUCK, Said, Step, Tally, known, notes};
use crate::tests::{desk::Desk, every_key};

pub(super) fn play(run: &Run, said: Sender<Said>) {
    let dispatcher = TestDispatcher::new(run.seed);
    let scheduler = dispatcher.scheduler().clone();
    let mut cx = TestAppContext::build(dispatcher.clone(), None);
    // What a frame of the app waits a few milliseconds for is there in time.
    let ticks = usize::MAX..=usize::MAX;
    cx.background_executor.set_block_on_ticks(ticks);
    let executor = ForegroundExecutor::new(Arc::new(dispatcher.clone()));
    executor.block_test(async {
        let mut world = World::open(run, &mut cx).await;
        let find = world.all(run, &said).await.err();
        let played = Played {
            find,
            tally: std::mem::take(&mut world.tally),
            seen: std::mem::take(&mut world.watched.seen),
            text: world.text(),
        };
        said.send(Said::Done(played)).ok();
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
#[derive(Clone)]
struct Drawn {
    editor: EntityId,
    /// Can say of any text where it is in this frame.
    text: DrawnText,
    cursor: Anchor,
    is_reading: bool,
    /// Counts what was written in the text. With other text a page may well be another.
    edits: usize,
    /// The match that a search has taken the page to. It is found by a task, after the key.
    found: Option<usize>,
    bounds: Bounds<Pixels>,
    /// How far down the page is, in rows.
    scroll: f64,
    /// The last row of all that there is to draw. It changes when a widget changes its height.
    last_row: u32,
    rows: Vec<(usize, Point<Pixels>)>,
    widgets: Vec<Widget>,
    /// What was still on its way.
    awaits: Vec<&'static str>,
}

/// A widget of the note: where it starts, how many rows high it is and the lines it stands for.
#[derive(Clone, Debug, PartialEq)]
struct Widget {
    start: usize,
    height: u32,
    /// The rows it takes, as high as they are drawn. A height in rows is rounded.
    pixels: Pixels,
    lines: String,
}

fn widgets_of(drawn: &DrawnText, map: &DisplaySnapshot) -> Vec<Widget> {
    let text = map.buffer_snapshot();
    let end = DisplayRow(map.max_point().row().0 + 1);
    map.blocks_in_range(DisplayRow(0)..end)
        .filter_map(|(row, block)| {
            let Block::Custom(custom) = block else {
                return None;
            };
            let start = custom.start().to_offset(text).0;
            let last_row = custom.end().to_point(text).row;
            let line_end = MultiBufferPoint::new(last_row, text.line_len(MultiBufferRow(last_row)));
            let line_end = text.point_to_offset(line_end).max(MultiBufferOffset(start));
            let lines = text.text_for_range(MultiBufferOffset(start)..line_end);
            Some(Widget {
                start,
                height: block.height(),
                pixels: height_of(drawn, row, block.height()),
                lines: lines.collect(),
            })
        })
        .collect()
}

/// Of so many rows from this one on.
fn height_of(drawn: &DrawnText, row: DisplayRow, rows: u32) -> Pixels {
    let last = DisplayRow(row.0 + rows.saturating_sub(1));
    drawn.height_of_row(last).end - drawn.height_of_row(row).start
}

impl Widget {
    /// Whether the other one is it, as high as it is.
    fn is_as_high_as(&self, other: &Widget) -> bool {
        self.start == other.start
            && self.height == other.height
            && (self.pixels - other.pixels).abs() < px(0.5)
    }
}

/// How high the strip is that says that a note is not being saved.
const STRIP: Pixels = px(23.);

impl Drawn {
    /// Those that are in one frame only, or in both at another height.
    fn changed_widgets<'a>(&'a self, next: &'a Drawn) -> Vec<&'a Widget> {
        let is_in = |widget: &Widget, others: &[Widget]| {
            others.iter().any(|other| other.is_as_high_as(widget))
        };
        let gone = self.widgets.iter().filter(|it| !is_in(it, &next.widgets));
        let new = next.widgets.iter().filter(|it| !is_in(it, &self.widgets));
        let mut changed = gone.chain(new).collect::<Vec<_>>();
        changed.sort_by_key(|widget| widget.start);
        changed.dedup_by_key(|widget| widget.start);
        changed
    }

    /// How high these widgets are in this frame and in the next, in words.
    fn heights(&self, next: &Drawn, widgets: &[&Widget]) -> String {
        let height = |drawn: &Drawn, start| {
            let widget = drawn.widgets.iter().find(|widget| widget.start == start);
            widget.map_or("not there".into(), |widget| {
                format!("{} rows, {:?}", widget.height, widget.pixels)
            })
        };
        let heights = widgets.iter().map(|widget| {
            let line = widget.lines.lines().next().unwrap_or_default();
            let line = line.chars().take(60).collect::<String>();
            let (was, is) = (height(self, widget.start), height(next, widget.start));
            format!("{line:?} at {} ({was}, then {is})", widget.start)
        });
        heights.collect::<Vec<_>>().join("; ")
    }

    /// What moved from this frame to the next, in words and as it can be asked about. A text area
    /// that moved as a whole is told in words only, so that nothing holds it for known.
    fn moved(&self, next: &Drawn, was_reading: bool) -> Option<(String, Option<Moved>)> {
        if self.bounds != next.bounds {
            // After a save the strip at the foot can leave and reveal more lines. The rows show that
            // the page stood still. With none on the screen, as behind the stand, only the room of
            // that one strip may be new.
            let grown = next.bounds.size.height - self.bounds.size.height;
            let stood_still = if self.rows.is_empty() {
                grown <= STRIP + px(0.5) && (self.scroll - next.scroll).abs() < 0.001
            } else {
                next.rows.starts_with(&self.rows)
            };
            if self.bounds.origin == next.bounds.origin
                && self.bounds.size.width == next.bounds.size.width
                && grown > px(0.)
                && stood_still
            {
                return None;
            }
            let message = format!(
                "the text area was at {:?}, then at {:?}",
                self.bounds, next.bounds
            );
            return Some((message, None));
        }
        let mut shared = 0;
        let mut first = None;
        for (offset, at) in &self.rows {
            let Some((_, then)) = next.rows.iter().find(|(other, _)| other == offset) else {
                continue;
            };
            shared += 1;
            if (at.x - then.x).abs() > px(0.5) || (at.y - then.y).abs() > px(0.5) {
                first = Some((*offset, *at, *then));
                break;
            }
        }
        if first.is_none() && (shared > 0 || self.rows.is_empty() || next.rows.is_empty()) {
            return None;
        }
        let changed = self.changed_widgets(next);
        let moved = Moved {
            is_reading: self.is_reading,
            turned_reading: self.is_reading != was_reading,
            widgets: changed.iter().map(|widget| widget.lines.clone()).collect(),
            last_row: next.last_row,
            kept_rows: self.last_row == next.last_row,
            scrolled: (self.scroll - next.scroll).abs() > 0.001,
            down: first.map(|(_, at, then)| f32::from(then.y - at.y)),
        };
        let what = match first {
            Some((offset, at, then)) => {
                format!("the row at {offset} was drawn at {at:?}, then at {then:?}")
            }
            None => "no row of one frame is in the next".into(),
        };
        let message = format!(
            "{}{what}; the page was {} rows of {} down, then {} of {}; widgets that changed: [{}]",
            if moved.is_reading {
                "while reading, "
            } else {
                ""
            },
            self.scroll,
            self.last_row,
            next.scroll,
            next.last_row,
            self.heights(next, &changed)
        );
        Some((message, Some(moved)))
    }
}

struct World {
    desk: Desk,
    /// The folder on the disk from which the pictures are drawn. The note itself is not there.
    folder: PathBuf,
    _on_disk: TempTree,
    /// What has the keys right after opening, with the cursor in the text.
    plain_keys: BTreeSet<String>,
    frames: Frames,
    /// Each frame that followed an input of this step, with the one after it.
    pairs: Vec<(Drawn, Drawn)>,
    watched: Watched,
    tally: Tally,
}

/// What the app shows while it waits for an answer about the two sides of a note.
const QUESTIONS: [&str; 3] = [
    "suzuri-double-stroke",
    "suzuri-two-versions",
    "suzuri-not-being-saved",
];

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
        if run.parses_late {
            cx.update(have_boxes_come_late);
        }
        if run.watched.is_some() {
            // No note shows it, so it is always new. It is not there for a random run, where it
            // would be one more file to choose from.
            std::fs::write(folder.join("new.png"), notes::ROD).expect("a picture");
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
            frames: Frames::default(),
            pairs: Vec::new(),
            watched: Watched::default(),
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
                moved: None,
            };
            self.back_to_the_note(run.parses_late).await;
            self.watch(run, index);
            let was_reading = self.is_reading();
            self.act(*step).await.map_err(|(kind, why)| at(kind, why))?;
            self.count_what_opened(*step);
            self.stands_still(run, index, was_reading)?;
            self.wait();
            self.stands_still(run, index, was_reading)?;
            self.has_watched(run, index)?;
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
                moved: None,
            })?;
        }
        Ok(())
    }

    /// A page that moved is as sound as before, so a long run goes on past a move that is known.
    fn go_on(&mut self, run: &Run, find: Find) -> Result<(), Find> {
        if run.watched.is_some() && find.kind == Kind::Jump {
            self.watched.moved.push(find.message);
            return Ok(());
        }
        match known::excused(run, &find) {
            Some(name) if find.kind == Kind::Jump => {
                eprintln!("seed {} step {}: known, {name}", run.seed, find.step);
                self.count("a known move");
                Ok(())
            }
            _ => Err(find),
        }
    }

    /// A step can be taken and open nothing: a note without questions has no exam.
    fn count_what_opened(&mut self, step: Step) {
        let Some(editor) = self.shown() else {
            return;
        };
        let opened = match step {
            Step::Exam => editor
                .read_with(&self.desk.cx, |editor, _| {
                    suzuri_clock::is_under_way(editor)
                })
                .then_some("exam under way"),
            Step::Stand => editor
                .read_with(&self.desk.cx, |editor, _| {
                    has_page_layer(editor, LayerOwner::Stand)
                })
                .then_some("stand open"),
            Step::Line => self.has_modal().then_some("line open"),
            _ => None,
        };
        if let Some(opened) = opened {
            self.count(opened);
        }
    }

    fn has_modal(&mut self) -> bool {
        self.desk
            .workspace
            .update_in(&mut self.desk.cx, |workspace, window, cx| {
                workspace.has_active_modal(window, cx)
            })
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
        let workspace = self.desk.workspace.clone();
        self.desk.cx.update(|_, cx| shown(&workspace, &note, cx))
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
    async fn back_to_the_note(&mut self, parses_late: bool) {
        match self.shown() {
            Some(editor) => self.desk.editor = editor,
            None => {
                self.count("opened the note again");
                self.open_note().await;
            }
        }
        // How long a change waits for its parse goes by the real clock. A busy computer would make
        // another run of the same seed.
        self.desk.editor.update(&mut self.desk.cx, |editor, cx| {
            let buffer = editor.buffer().read(cx).as_singleton().expect("one note");
            buffer.update(cx, |buffer, _| {
                buffer.set_sync_parse_timeout((!parses_late).then_some(STUCK));
            });
        });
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
        if self.has_modal() {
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
            Step::Key(key) => self.press(key),
            Step::Letter(letter) => self.letter(letter)?,
            Step::Click(x, y) => {
                if let Some(at) = self.in_text(x, y) {
                    self.click(at);
                }
            }
            Step::WindowClick(x, y) => {
                self.click(point(
                    px(1320. * x as f32 / 1000.),
                    px(800. * y as f32 / 1000.),
                ));
            }
            Step::Drag(x, y, other_x, other_y) => {
                let ends = self.in_text(x, y).zip(self.in_text(other_x, other_y));
                if let Some((from, to)) = ends {
                    self.button(from, true);
                    self.mouse(MouseMoveEvent {
                        position: to,
                        modifiers: Modifiers::default(),
                        pressed_button: Some(MouseButton::Left),
                    });
                    self.button(to, false);
                }
            }
            Step::Scroll(lines) => {
                if let Some(position) = self.in_text(500, 500) {
                    self.mouse(ScrollEvent {
                        position,
                        delta: ScrollDelta::Lines(point(0., lines as f32)),
                        ..Default::default()
                    });
                }
            }
            Step::Save => self.press("ctrl-s"),
            Step::Reopen(after_a_letter) => {
                if after_a_letter {
                    self.letter('q')?;
                }
                let written = self.text();
                self.press("ctrl-w");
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
                let _arrival = self.follow_arrival();
                self.back_to_the_note(false).await;
                // While a note opens it is read bit by bit, and nobody has a place in it yet.
                self.frames.take();
            }
            Step::Outside(way, after_a_letter) => {
                if after_a_letter {
                    self.letter('q')?;
                }
                let path = self.folder.join("note.md");
                let text = self.desk.fs.load(&path).await.unwrap_or_default();
                let text = written_elsewhere(&text, way);
                let _arrival = self.follow_arrival();
                self.desk
                    .fs
                    .write(&path, text.as_bytes())
                    .await
                    .expect("written elsewhere");
                self.desk.cx.run_until_parked();
            }
            Step::Column(what) => {
                let _arrival = self.follow_arrival();
                let columns = self
                    .desk
                    .workspace
                    .read_with(&self.desk.cx, |workspace, _| workspace.panes().len());
                if columns == 1 {
                    self.action(workspace::SplitRight::default());
                } else if what == 0 {
                    self.action(workspace::ActivateNextPane);
                } else {
                    self.press("ctrl-w");
                }
            }
            Step::Undo => self.press("ctrl-z"),
            Step::Cover => self.press("f7"),
            Step::Reading => self.action(ToggleReadingMode),
            Step::Exam => {
                if !self.is_reading() {
                    self.action(ToggleReadingMode);
                    self.desk.frame();
                }
                self.action(suzuri_clock::AnExam);
                self.desk.frame();
                self.press("enter");
            }
            Step::Stand => {
                if !self.is_reading() {
                    self.action(ToggleReadingMode);
                    self.desk.frame();
                }
                self.press("f9");
            }
            Step::Line => self.press("ctrl-p"),
            Step::Leave => {
                for _ in 0..3 {
                    self.press("escape");
                    self.desk.frame();
                }
                if self.is_reading() {
                    self.action(ToggleReadingMode);
                }
            }
            Step::Place(name) => {
                let place = self.desk.cx.debug_bounds(name);
                let place = place.unwrap_or_else(|| panic!("{name} is not on the screen"));
                self.click(point(place.left() + px(14.), place.center().y));
            }
            Step::Narrower => self.make_narrower(),
            Step::Paste(text) => {
                self.desk
                    .cx
                    .write_to_clipboard(gpui::ClipboardItem::new_string(text.into()));
                self.press("ctrl-v");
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

    /// Draws one frame and says where the text is in it, before anything that it puts off.
    fn drawn(&mut self) -> Result<Option<Drawn>, (Kind, String)> {
        // Only the drawing is timed. What runs beside the window in the app, such as typesetting,
        // runs on this thread in a test and is done first.
        self.desk.cx.run_until_parked();
        let editor = self.shown();
        let (asked, taken, drawn) = self.desk.cx.update(|window, cx| {
            let asked = window.simulate_next_frame(cx);
            window.refresh();
            let started = Instant::now();
            window.draw(cx).clear(cx);
            let taken = started.elapsed();
            (
                asked,
                taken,
                editor.and_then(|editor| on_screen(&editor, cx)),
            )
        });
        self.watched.on_frame(asked, taken);
        if super::number("ANY_NOTE_RUNS").is_some() && taken > Duration::from_secs(2) {
            return Err((Kind::Slow, format!("a frame took {taken:?}")));
        }
        Ok(drawn)
    }

    /// What is on the screen. Nothing is drawn for it.
    fn now(&mut self) -> Option<Drawn> {
        let editor = self.shown()?;
        self.desk.cx.read(|cx| on_screen(&editor, cx))
    }

    /// Compares the first frame after each input, the one that a person sees first, with what
    /// followed it, and then two more frames, with nothing done between any of them.
    /// Each pair is asked about on its own, so that a known move hides no move after it.
    fn stands_still(&mut self, run: &Run, step: usize, was_reading: bool) -> Result<(), Find> {
        // What is still on its way, such as what another program wrote, is let arrive first.
        self.desk.cx.run_until_parked();
        self.keep_frames();
        for (first, then) in std::mem::take(&mut self.pairs) {
            self.compare("first frame compared", first, &then, run, step, was_reading)?;
        }
        let mut earlier = self.now();
        for _ in 0..2 {
            let later = self.drawn().map_err(|(kind, message)| Find {
                kind,
                step,
                message,
                moved: None,
            })?;
            if let (Some(earlier), Some(later)) = (earlier, &later) {
                self.compare(
                    "two frames compared",
                    earlier,
                    later,
                    run,
                    step,
                    was_reading,
                )?;
            }
            self.watched.keep(later.as_ref());
            earlier = later;
        }
        Ok(())
    }

    fn compare(
        &mut self,
        counted: &'static str,
        earlier: Drawn,
        later: &Drawn,
        run: &Run,
        step: usize,
        was_reading: bool,
    ) -> Result<(), Find> {
        self.count(counted);
        let Some((message, moved)) = earlier.moved(later, was_reading) else {
            return Ok(());
        };
        if let Some(room) = self.room_around_match()
            && let Some(went) = earlier.went_to_match(later, room)
        {
            self.count(match went {
                WentToMatch::AsFarAsNeeded => "went to the match of a search",
                WentToMatch::LessFar => "went less far to the match of a search",
            });
            return Ok(());
        }
        let find = Find {
            kind: Kind::Jump,
            step,
            message,
            moved,
        };
        self.go_on(run, find)
    }

    /// How much the editor keeps free above and below a match, if a search has the keys.
    fn room_around_match(&mut self) -> Option<Pixels> {
        let editor = self.shown()?;
        let is_search = keys_of(&mut self.desk).contains("BufferSearchBar");
        is_search.then(|| {
            self.desk.cx.update(|window, cx| {
                editor.update(cx, |editor, cx| {
                    let text = &editor.style(cx).text;
                    let line_height = text.line_height_in_pixels(window.rem_size());
                    line_height * editor.vertical_scroll_margin() as f32
                })
            })
        })
    }

    /// Five seconds in which nobody does anything. The app draws for as long as it asks to, so
    /// that nothing of this step is still on its way at the next.
    fn wait(&mut self) {
        for time in [PATIENCE, AFTER_FIVE] {
            self.desk.cx.executor().advance_clock(time);
            self.wait_frame();
        }
        for _ in 0..40 {
            let asked = self.wait_frame();
            self.watched.on_frame(asked, Duration::ZERO);
            if asked == 0 {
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
            self.press("ctrl-z");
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

/// The note's editor in the pane that has the keys, if the note is what it shows.
fn shown(workspace: &Entity<Workspace>, note: &Path, cx: &App) -> Option<Entity<Editor>> {
    let editor = workspace.read(cx).active_item(cx)?.downcast::<Editor>()?;
    is_of(&editor, note, cx).then_some(editor)
}

/// Where the text is in the frame that was drawn last.
fn on_screen(editor: &Entity<Editor>, cx: &App) -> Option<Drawn> {
    let id = editor.entity_id();
    let editor = editor.read(cx);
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
        editor: id,
        cursor: editor.selections.newest_anchor().head(),
        text: drawn.clone(),
        is_reading: is_reading(editor),
        edits: snapshot.buffer_snapshot().edit_count(),
        found: editor
            .background_highlight(editor::HighlightKey::BufferSearchHighlights)
            .map(|_| {
                let newest = editor.selections.newest_anchor();
                newest.start.to_offset(snapshot.buffer_snapshot()).0
            }),
        widgets: widgets_of(&drawn, &snapshot.display_snapshot),
        awaits: awaited(editor, cx),
        bounds: drawn.bounds(),
        scroll: snapshot.scroll_position().y,
        last_row: snapshot.max_point().row().0,
        rows,
    })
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
        // Above all of the text, but behind the properties. No random run takes it.
        6 => {
            let has_properties = lines.first().is_some_and(|line| line.trim_end() == "---");
            let end = lines
                .iter()
                .skip(1)
                .position(|line| line.trim_end() == "---");
            let count = end.filter(|_| has_properties).map_or(0, |end| end + 2);
            let (properties, rest) = lines.split_at(count);
            let (properties, rest) = (properties.concat(), rest.concat());
            format!("{properties}\nWritten above elsewhere.\n\n{rest}")
        }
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
