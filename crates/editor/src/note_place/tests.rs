use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use fs::{FakeFs, Fs as _};
use gpui::{Entity, TestAppContext, UpdateGlobal as _, VisualTestContext, point};
use language::Point;
use multi_buffer::{MultiBuffer, MultiBufferSnapshot};
use project::ProjectPath;
use serde_json::json;
use settings::SettingsStore;
use util::{path, rel_path::rel_path};
use workspace::{
    AppState, CloseActiveItem, MultiWorkspace, OpenOptions, SplitDirection, Workspace, open_paths,
};

use super::{
    Spot, SuzuriNotePlacesDb,
    store::{MOST_NOTES, forget_closed_tabs},
};
use crate::{Editor, SelectionEffects};

const NOTE: &str = path!("/notes/Note.md");
const LINK: &str = path!("/notes/Link.md");
/// A folder that leads to the folder of the notes, as a sync program makes one.
const NOTE_BY_FOLDER: &str = path!("/linked/Note.md");

fn lines(range: std::ops::Range<usize>) -> String {
    range
        .map(|index| format!("Sentence number {index} of the note.\n"))
        .collect()
}

/// Suzuri with a folder of notes, from one start to the next.
struct Suzuri {
    app_state: Arc<AppState>,
    /// `None` between two starts.
    window: Option<(Entity<Workspace>, VisualTestContext)>,
}

impl Suzuri {
    async fn new(notes: serde_json::Value, cx: &mut TestAppContext) -> Self {
        let app_state = cx.update(|cx| {
            let app_state = AppState::test(cx);
            cx.set_global(db::AppDatabase::test_new());
            crate::init(cx);
            app_state
        });
        app_state
            .fs
            .as_fake()
            .insert_tree(path!("/notes"), notes)
            .await;
        let mut suzuri = Self {
            app_state,
            window: None,
        };
        suzuri.start(cx).await;
        suzuri
    }

    fn fs(&self) -> Arc<FakeFs> {
        self.app_state.fs.as_fake()
    }

    async fn start(&mut self, cx: &mut TestAppContext) {
        assert!(self.window.is_none(), "it is running");
        cx.update(|cx| {
            open_paths(
                &[PathBuf::from(path!("/notes"))],
                self.app_state.clone(),
                OpenOptions::default(),
                cx,
            )
        })
        .await
        .expect("the folder opens");
        cx.run_until_parked();
        let window = cx.update(|cx| {
            cx.windows()[0]
                .downcast::<MultiWorkspace>()
                .expect("a window with a workspace")
        });
        let workspace = window
            .read_with(cx, |window, _| window.workspace().clone())
            .expect("the window is open");
        self.window = Some((workspace, VisualTestContext::from_window(window.into(), cx)));
    }

    async fn quit(&mut self) {
        let (workspace, mut cx) = self.window.take().expect("it is running");
        workspace
            .update_in(&mut cx, |workspace, window, cx| {
                workspace.flush_serialization(window, cx)
            })
            .await;
        drop(workspace);
        cx.update(|window, _| window.remove_window());
        cx.run_until_parked();
    }

    async fn restart(&mut self, cx: &mut TestAppContext) {
        self.quit().await;
        self.start(cx).await;
    }

    fn window(&mut self) -> (&Entity<Workspace>, &mut VisualTestContext) {
        let (workspace, cx) = self.window.as_mut().expect("it is running");
        (workspace, cx)
    }

    async fn open(&mut self, path: &str) -> Entity<Editor> {
        let (workspace, cx) = self.window();
        let note = workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.open_abs_path(PathBuf::from(path), Default::default(), window, cx)
            })
            .await
            .expect("the note opens")
            .downcast::<Editor>()
            .expect("in an editor");
        cx.run_until_parked();
        note
    }

    async fn close(&mut self) {
        let (workspace, cx) = self.window();
        workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.active_pane().update(cx, |pane, cx| {
                    pane.close_active_item(&CloseActiveItem::default(), window, cx)
                })
            })
            .await
            .expect("the note closes");
        cx.run_until_parked();
    }

    /// The notes in the panes, from left to right.
    fn notes(&mut self) -> Vec<Entity<Editor>> {
        let (workspace, cx) = self.window();
        workspace.read_with(cx, |workspace, cx| {
            workspace
                .panes()
                .iter()
                .filter_map(|pane| pane.read(cx).active_item()?.downcast::<Editor>())
                .collect()
        })
    }

    fn note(&mut self) -> Entity<Editor> {
        self.notes().pop().expect("a note is open")
    }

    fn scroll(&mut self, note: &Entity<Editor>, y: f64) {
        let (_, cx) = self.window();
        note.update_in(cx, |note, window, cx| {
            note.set_scroll_position(point(0., y), window, cx);
        });
        self.wait();
    }

    fn select(&mut self, note: &Entity<Editor>, range: std::ops::Range<Point>) {
        let (_, cx) = self.window();
        note.update_in(cx, |note, window, cx| {
            note.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
                selections.select_ranges([range])
            });
        });
        self.wait();
    }

    /// Until everything that is saved with a delay has been saved.
    fn wait(&mut self) {
        let (_, cx) = self.window();
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
    }

    /// The line at the top of the screen, and how much of it is above.
    fn top(&mut self, note: &Entity<Editor>) -> (String, f64) {
        let (_, cx) = self.window();
        note.update(cx, |note, cx| {
            let y = note.scroll_position(cx).y;
            let map = note.display_snapshot(cx);
            let row = map
                .display_point_to_point(
                    crate::DisplayPoint::new(crate::DisplayRow(y as u32), 0),
                    text::Bias::Left,
                )
                .row;
            (
                line(&map.buffer_snapshot(), row),
                (y.fract() * 100.).round() / 100.,
            )
        })
    }

    fn selection(&mut self, note: &Entity<Editor>) -> std::ops::Range<Point> {
        let (_, cx) = self.window();
        note.update(cx, |note, cx| {
            let map = note.display_snapshot(cx);
            let selection = note.selections.newest::<Point>(&map);
            selection.tail()..selection.head()
        })
    }
}

fn line(text: &MultiBufferSnapshot, row: u32) -> String {
    let end = Point::new(row, text.line_len(multi_buffer::MultiBufferRow(row)));
    text.text_for_range(Point::new(row, 0)..end).collect()
}

#[gpui::test]
async fn test_a_note_stays_where_it_was_through_every_restart(cx: &mut TestAppContext) {
    let mut suzuri = Suzuri::new(json!({ "Note.md": lines(0..200) }), cx).await;
    let note = suzuri.open(NOTE).await;
    suzuri.scroll(&note, 57.3);
    let selection = Point::new(60, 3)..Point::new(60, 8);
    suzuri.select(&note, selection.clone());
    drop(note);

    for start in 1..=4 {
        suzuri.restart(cx).await;
        // Nobody touches the note.
        let note = suzuri.note();
        let top = suzuri.top(&note);
        assert_eq!(
            top,
            ("Sentence number 57 of the note.".to_string(), 0.3),
            "restart {start}"
        );
        assert_eq!(suzuri.selection(&note), selection, "restart {start}");
    }
}

#[gpui::test]
async fn test_a_closed_note_opens_where_it_was(cx: &mut TestAppContext) {
    let notes = json!({ "Note.md": lines(0..200), "Other.md": lines(0..200) });
    let mut suzuri = Suzuri::new(notes, cx).await;
    let note = suzuri.open(NOTE).await;
    suzuri.scroll(&note, 57.3);
    suzuri.select(&note, Point::new(60, 3)..Point::new(60, 3));
    // Closed at once, before the place is saved with a delay.
    let (_, window) = suzuri.window();
    note.update_in(window, |note, window, cx| {
        note.set_scroll_position(point(0., 58.3), window, cx);
    });
    drop(note);
    suzuri.close().await;

    let note = suzuri.open(NOTE).await;
    assert_eq!(suzuri.top(&note).0, "Sentence number 58 of the note.");
    drop(note);
    suzuri.close().await;

    for _ in 0..2 {
        suzuri.restart(cx).await;
        assert!(suzuri.notes().is_empty());
        let note = suzuri.open(NOTE).await;
        assert_eq!(
            suzuri.top(&note),
            ("Sentence number 58 of the note.".to_string(), 0.3)
        );
        assert_eq!(
            suzuri.selection(&note),
            Point::new(60, 3)..Point::new(60, 3)
        );
        drop(note);
        suzuri.close().await;
    }

    // One that was never read starts at its first line, and the top is a place like any other.
    let other = suzuri.open(path!("/notes/Other.md")).await;
    assert_eq!(suzuri.top(&other).0, "Sentence number 0 of the note.");
    suzuri.scroll(&other, 30.);
    suzuri.scroll(&other, 0.);
    drop(other);
    suzuri.close().await;
    suzuri.restart(cx).await;
    let other = suzuri.open(path!("/notes/Other.md")).await;
    assert_eq!(suzuri.top(&other).0, "Sentence number 0 of the note.");
}

#[gpui::test]
async fn test_the_place_moves_with_its_text(cx: &mut TestAppContext) {
    let mut suzuri = Suzuri::new(json!({ "Note.md": lines(0..200) }), cx).await;
    let note = suzuri.open(NOTE).await;
    suzuri.scroll(&note, 57.3);
    suzuri.select(&note, Point::new(60, 3)..Point::new(60, 3));
    drop(note);

    // Another program changes the note while Suzuri is not running.
    suzuri.quit().await;
    let longer = format!("New words.\n\n{}", lines(0..200));
    suzuri
        .fs()
        .insert_file(NOTE, longer.clone().into_bytes())
        .await;
    suzuri.start(cx).await;
    let note = suzuri.note();
    assert_eq!(
        suzuri.top(&note),
        ("Sentence number 57 of the note.".to_string(), 0.3)
    );
    assert_eq!(
        suzuri.selection(&note),
        Point::new(62, 3)..Point::new(62, 3)
    );
    drop(note);
    suzuri.close().await;

    suzuri
        .fs()
        .insert_file(NOTE, format!("{}{longer}", lines(300..320)).into_bytes())
        .await;
    cx.run_until_parked();
    let note = suzuri.open(NOTE).await;
    assert_eq!(
        suzuri.top(&note),
        ("Sentence number 57 of the note.".to_string(), 0.3)
    );
    drop(note);
    suzuri.close().await;

    // Nothing of it is left.
    suzuri.fs().insert_file(NOTE, b"Short.\n".to_vec()).await;
    cx.run_until_parked();
    let note = suzuri.open(NOTE).await;
    assert_eq!(suzuri.top(&note), ("Short.".to_string(), 0.));
    assert_eq!(suzuri.selection(&note), Point::zero()..Point::zero());
}

#[gpui::test]
async fn test_two_tabs_of_a_note_keep_their_own_places(cx: &mut TestAppContext) {
    let mut suzuri = Suzuri::new(json!({ "Note.md": lines(0..200) }), cx).await;
    let left = suzuri.open(NOTE).await;
    let (workspace, window) = suzuri.window();
    workspace.update_in(window, |workspace, window, cx| {
        workspace.split_pane(
            workspace.active_pane().clone(),
            SplitDirection::Right,
            window,
            cx,
        );
    });
    let right = suzuri.open(NOTE).await;
    assert_ne!(left.entity_id(), right.entity_id());
    suzuri.scroll(&left, 57.);
    suzuri.scroll(&right, 120.);
    drop((left, right));

    for start in 1..=3 {
        suzuri.restart(cx).await;
        let notes = suzuri.notes();
        let tops = notes
            .iter()
            .map(|note| suzuri.top(note).0)
            .collect::<Vec<_>>();
        assert_eq!(
            tops,
            [
                "Sentence number 57 of the note.",
                "Sentence number 120 of the note."
            ],
            "restart {start}"
        );
        // The tabs of earlier starts are forgotten.
        suzuri.wait();
        let (_, window) = suzuri.window();
        let tabs = window.update(|_, cx| SuzuriNotePlacesDb::global(cx).tab_count());
        assert_eq!(tabs.expect("the database can be read"), Some(2));
    }
}

#[gpui::test]
async fn test_a_long_paragraph_opens_at_the_same_words(cx: &mut TestAppContext) {
    let paragraph = (0..4000)
        .map(|index| format!("word{index} "))
        .collect::<String>();
    let mut suzuri = Suzuri::new(json!({ "Note.md": format!("{paragraph}\n") }), cx).await;
    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.project.all_languages.defaults.soft_wrap =
                    Some(language::language_settings::SoftWrap::EditorWidth);
            });
        });
    });
    let note = suzuri.open(NOTE).await;
    suzuri.scroll(&note, 40.);
    let row = |suzuri: &mut Suzuri, note: &Entity<Editor>| {
        let (_, cx) = suzuri.window();
        note.update(cx, |note, cx| note.scroll_position(cx).y)
    };
    assert_eq!(row(&mut suzuri, &note), 40.);
    drop(note);
    for _ in 0..2 {
        suzuri.restart(cx).await;
        let note = suzuri.note();
        assert_eq!(row(&mut suzuri, &note), 40.);
    }
}

#[gpui::test]
async fn test_a_note_opens_at_its_top_when_that_is_asked_for(cx: &mut TestAppContext) {
    let mut suzuri = Suzuri::new(json!({ "Note.md": lines(0..200) }), cx).await;
    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.workspace.restore_on_file_reopen = Some(false);
            });
        });
    });
    let note = suzuri.open(NOTE).await;
    suzuri.scroll(&note, 57.);
    drop(note);
    suzuri.close().await;
    let note = suzuri.open(NOTE).await;
    assert_eq!(suzuri.top(&note).0, "Sentence number 0 of the note.");
    let (_, window) = suzuri.window();
    let paths = window.update(|_, cx| SuzuriNotePlacesDb::global(cx).paths());
    assert!(paths.expect("the database can be read").is_empty());
}

fn text(text: &str, cx: &mut TestAppContext) -> MultiBufferSnapshot {
    cx.update(|cx| MultiBuffer::build_simple(text, cx).read(cx).snapshot(cx))
}

#[gpui::test]
fn test_a_spot_is_found_by_its_text(cx: &mut TestAppContext) {
    let before = "# One\n\nSo the flux is known.\n\n$$\n\\frac{a}{b}\n$$\n\nSo x = 10.\n\n# Two\n\nSo the flux is known.\n\nThen y = 20.\n";
    let first = Point::new(2, 3);
    let second = Point::new(12, 3);
    let snapshot = text(before, cx);
    let find = |spot: Point, after: &str, cx: &mut TestAppContext| {
        Spot::new(spot, &snapshot).find(&text(after, cx))
    };

    assert_eq!(find(second, before, cx), Some(second));
    // The lines around it tell two equal ones apart.
    let shifted = format!("New.\n{before}");
    assert_eq!(find(first, &shifted, cx), Some(Point::new(3, 3)));
    assert_eq!(find(second, &shifted, cx), Some(Point::new(13, 3)));
    // They also stand in for it when it has changed itself, or has no words.
    let changed = shifted.replace("So the flux is known.", "It is.");
    assert_eq!(find(second, &changed, cx), Some(Point::new(13, 3)));
    let formula = Point::new(4, 2);
    assert_eq!(find(formula, &shifted, cx), Some(Point::new(5, 2)));
    // Indenting is not a change.
    let indented = shifted.replace("So the flux", "    So the flux");
    assert_eq!(find(second, &indented, cx), Some(Point::new(13, 3)));
    // What is new around it does not matter.
    let filled = before.replace("\n\n", "\n\nMore words here.\n\n");
    let row = find(second, &filled, cx).map(|position| position.row);
    assert_eq!(
        row.map(|row| line(&text(&filled, cx), row)).as_deref(),
        Some("So the flux is known.")
    );
    assert_eq!(find(second, "Gone.", cx), None);
    assert_eq!(find(second, "", cx), None);
}

#[gpui::test]
async fn test_the_memory_stays_small(cx: &mut TestAppContext) {
    let db = cx.update(|cx| {
        cx.set_global(db::AppDatabase::test_new());
        SuzuriNotePlacesDb::global(cx)
    });
    let save = |path: String| db.save_place_of_note(path, "{}".to_string());
    save("/first".to_string()).await.expect("saved");
    save("/second".to_string()).await.expect("saved");
    for index in 0..MOST_NOTES - 1 {
        // Going back to one note does not push the others out.
        save("/first".to_string()).await.expect("saved");
        save(format!("/{index}")).await.expect("saved");
    }
    let paths = db.paths().expect("the database can be read");
    assert_eq!(paths.len(), MOST_NOTES);
    assert!(paths.contains(&"/first".to_string()));
    assert!(!paths.contains(&"/second".to_string()));

    // What cannot be read any more is no place, and no harm.
    cx.update(|cx| {
        assert!(super::store::place_of_note("/first", cx).is_none());
        forget_closed_tabs(Vec::new(), workspace::WorkspaceId::from_i64(1), cx)
    })
    .await
    .expect("nothing to forget");
}

#[test]
fn evening_place_uses_the_old_record_format() {
    let mut record = json!({
        "cursor": {"row": 4, "column": 2, "lines": []},
        "something_new": true
    });
    let old: super::NotePlace = serde_json::from_value(record.clone()).unwrap();
    assert!(old.marks.work.worked_on.is_none() && old.marks.work.words.is_none());
    let saved = serde_json::to_value(&old).unwrap();
    assert!(saved.get("worked_on").is_none() && saved.get("words").is_none());

    record["worked_on"] = json!({"row": 6, "column": 0, "lines": []});
    record["words"] = json!("Check the last interval.");
    let today: super::NotePlace = serde_json::from_value(record).unwrap();
    assert_eq!(today.cursor, old.cursor);
    assert!(today.marks.work.worked_at.is_none());
    assert_eq!(today.marks.work.worked_on.as_ref().unwrap().row, 6);
    assert_eq!(
        today.marks.work.words.as_deref(),
        Some("Check the last interval.")
    );
}

#[gpui::test]
async fn evening_place_survives_moving_and_reopening(cx: &mut TestAppContext) {
    let contents = lines(0..32);
    let mut suzuri = Suzuri::new(json!({ "Note.md": contents }), cx).await;
    let note = suzuri.open(NOTE).await;
    let line = note.update_in(suzuri.window().1, |note, window, cx| {
        let text = note.buffer().read(cx).snapshot(cx);
        let line = Spot::new(Point::new(8, 0), &text);
        note.set_evening_place(
            Some(line.clone()),
            Some("Continue here.".into()),
            window,
            cx,
        );
        line
    });
    suzuri.select(&note, Point::new(20, 0)..Point::new(20, 0));
    drop(note);
    suzuri.close().await;
    let note = suzuri.open(NOTE).await;
    note.update_in(suzuri.window().1, |note, window, cx| {
        assert_eq!(
            note.evening_place(cx),
            (Some(line.clone()), Some("Continue here.".into()))
        );
        assert_eq!(
            note.put_evening_words_away(window, cx).as_deref(),
            Some("Continue here.")
        );
        assert_eq!(note.evening_place(cx), (Some(line.clone()), None));
        let left = note.last_left_words(cx).expect("they can be had back");
        assert_eq!((left.at, left.words.as_str()), (line, "Continue here."));
        assert_eq!(note.text(cx), contents);
    });
}

#[gpui::test]
async fn evening_place_is_written_when_the_window_closes(cx: &mut TestAppContext) {
    let mut suzuri = Suzuri::new(json!({ "Note.md": lines(0..32) }), cx).await;
    let note = suzuri.open(NOTE).await;
    note.update_in(suzuri.window().1, |note, window, cx| {
        let text = note.buffer().read(cx).snapshot(cx);
        let line = Spot::new(Point::new(8, 0), &text);
        note.set_evening_place(Some(line), Some("Compare the slopes.".into()), window, cx);
    });
    let when_closed = std::rc::Rc::new(std::cell::RefCell::new(None));
    let _subscription = cx.update(|cx| {
        let when_closed = when_closed.clone();
        cx.on_window_closed(move |cx, _| {
            let stored = SuzuriNotePlacesDb::global(cx)
                .place_of_note(NOTE.to_string())
                .unwrap()
                .unwrap();
            *when_closed.borrow_mut() =
                Some(serde_json::from_str::<super::NotePlace>(&stored).unwrap());
        })
    });
    let window = cx.update(|cx| cx.windows()[0].downcast::<MultiWorkspace>().unwrap());
    window
        .update(cx, |workspace, window, cx| {
            workspace.close_window(&workspace::CloseWindow, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    let closed = when_closed.borrow();
    let closed = closed.as_ref().expect("the window closed");
    assert_eq!(closed.marks.work.worked_on.as_ref().unwrap().row, 8);
    assert_eq!(
        closed.marks.work.words.as_deref(),
        Some("Compare the slopes.")
    );
}

const DERIVATION: &str = r"# Bending

The load is known.

##### Step 1

$$
\begin{aligned}
M &= \int_0^L q x \, dx \\
  &= q \frac{L^2}{2} \\
  &= 45 \\
  &= 45 \text{ kNm}
\end{aligned}
$$

So the moment is known.

##### Step 2

$$
\begin{aligned}
\sigma &= \frac{M}{W} \\
  &= 12 \text{ MPa}
\end{aligned}
$$

So the stress is known.

##### Step 3

$$
\begin{aligned}
v &= \frac{q L^4}{8 E I} \\
  &= 45 \\
  &= 45 \text{ mm}
\end{aligned}
$$

So the moment is known.

The end.
";

/// The lines of the note after somebody else had it, and where the line is that was in `row`.
type Change = fn(&[&str], usize) -> (Vec<String>, Option<usize>);

fn step(lines: &[&str], number: usize) -> std::ops::Range<usize> {
    let heading = |number: usize| {
        let heading = format!("##### Step {number}");
        lines.iter().position(|line| *line == heading).unwrap()
    };
    heading(number)..heading(number + 1)
}

fn owned(lines: &[&str]) -> Vec<String> {
    lines.iter().map(|line| line.to_string()).collect()
}

/// 01. A line of a derivation has look-alikes in every other step, and some lines are only `&= 45`.
#[gpui::test]
fn morning_finds_only_certain_lines(cx: &mut TestAppContext) {
    let changes: [(&str, Change); 9] = [
        ("nothing", |lines, row| (owned(lines), Some(row))),
        ("ten lines above", |lines, row| {
            let mut changed = owned(lines);
            changed.splice(2..2, (0..10).map(|index| format!("New sentence {index}.")));
            (changed, Some(row + 10))
        }),
        ("the step goes below the next", |lines, row| {
            let (one, two) = (step(lines, 1), step(lines, 2));
            let order = [
                &lines[..one.start],
                &lines[two.clone()],
                &lines[one],
                &lines[two.end..],
            ];
            (owned(&order.concat()), Some(row + two.len()))
        }),
        ("put in other words", |lines, row| {
            let mut changed = owned(lines);
            changed[row] = "  &= \\text{as in the table} \\\\".to_string();
            (changed, Some(row))
        }),
        ("a line above it", |lines, row| {
            let mut changed = owned(lines);
            changed.insert(row, "  &= \\text{one more step} \\\\".to_string());
            (changed, Some(row + 1))
        }),
        ("a line below it", |lines, row| {
            let mut changed = owned(lines);
            changed.insert(row + 1, "  &= \\text{one more step} \\\\".to_string());
            (changed, Some(row))
        }),
        ("taken out", |lines, row| {
            let mut changed = owned(lines);
            changed.remove(row);
            (changed, None)
        }),
        ("the step taken out", |lines, _| {
            let mut changed = owned(lines);
            changed.drain(step(lines, 1));
            (changed, None)
        }),
        ("a new note", |_, _| {
            (owned(&["# Another", "", "Words of another day.", ""]), None)
        }),
    ];
    let lines = DERIVATION.split('\n').collect::<Vec<_>>();
    let before = text(DERIVATION, cx);
    let (mut found, mut standing, mut gone) = (0, 0, 0);
    let mut wrong_today = Vec::new();
    let mut wrong = Vec::new();
    let mut silent = Vec::new();
    for worked_on in [
        "  &= q \\frac{L^2}{2} \\\\",
        "  &= 45 \\\\",
        "So the moment is known.",
    ] {
        let row = lines.iter().position(|line| *line == worked_on).unwrap();
        let spot = Spot::new(Point::new(row as u32, 2), &before);
        for (name, change) in &changes {
            let (changed, expected) = change(&lines, row);
            let after = text(&changed.join("\n"), cx);
            let expected = expected.map(|row| row as u32);
            let what = (worked_on.trim(), *name);
            if spot.find(&after).map(|place| place.row) != expected {
                wrong_today.push(what);
            }
            standing += usize::from(expected.is_some());
            gone += usize::from(expected.is_none());
            match spot.find_for_certain(&after).map(|point| point.row) {
                Some(row) if Some(row) == expected => found += 1,
                Some(_) => wrong.push(what),
                None if expected.is_some() => silent.push(what),
                None => {}
            }
        }
    }
    println!(
        "Morning line: {standing} lines still there and {gone} gone; as it is found today {} \
         would be lit wrongly {wrong_today:?}; found for certain {found}, not lit {} {silent:?}, \
         lit wrongly {} {wrong:?}",
        wrong_today.len(),
        silent.len(),
        wrong.len(),
    );
    assert!(wrong.is_empty());
    assert!(
        found * 4 >= standing * 3,
        "a light that is seldom there is no use"
    );
}

#[gpui::test]
fn morning_leaves_identical_moved_twins_unlit(cx: &mut TestAppContext) {
    let source = lines(0..7);
    let at = Point::new(3, 5);
    let spot = Spot::new(at, &text(&source, cx));
    assert_eq!(spot.find_for_certain(&text(&source, cx)), Some(at));
    let twins = format!("New introduction.\n\n{source}\n{source}");
    assert!(spot.find_for_certain(&text(&twins, cx)).is_none());
}

#[gpui::test]
fn morning_cost_of_finding_unchanged_work(cx: &mut TestAppContext) {
    let text = text(&lines(0..15_000), cx);
    let spot = Spot::new(Point::new(7_500, 5), &text);
    let iterations = 1_000;
    let start = std::time::Instant::now();
    for _ in 0..iterations {
        assert_eq!(spot.find_for_certain(&text), Some(Point::new(7_500, 5)));
    }
    println!(
        "Morning 15,000 lines: {:?} per unchanged match",
        start.elapsed() / iterations
    );
}

#[gpui::test]
async fn morning_remembers_local_typing_after_good_night(cx: &mut TestAppContext) {
    let mut suzuri = Suzuri::new(json!({ "Note.md": lines(0..200) }), cx).await;
    let note = suzuri.open(NOTE).await;
    assert!(note.read_with(suzuri.window().1, |note, cx| {
        note.note_work(cx).worked_on.is_none()
    }));
    note.update_in(suzuri.window().1, |note, window, cx| {
        let text = note.buffer().read(cx).snapshot(cx);
        note.set_evening_place(
            Some(Spot::new(Point::new(8, 0), &text)),
            Some("Read the margin first.".into()),
            window,
            cx,
        );
    });
    let evening = note.read_with(suzuri.window().1, |note, cx| note.note_work(cx));
    assert!(evening.worked_at.is_some());
    suzuri.select(&note, Point::new(150, 4)..Point::new(150, 4));
    note.update_in(suzuri.window().1, |note, window, cx| {
        note.handle_input("typed ", window, cx)
    });
    let (typed, edit) = note.read_with(suzuri.window().1, |note, cx| {
        let work = note.note_work(cx);
        let text = note.buffer().read(cx).snapshot(cx);
        assert!(work.worked_at >= evening.worked_at);
        assert!(work.words.is_none());
        assert_eq!(
            work.worked_on
                .as_ref()
                .unwrap()
                .find_for_certain(&text)
                .unwrap()
                .row,
            150
        );
        (work, note.text(cx))
    });
    let (workspace, window) = suzuri.window();
    let project = workspace.read_with(window, |workspace, _| workspace.project().clone());
    note.update_in(window, |note, window, cx| {
        workspace::Item::save(note, Default::default(), project, window, cx)
    })
    .await
    .unwrap();
    suzuri.select(&note, Point::new(20, 0)..Point::new(20, 0));
    suzuri.scroll(&note, 10.);
    let external = format!("One.\n\nTwo.\n\n{edit}");
    suzuri
        .fs()
        .insert_file(NOTE, external.clone().into_bytes())
        .await;
    cx.run_until_parked();
    note.read_with(suzuri.window().1, |note, cx| {
        assert_eq!(note.text(cx), external)
    });
    drop(note);
    suzuri.close().await;
    let reopened = suzuri.open(NOTE).await;
    reopened.read_with(suzuri.window().1, |note, cx| {
        let work = note.note_work(cx);
        assert_eq!(work, typed);
        let text = note.buffer().read(cx).snapshot(cx);
        assert_eq!(
            work.worked_on.unwrap().find_for_certain(&text).unwrap().row,
            154
        );
    });
}

impl Suzuri {
    async fn link(&self, from: &str, to: &str) {
        self.fs().insert_symlink(from, PathBuf::from(to)).await;
    }

    /// Leaves the words at the note, as Good Night does.
    fn leave_words(&mut self, note: &Entity<Editor>, words: &str) {
        let (_, cx) = self.window();
        note.update_in(cx, |note, window, cx| {
            let text = note.buffer().read(cx).snapshot(cx);
            let line = Spot::new(Point::new(8, 0), &text);
            note.set_evening_place(Some(line), Some(words.into()), window, cx);
        });
        self.wait();
    }

    fn words(&mut self, note: &Entity<Editor>) -> Option<String> {
        let (_, cx) = self.window();
        note.update(cx, |note, cx| note.evening_place(cx).1)
    }

    async fn rename(&mut self, from: &str, to: &str) {
        let (workspace, cx) = self.window();
        workspace
            .update(cx, |workspace, cx| {
                workspace.project().update(cx, |project, cx| {
                    let from = project.find_project_path(from, cx).expect("in the folder");
                    let entry = project.entry_for_path(&from, cx).expect("it is there").id;
                    let path = rel_path(to).into();
                    project.rename_entry(entry, ProjectPath { path, ..from }, cx)
                })
            })
            .await
            .expect("it is renamed");
        cx.run_until_parked();
    }
}

#[gpui::test]
async fn test_a_note_keeps_its_place_and_words_whichever_way_it_is_opened(cx: &mut TestAppContext) {
    let mut suzuri = Suzuri::new(json!({ "Note.md": lines(0..200) }), cx).await;
    suzuri.link(LINK, NOTE).await;
    suzuri.link(path!("/linked"), path!("/notes")).await;

    for (index, way) in [NOTE, LINK, NOTE_BY_FOLDER, NOTE, NOTE_BY_FOLDER, LINK]
        .into_iter()
        .enumerate()
    {
        let note = suzuri.open(way).await;
        if index > 0 {
            let before = 20 * (index - 1);
            assert_eq!(
                suzuri.words(&note),
                Some(format!("Words {}.", index - 1)),
                "{way}"
            );
            assert_eq!(
                suzuri.top(&note),
                (format!("Sentence number {before} of the note."), 0.3),
                "{way}"
            );
        }
        suzuri.scroll(&note, 20. * index as f64 + 0.3);
        suzuri.leave_words(&note, &format!("Words {index}."));
        drop(note);
        suzuri.close().await;
    }
}

#[gpui::test]
async fn test_what_was_kept_under_the_path_of_a_link_is_still_found(cx: &mut TestAppContext) {
    let mut suzuri = Suzuri::new(json!({ "Note.md": lines(0..40) }), cx).await;
    suzuri.link(LINK, NOTE).await;
    let old = json!({
        "cursor": {"row": 4, "column": 2, "lines": []},
        "worked_on": {"row": 6, "column": 0, "lines": []},
        "words": "Words of last night."
    })
    .to_string();
    let db = cx.update(|cx| SuzuriNotePlacesDb::global(cx));
    db.save_place_of_note(LINK.to_string(), old.clone())
        .await
        .unwrap();

    let note = suzuri.open(LINK).await;
    assert_eq!(suzuri.words(&note).as_deref(), Some("Words of last night."));
    suzuri.leave_words(&note, "Words of tonight.");
    drop(note);
    suzuri.close().await;

    let note = suzuri.open(NOTE).await;
    assert_eq!(suzuri.words(&note).as_deref(), Some("Words of tonight."));
    // The version that wrote it can still read what it wrote.
    assert_eq!(db.place_of_note(LINK.to_string()).unwrap(), Some(old));
}

#[gpui::test]
async fn test_a_link_that_leads_to_another_file_does_not_bring_the_place_of_the_old_one(
    cx: &mut TestAppContext,
) {
    let notes = json!({ "A.md": lines(0..200), "B.md": lines(0..200) });
    let mut suzuri = Suzuri::new(notes, cx).await;
    suzuri.link(LINK, path!("/notes/A.md")).await;
    let note = suzuri.open(LINK).await;
    suzuri.scroll(&note, 57.3);
    suzuri.leave_words(&note, "Words for A.");
    drop(note);
    suzuri.close().await;

    suzuri.link(LINK, path!("/notes/B.md")).await;
    cx.run_until_parked();
    let note = suzuri.open(LINK).await;
    assert_eq!(suzuri.words(&note), None);
    assert_eq!(suzuri.top(&note).0, "Sentence number 0 of the note.");
    drop(note);
    suzuri.close().await;

    let note = suzuri.open(path!("/notes/A.md")).await;
    assert_eq!(suzuri.words(&note).as_deref(), Some("Words for A."));
    assert_eq!(suzuri.top(&note).0, "Sentence number 57 of the note.");
}

#[gpui::test]
async fn test_a_note_renamed_in_the_app_keeps_its_place(cx: &mut TestAppContext) {
    let notes = json!({ "Note.md": lines(0..200), "Other.md": lines(0..200) });
    let mut suzuri = Suzuri::new(notes, cx).await;
    suzuri.link(LINK, path!("/notes/Other.md")).await;

    for (from, to) in [(NOTE, "Renamed.md"), (LINK, "Moved.md")] {
        let note = suzuri.open(from).await;
        suzuri.scroll(&note, 57.3);
        suzuri.leave_words(&note, "Words before the rename.");
        suzuri.rename(from, to).await;
        drop(note);
        suzuri.restart(cx).await;
        let note = suzuri.note();
        assert_eq!(
            suzuri.words(&note).as_deref(),
            Some("Words before the rename."),
            "{from}"
        );
        assert_eq!(
            suzuri.top(&note).0,
            "Sentence number 57 of the note.",
            "{from}"
        );
        drop(note);
        suzuri.close().await;
    }
}

#[gpui::test]
async fn test_a_legacy_place_under_a_link_does_not_follow_the_link_to_another_file(
    cx: &mut TestAppContext,
) {
    let notes = json!({ "A.md": lines(0..200), "B.md": lines(0..200) });
    let mut suzuri = Suzuri::new(notes, cx).await;
    suzuri.link(LINK, path!("/notes/A.md")).await;
    let old = json!({
        "cursor": {"row": 4, "column": 2, "lines": []},
        "worked_on": {"row": 6, "column": 0, "lines": []},
        "words": "Words for A."
    })
    .to_string();
    let db = cx.update(|cx| SuzuriNotePlacesDb::global(cx));
    db.save_place_of_note(LINK.to_string(), old.clone())
        .await
        .unwrap();

    let note = suzuri.open(LINK).await;
    assert_eq!(suzuri.words(&note).as_deref(), Some("Words for A."));
    drop(note);
    suzuri.close().await;

    suzuri.link(LINK, path!("/notes/B.md")).await;
    cx.run_until_parked();
    let note = suzuri.open(LINK).await;
    assert_eq!(suzuri.words(&note), None);
    assert_eq!(suzuri.top(&note).0, "Sentence number 0 of the note.");
    assert_eq!(db.place_of_note(LINK.to_string()).unwrap(), Some(old));
}

#[gpui::test]
async fn test_a_link_that_leads_to_another_file_after_a_restart_does_not_bring_the_old_place(
    cx: &mut TestAppContext,
) {
    let notes = json!({ "A.md": lines(0..200), "B.md": lines(0..200) });
    let mut suzuri = Suzuri::new(notes, cx).await;
    suzuri.link(LINK, path!("/notes/A.md")).await;
    let note = suzuri.open(LINK).await;
    suzuri.scroll(&note, 57.3);
    suzuri.select(&note, Point::new(60, 3)..Point::new(60, 3));
    suzuri.leave_words(&note, "Words for A.");
    drop(note);
    suzuri.quit().await;

    suzuri.link(LINK, path!("/notes/B.md")).await;
    cx.run_until_parked();
    suzuri.start(cx).await;
    let note = suzuri.note();
    assert_eq!(suzuri.words(&note), None);
    assert_eq!(suzuri.top(&note).0, "Sentence number 0 of the note.");
    assert_eq!(suzuri.selection(&note), Point::zero()..Point::zero());
    drop(note);
    suzuri.close().await;

    let note = suzuri.open(path!("/notes/A.md")).await;
    assert_eq!(suzuri.words(&note).as_deref(), Some("Words for A."));
    assert_eq!(suzuri.top(&note).0, "Sentence number 57 of the note.");
}

#[gpui::test]
async fn test_two_panes_opened_by_different_ways_keep_their_own_places(cx: &mut TestAppContext) {
    let mut suzuri = Suzuri::new(json!({ "Note.md": lines(0..200) }), cx).await;
    suzuri.link(LINK, NOTE).await;
    let left = suzuri.open(NOTE).await;
    let (workspace, window) = suzuri.window();
    workspace.update_in(window, |workspace, window, cx| {
        workspace.split_pane(
            workspace.active_pane().clone(),
            SplitDirection::Right,
            window,
            cx,
        );
    });
    let right = suzuri.open(LINK).await;
    assert_ne!(left.entity_id(), right.entity_id());
    suzuri.scroll(&left, 57.);
    suzuri.scroll(&right, 120.);
    suzuri.leave_words(&right, "Words for the note.");
    drop((left, right));

    suzuri.restart(cx).await;
    let notes = suzuri.notes();
    let tops = notes
        .iter()
        .map(|note| suzuri.top(note).0)
        .collect::<Vec<_>>();
    assert_eq!(
        tops,
        [
            "Sentence number 57 of the note.",
            "Sentence number 120 of the note."
        ]
    );
    assert_eq!(
        suzuri.words(&notes[0]).as_deref(),
        Some("Words for the note.")
    );
}

#[gpui::test]
async fn test_a_new_place_at_a_replaced_path_does_not_follow_a_link_to_another_file(
    cx: &mut TestAppContext,
) {
    let notes = json!({ "Note.md": lines(0..200), "B.md": lines(0..200) });
    let mut suzuri = Suzuri::new(notes, cx).await;
    let note = suzuri.open(NOTE).await;
    suzuri.scroll(&note, 57.3);
    suzuri.leave_words(&note, "Words for A.");
    drop(note);
    suzuri.close().await;
    suzuri.quit().await;

    suzuri
        .fs()
        .rename(
            Path::new(NOTE),
            Path::new("/notes/A.md"),
            Default::default(),
        )
        .await
        .unwrap();
    suzuri.link(NOTE, path!("/notes/B.md")).await;
    suzuri.start(cx).await;
    let note = suzuri.open(NOTE).await;
    assert_eq!(suzuri.words(&note), None);
    assert_eq!(suzuri.top(&note).0, "Sentence number 0 of the note.");
    assert_eq!(suzuri.selection(&note), Point::zero()..Point::zero());
}

#[gpui::test]
async fn test_a_regular_file_at_a_reused_link_path_does_not_take_the_old_note_s_place(
    cx: &mut TestAppContext,
) {
    let notes = json!({ "A.md": lines(0..200), "B.md": lines(0..200) });
    let mut suzuri = Suzuri::new(notes, cx).await;
    suzuri.link(LINK, path!("/notes/A.md")).await;
    let old = json!({
        "top": {
            "line": {"row": 57, "column": 0, "lines": []},
            "below_line": 0.3,
            "right": 0.0
        },
        "cursor": {"row": 60, "column": 2, "lines": []},
        "worked_on": {"row": 58, "column": 0, "lines": []},
        "words": "Words for A."
    })
    .to_string();
    let db = cx.update(|cx| SuzuriNotePlacesDb::global(cx));
    db.save_place_of_note(LINK.to_string(), old).await.unwrap();

    let note = suzuri.open(LINK).await;
    assert_eq!(suzuri.words(&note).as_deref(), Some("Words for A."));
    assert_eq!(suzuri.top(&note).0, "Sentence number 57 of the note.");
    drop(note);
    suzuri.close().await;
    suzuri.quit().await;

    suzuri
        .fs()
        .remove_file(Path::new(LINK), Default::default())
        .await
        .unwrap();
    suzuri
        .fs()
        .insert_file(LINK, lines(0..200).into_bytes())
        .await;
    suzuri.start(cx).await;
    let note = suzuri.open(LINK).await;
    assert_eq!(suzuri.words(&note), None);
    assert_eq!(suzuri.top(&note).0, "Sentence number 0 of the note.");
    assert_eq!(suzuri.selection(&note), Point::zero()..Point::zero());
    drop(note);
    suzuri.close().await;

    let note = suzuri.open(path!("/notes/A.md")).await;
    assert_eq!(suzuri.words(&note).as_deref(), Some("Words for A."));
    assert_eq!(suzuri.top(&note).0, "Sentence number 57 of the note.");
    drop(note);
    suzuri.close().await;

    let note = suzuri.open(LINK).await;
    suzuri.scroll(&note, 30.3);
    suzuri.leave_words(&note, "Words for B.");
    drop(note);
    suzuri.close().await;
    let note = suzuri.open(LINK).await;
    assert_eq!(suzuri.words(&note).as_deref(), Some("Words for B."));
    assert_eq!(suzuri.top(&note).0, "Sentence number 30 of the note.");
}

#[gpui::test]
async fn test_a_legacy_literal_is_claimed_for_only_one_file_before_its_claim_is_written(
    cx: &mut TestAppContext,
) {
    let _suzuri = Suzuri::new(json!({ "A.md": lines(0..20), "B.md": lines(0..20) }), cx).await;
    let db = cx.update(|cx| SuzuriNotePlacesDb::global(cx));
    db.save_place_of_note(
        LINK.to_string(),
        json!({"cursor": {"row": 4, "column": 2, "lines": []}}).to_string(),
    )
    .await
    .unwrap();

    let (first, second) = cx.update(|cx| {
        let first = super::store::legacy_place_of_link(LINK, "/notes/A.md", cx);
        let second = super::store::legacy_place_of_link(LINK, "/notes/B.md", cx);
        (first.is_some(), second.is_some())
    });
    assert_eq!((first, second), (true, false));
    assert_eq!(
        db.link_target_of(LINK.to_string()).unwrap(),
        None,
        "the claim is held before the background write"
    );

    cx.run_until_parked();
    assert_eq!(
        db.link_target_of(LINK.to_string()).unwrap().as_deref(),
        Some("/notes/A.md")
    );
    let third = cx.update(|cx| super::store::legacy_place_of_link(LINK, "/notes/B.md", cx));
    assert!(third.is_none());
}
