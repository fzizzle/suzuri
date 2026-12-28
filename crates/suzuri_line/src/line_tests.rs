use std::path::{Path, PathBuf};

use fs::FakeFs;
use gpui::{
    BorrowAppContext as _, Modifiers, TestAppContext, VisualTestContext,
    prelude::FluentBuilder as _,
};
use language::{Language, LanguageConfig};
use markdown_live_preview::{
    Cover, CoverOf, MeantBy, bounds_of, choose_row, chosen_row, covered_formula, covered_from,
    is_partly_off_page, lay_cover,
    reading::{ToggleReadingMode, is_reading},
    row_meant, text_font, thing_containing,
};
use project::Project;
use settings::SettingsStore;
use suzuri_clock::AnExam;
use text::Point as TextPoint;
use util::path;
use workspace::{AppState, MultiWorkspace};

use super::*;
use crate::{Open, invented::NOTES};

#[path = "alone_tests.rs"]
mod alone;
#[path = "student_tests.rs"]
mod student;

const NOTE: &str = "# Kiln\n\nThe wall of the kiln has two layers.\n\nOne is of brick, and the \
    other one of wool.\n\nThe flux goes through both.\n\nNothing is stored between them.\n\nThe \
    layers add up.\n";
const PATH: &str = path!("/course/Kiln.md");

/// Nothing stands beside the text, so that it has a column.
const SETTINGS: &str = r#"{
    "git": {"git_gutter": "hide"},
    "gutter": {
        "line_numbers": false,
        "folds": false,
        "runnables": false,
        "breakpoints": false,
        "bookmarks": false
    }
}"#;

fn add_languages(project: &Project) {
    project.languages().add(language::markdown_lang());
    project.languages().add(Arc::new(Language::new(
        LanguageConfig {
            name: "Markdown-Inline".into(),
            hidden: true,
            ..LanguageConfig::default()
        },
        Some(tree_sitter_md::INLINE_LANGUAGE.into()),
    )));
}

struct Desk {
    workspace: Entity<Workspace>,
    file_system: Arc<FakeFs>,
}

impl Desk {
    async fn new(cx: &mut TestAppContext) -> (Self, &mut VisualTestContext) {
        Self::with_opened(path!("/course"), cx, |_| {}).await
    }

    /// `begin` starts crates that have to be there before the workspace is.
    async fn with(
        cx: &mut TestAppContext,
        begin: impl FnOnce(&mut App),
    ) -> (Self, &mut VisualTestContext) {
        Self::with_opened(path!("/course"), cx, begin).await
    }

    /// The window has `opened`, the folder with the notes or one of them by itself.
    async fn with_opened<'a>(
        opened: &str,
        cx: &'a mut TestAppContext,
        begin: impl FnOnce(&mut App),
    ) -> (Self, &'a mut VisualTestContext) {
        Self::with_files(opened, true, cx, begin).await
    }

    async fn with_files<'a>(
        opened: &str,
        case_sensitive: bool,
        cx: &'a mut TestAppContext,
        begin: impl FnOnce(&mut App),
    ) -> (Self, &'a mut VisualTestContext) {
        let app_state = cx.update(|cx| {
            zlog::init_test();
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            cx.update_global::<SettingsStore, _>(|store, cx| {
                store
                    .set_user_settings(SETTINGS, cx)
                    .result()
                    .expect("the settings are read");
            });
            let state = AppState::test(cx);
            command_palette_hooks::init(cx);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
            markdown_live_preview::init(cx);
            image_viewer::init(cx);
            crate::init(cx);
            begin(cx);
            let keys = settings::KeymapFile::load_asset_allow_partial_failure(
                settings::DEFAULT_KEYMAP_PATH,
                cx,
            );
            cx.bind_keys(keys.expect("the keymap is read"));
            state
        });
        let file_system = app_state.fs.as_fake();
        file_system.set_case_sensitive(case_sensitive);
        file_system
            .insert_tree(path!("/course"), serde_json::json!({ "Kiln.md": NOTE }))
            .await;
        let settings = paths::settings_file();
        if let Some(folder) = settings.parent() {
            file_system.create_dir(folder).await.expect("it is made");
        }
        file_system.insert_file(settings, SETTINGS.into()).await;
        for (folder, name, text) in NOTES {
            let path = Path::new(path!("/course")).join(folder);
            file_system.create_dir(&path).await.expect("it is made");
            file_system
                .insert_file(path.join(format!("{name}.md")), text.into())
                .await;
        }
        let project = Project::test(file_system.clone(), [opened.as_ref()], cx).await;
        project.read_with(cx, |project, _| add_languages(project));
        let (root, cx) =
            cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
        let workspace = root.read_with(cx, |root, _| root.workspace().clone());
        cx.simulate_resize(size(px(1200.), px(700.)));
        let desk = Self {
            workspace,
            file_system,
        };
        wait(3000, cx);
        (desk, cx)
    }

    async fn open_note(&self, cx: &mut VisualTestContext) -> Entity<Editor> {
        let opened = self.workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_abs_path(PathBuf::from(PATH), OpenOptions::default(), window, cx)
        });
        let note = opened
            .await
            .expect("the note opens")
            .downcast::<Editor>()
            .expect("in an editor");
        wait(300, cx);
        note
    }

    fn line(&self, cx: &mut VisualTestContext) -> Option<Entity<TheLine>> {
        self.workspace
            .read_with(cx, |workspace, cx| workspace.active_modal::<TheLine>(cx))
    }

    fn foot(&self, cx: &mut VisualTestContext) -> String {
        let line = self.line(cx).expect("the line is open");
        line.read_with(cx, |line, cx| {
            let foot = line.foot(cx).unwrap_or_default();
            foot.iter().map(|(part, _)| part.as_ref()).collect()
        })
    }

    /// The names of the notes that are found.
    fn found(&self, cx: &mut VisualTestContext) -> Vec<String> {
        let line = self.line(cx).expect("the line is open");
        line.read_with(cx, |line, _| {
            let names = line.rows.iter().map(|row| match &row.target {
                Target::Place { path, .. } | Target::File { path, .. } => path
                    .file_stem()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                Target::Heading { source, .. } => source.clone(),
                Target::Unsaved(_) => row.file.as_ref().expect("a name").name.to_string(),
                Target::Help(item) => item.word.to_string(),
                Target::NewNote(name) => format!("new: {name}"),
            });
            names.collect()
        })
    }
}

/// Lets pictures and the clock go by.
fn wait(milliseconds: u64, cx: &mut VisualTestContext) {
    for _ in 0..=milliseconds / 20 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.draw(cx).clear(cx);
        });
        cx.executor().advance_clock(Duration::from_millis(20));
    }
    cx.run_until_parked();
}

fn open_line(cx: &mut VisualTestContext) {
    cx.dispatch_action(Open::default());
    wait(700, cx);
}

fn press(key: &str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(key);
    wait(40, cx);
}

/// All that Escape has to give back.
#[derive(Debug, PartialEq)]
struct Before {
    text: String,
    cursor: TextPoint,
    scrolled: gpui::Point<f64>,
    first_row: Option<Bounds<Pixels>>,
    letters: Pixels,
    width: Option<Pixels>,
    is_light: bool,
    is_covered: bool,
    is_focused: bool,
}

fn before(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Before {
    cx.update(|window, cx| {
        let letters = text_font(note, cx).1;
        let is_light = cx.theme().appearance().is_light();
        let is_focused = note.focus_handle(cx).is_focused(window);
        note.update(cx, |note, cx| Before {
            text: note.text(cx),
            cursor: note
                .selections
                .newest::<TextPoint>(&note.display_snapshot(cx))
                .head(),
            scrolled: note.scroll_position(cx),
            first_row: note.drawn_text().and_then(|drawn| {
                let row = drawn.visible_rows().start;
                drawn.row_bounds(row)
            }),
            letters,
            width: note.page_column(cx).map(|column| column.width),
            is_light,
            is_covered: covered_from(note, cx).is_some(),
            is_focused,
        })
    })
}

#[gpui::test]
async fn test_escape_gives_everything_back(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let note = desk.open_note(cx).await;
    let was = before(&note, cx);
    open_line(cx);
    let question = cx.debug_bounds(QUESTION).expect("the line is open");
    let page = note.read_with(cx, |note, _| note.drawn_text().expect("drawn").bounds());
    assert!(question.top() > page.top() && question.bottom() < page.bottom());
    cx.simulate_input("hoop stress");
    wait(700, cx);
    assert_eq!(desk.found(cx).first().map(String::as_str), Some("Tanks"));
    assert!(cx.debug_bounds("the-line-row-0").is_some());
    press("down", cx);
    press("escape", cx);
    wait(600, cx);
    assert!(desk.line(cx).is_none());
    assert_eq!(before(&note, cx), was);

    // A click beside it is an Escape without the motion.
    open_line(cx);
    cx.simulate_click(point(px(5.), px(690.)), Modifiers::none());
    wait(100, cx);
    assert!(desk.line(cx).is_none());
    assert_eq!(before(&note, cx), was);
    // Nothing goes on running.
    cx.update(|window, cx| {
        window.simulate_next_frame(cx);
        window.draw(cx).clear(cx);
        assert_eq!(window.simulate_next_frame(cx), 0);
    });
}

#[gpui::test]
async fn test_nothing_is_said_of_a_word_that_is_being_typed(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.open_note(cx).await;
    open_line(cx);
    cx.simulate_input("pendul");
    wait(100, cx);
    let found = desk.found(cx);
    assert_eq!(found.first().map(String::as_str), Some("Pendulum"));
    cx.simulate_input("x");
    wait(200, cx);
    assert_eq!(desk.found(cx), found, "what was found stays");
    assert!(!desk.foot(cx).contains("not in what your notes show"));
    wait(500, cx);
    assert_eq!(desk.foot(cx), "“pendulx” is not in what your notes show.");
    assert_eq!(desk.found(cx), ["new: pendulx"]);

    // A blank says that the word is whole.
    press("secondary-a backspace", cx);
    cx.simulate_input("zeppelin ");
    wait(60, cx);
    assert_eq!(desk.foot(cx), "“zeppelin” is not in what your notes show.");
    // So does Enter, which does not make the note yet.
    press("secondary-a backspace", cx);
    cx.simulate_input("airship");
    press("enter", cx);
    assert_eq!(desk.foot(cx), "“airship” is not in what your notes show.");
    press("enter", cx);
    wait(300, cx);
    assert!(desk.line(cx).is_none());
    assert!(is_made(&desk, "airship", cx).await);
}

#[gpui::test]
async fn test_a_new_note_has_no_file_until_something_is_written(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.open_note(cx).await;
    for (typed, words) in [("airship", ""), ("zeppelin", "It floats.")] {
        assert_eq!(ask(&desk, typed, cx), [format!("new: {typed}")]);
        press("enter", cx);
        wait(1000, cx);
        assert!(desk.line(cx).is_none());
        assert!(is_made(&desk, typed, cx).await);
        let made = Path::new(path!("/course")).join(format!("{typed}.md"));
        let note = desk.workspace.read_with(cx, |workspace, cx| {
            workspace.active_item_as::<Editor>(cx).expect("the note")
        });
        assert_eq!(from_cursor(&note, cx), "");
        assert!(before(&note, cx).is_focused);
        assert!(!desk.file_system.is_file(&made).await, "{typed}");
        if words.is_empty() {
            cx.dispatch_action(workspace::CloseActiveItem::default());
            wait(500, cx);
            assert!(!cx.has_pending_prompt());
        } else {
            cx.simulate_input(words);
            let saved = desk.workspace.update_in(cx, |workspace, window, cx| {
                workspace.save_active_item(workspace::SaveIntent::Save, window, cx)
            });
            saved.await.expect("it is saved");
            let text = desk.file_system.load(&made).await;
            assert!(text.expect("it is saved").starts_with(words));
        }
    }
    let empty = Path::new(path!("/course/airship.md"));
    assert!(!desk.file_system.is_file(empty).await);
}

#[gpui::test]
async fn test_enter_goes_there(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let note = desk.open_note(cx).await;
    let was = before(&note, cx);
    open_line(cx);
    cx.simulate_input("is the flow turbulent?");
    wait(700, cx);
    let row = cx.debug_bounds("the-line-row-0").expect("it is found");
    press("enter", cx);
    wait(3000, cx);
    assert!(desk.line(cx).is_none());
    let there = desk.workspace.read_with(cx, |workspace, cx| {
        workspace.active_item_as::<Editor>(cx).expect("a note")
    });
    assert_ne!(there, note);
    let line = cx.update(|window, cx| {
        assert!(there.focus_handle(cx).is_focused(window));
        let place = there.read(cx).selections.newest_anchor().head();
        let text = there.read(cx).text(cx);
        let snapshot = there.read(cx).buffer().read(cx).snapshot(cx);
        let start = place.to_offset(&snapshot).0;
        assert!(text[start..].starts_with("Is the flow in the pipe"));
        markdown_live_preview::drawn_line(&there, place, window, cx).expect("it is drawn")
    });
    assert!(line.top() <= row.top() + px(1.));
    // The note that was left is as it was.
    assert_eq!(note.read_with(cx, |note, cx| note.text(cx)), was.text);
}

#[gpui::test]
async fn test_wishes_there_and_back(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let note = desk.open_note(cx).await;
    let was = before(&note, cx);
    let wish = |typed: &str, cx: &mut VisualTestContext| {
        open_line(cx);
        cx.simulate_input(typed);
        wait(400, cx);
    };
    let back = |cx: &mut VisualTestContext| {
        press("escape", cx);
        wait(700, cx);
        assert!(desk.line(cx).is_none());
        assert_eq!(before(&note, cx), was);
    };

    // The letters wait for Enter, which is slow for a long note.
    wish("larger letters", cx);
    assert_eq!(desk.foot(cx), "Enter makes the letters larger.");
    assert_eq!(before(&note, cx).letters, was.letters);
    press("enter", cx);
    wait(400, cx);
    assert!(before(&note, cx).letters > was.letters);
    assert!(desk.foot(cx).starts_with("The letters are larger."));
    back(cx);
    wish("plus petit", cx);
    press("enter", cx);
    assert!(before(&note, cx).letters < was.letters);
    back(cx);

    for (typed, is_wider) in [("wider", true), ("plus étroit", false)] {
        wish(typed, cx);
        let width = before(&note, cx).width.expect("a column");
        assert_eq!(width > was.width.expect("a column"), is_wider, "{typed}");
        back(cx);
    }

    wish(if was.is_light { "night" } else { "jour" }, cx);
    let foot = desk.foot(cx);
    assert!(foot.starts_with("It is"), "{foot}");
    back(cx);
    wish(if was.is_light { "day" } else { "nuit" }, cx);
    assert!(desk.foot(cx).contains("already"));
    back(cx);

    wish("cover the rest", cx);
    assert!(before(&note, cx).is_covered);
    back(cx);
    wish("cover the rest", cx);
    press("enter", cx);
    wait(500, cx);
    assert!(before(&note, cx).is_covered);
    wish("uncover", cx);
    press("enter", cx);
    wait(500, cx);
    assert!(!before(&note, cx).is_covered);

    // A wish that is typed on into something else is taken back.
    wish("wider", cx);
    cx.simulate_input(" beam");
    wait(400, cx);
    assert_eq!(before(&note, cx).width, was.width);
    press("escape", cx);
    wait(500, cx);

    wish("reading mode", cx);
    press("enter", cx);
    wait(300, cx);
    assert!(note.read_with(cx, |note, _| is_reading(note)));
    wish("write", cx);
    press("enter", cx);
    wait(300, cx);
    assert!(!note.read_with(cx, |note, _| is_reading(note)));

    // Enter keeps it, in the settings too, and the row stays where it was.
    let first_row = before(&note, cx).first_row.map(|row| row.top());
    wish("wider", cx);
    let wider = before(&note, cx).width;
    press("enter", cx);
    wait(700, cx);
    assert!(desk.line(cx).is_none());
    let kept = before(&note, cx);
    assert_eq!(kept.width, wider);
    assert_eq!(kept.first_row.map(|row| row.top()), first_row);
    let settings = desk
        .file_system
        .load(paths::settings_file())
        .await
        .expect("they are written");
    assert!(settings.contains("column_width"));
}

// It stands in for an action of a crate that this crate does not depend on.
gpui::actions!(lamp, [TheLamp]);

#[gpui::test]
async fn test_a_wish_is_offered_only_where_it_can_be_granted(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let note = desk.open_note(cx).await;
    let asked = std::rc::Rc::new(std::cell::Cell::new(0));
    desk.workspace.update(cx, |workspace, _| {
        let (note, asked) = (note.clone(), asked.clone());
        workspace.register_action_renderer(move |div, _, _, cx| {
            let asked = asked.clone();
            div.when(is_reading(note.read(cx)), |div| {
                div.on_action(move |_: &AnExam, _, _| asked.set(asked.get() + 1))
            })
        });
    });
    // The lamp and the printed sheet have no action yet.
    let wishes = [
        ("lamp", false),
        ("print", false),
        ("exam", false),
        ("reading mode", true),
        ("examen", true),
    ];
    for (typed, is_there) in wishes {
        open_line(cx);
        cx.simulate_input(typed);
        wait(400, cx);
        let line = desk.line(cx).expect("the line is open");
        assert_eq!(
            line.read_with(cx, |line, _| {
                line.wish
                    .as_ref()
                    .is_some_and(|shown| shown.nothing.is_none())
            }),
            is_there,
            "{typed}"
        );
        press(if is_there { "enter" } else { "escape" }, cx);
        wait(700, cx);
        assert!(desk.line(cx).is_none(), "{typed}");
    }
    assert_eq!(asked.get(), 1);
}

#[gpui::test]
async fn test_the_line_opens_in_an_empty_window(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    open_line(cx);
    assert!(cx.debug_bounds(QUESTION).is_some());
    cx.simulate_input("larger");
    wait(200, cx);
    assert!(!desk.foot(cx).contains("Enter"), "there are no letters");
    press("secondary-a backspace", cx);
    cx.simulate_input("cercle de mohr");
    press("enter", cx);
    wait(1500, cx);
    assert!(desk.line(cx).is_none());
    let there = desk.workspace.read_with(cx, |workspace, cx| {
        let note = workspace.active_item_as::<Editor>(cx)?;
        Some(note.read(cx).text(cx))
    });
    assert!(there.is_some_and(|text| text.contains("cercle de Mohr")));

    // With nothing asked, the way back is there.
    desk.open_note(cx).await;
    open_line(cx);
    assert_eq!(desk.found(cx), ["Contraintes"]);
}

#[gpui::test]
async fn test_a_piece_of_the_open_note_is_found_and_clicked(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let note = desk.open_note(cx).await;
    open_line(cx);
    cx.simulate_input("nothing is stored");
    wait(700, cx);
    assert_eq!(desk.found(cx).first().map(String::as_str), Some("Kiln"));
    let row = cx.debug_bounds("the-line-row-0").expect("it is found");
    cx.simulate_click(row.center(), Modifiers::none());
    wait(3000, cx);
    assert!(desk.line(cx).is_none());
    let after = before(&note, cx);
    assert!(after.is_focused);
    assert_eq!(after.cursor, TextPoint::new(8, 0));
    assert_eq!(after.text, NOTE);
    // The page is closed again.
    let line_at = |row, cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            let snapshot = note.read(cx).buffer().read(cx).snapshot(cx);
            let place = snapshot.anchor_before(TextPoint::new(row, 0));
            markdown_live_preview::drawn_line(&note, place, window, cx).expect("it is drawn")
        })
    };
    let (above, below) = (line_at(6, cx), line_at(8, cx));
    assert!(below.top() - above.bottom() < above.size.height * 2.);
}

#[gpui::test]
async fn test_without_motion_all_is_there_at_once(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let note = desk.open_note(cx).await;
    let was = before(&note, cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.dispatch_action(Open::default());
    wait(60, cx);
    let question = cx.debug_bounds(QUESTION).expect("the line is open");
    wait(500, cx);
    assert_eq!(cx.debug_bounds(QUESTION), Some(question));
    press("escape", cx);
    assert!(desk.line(cx).is_none());
    assert_eq!(before(&note, cx), was);
}

/// Keeps the question of the note about pipes off its page, as an exam does, or gives it back.
fn keep_off(note: &Entity<Editor>, is_kept: bool, cx: &mut VisualTestContext) {
    note.update_in(cx, |note, window, cx| {
        let snapshot = note.buffer().read(cx).snapshot(cx);
        let from = snapshot.text().find("Is the flow").expect("the question");
        let ranges = is_kept.then(|| {
            snapshot.anchor_before(MultiBufferOffset(from))..snapshot.anchor_after(snapshot.len())
        });
        lay_cover(
            note,
            CoverOf::Exam,
            Cover::parts(ranges.into_iter().collect(), vec![]),
            window,
            cx,
        );
    });
    wait(100, cx);
}

async fn open_at(desk: &Desk, path: &str, cx: &mut VisualTestContext) -> Entity<Editor> {
    let opened = desk.workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_abs_path(PathBuf::from(path), OpenOptions::default(), window, cx)
    });
    let note = opened
        .await
        .expect("the note opens")
        .downcast::<Editor>()
        .expect("in an editor");
    wait(300, cx);
    note
}

fn ask_about_the_pipe(desk: &Desk, cx: &mut VisualTestContext) -> Vec<String> {
    open_line(cx);
    cx.simulate_input("is the flow turbulent?");
    wait(1500, cx);
    desk.found(cx)
}

#[gpui::test]
async fn test_a_note_kept_off_a_page_answers_nothing(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let pipes = open_at(&desk, path!("/course/Fluids/Pipes.md"), cx).await;
    desk.open_note(cx).await;
    let pipes_name = "Pipes".to_string();

    // It is among the places that were open, until a part of it is kept off.
    open_line(cx);
    assert!(desk.found(cx).contains(&pipes_name));
    press("escape", cx);
    wait(700, cx);
    keep_off(&pipes, true, cx);
    open_line(cx);
    assert!(
        !desk.found(cx).contains(&pipes_name),
        "no place that was open"
    );
    press("escape", cx);
    wait(700, cx);

    assert!(
        !ask_about_the_pipe(&desk, cx).contains(&pipes_name),
        "no find"
    );
    press("escape", cx);
    wait(700, cx);

    keep_off(&pipes, false, cx);
    assert!(
        ask_about_the_pipe(&desk, cx).contains(&pipes_name),
        "it answers again"
    );

    // It begins while its answer is shown: Enter does not go there.
    keep_off(&pipes, true, cx);
    press("enter", cx);
    wait(3000, cx);
    assert!(!desk.found(cx).contains(&pipes_name));
    let shown = desk.workspace.read_with(cx, |workspace, cx| {
        workspace.active_item_as::<Editor>(cx).expect("a note")
    });
    assert_ne!(shown, pipes);
}

/// Its name is no part of what it says, so a note that is kept off is found by it, and opened.
#[gpui::test]
async fn test_a_note_kept_off_is_opened_by_its_name_alone(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let study = Path::new(path!("/course/Fluids/Pipes.study"));
    desk.file_system.insert_file(study, "{}".into()).await;
    wait(3000, cx);
    let pipes = open_at(&desk, path!("/course/Fluids/Pipes.md"), cx).await;
    desk.open_note(cx).await;
    let pipes_name = "Pipes".to_string();
    let ask = |typed: &str, cx: &mut VisualTestContext| {
        open_line(cx);
        cx.simulate_input(typed);
        wait(1500, cx);
        desk.found(cx)
    };
    let close = |cx: &mut VisualTestContext| {
        press("escape", cx);
        wait(700, cx);
    };
    // What stands beside the name of the first row.
    let beside = |cx: &mut VisualTestContext| {
        let line = desk.line(cx).expect("the line is open");
        line.read_with(cx, |line, _| {
            let file = line.rows.first().and_then(|row| row.file.as_ref());
            file.expect("a file by its name").beside.clone()
        })
    };

    assert_eq!(ask("pipes.study", cx), std::slice::from_ref(&pipes_name));
    close(cx);
    keep_off(&pipes, true, cx);
    assert!(
        !ask("pipes.study", cx).contains(&pipes_name),
        "its study file quotes it"
    );
    close(cx);

    assert_eq!(
        ask("pipes", cx),
        std::slice::from_ref(&pipes_name),
        "the name is found"
    );
    assert_eq!(beside(cx), None);
    close(cx);

    assert_eq!(ask("pipes:5", cx), std::slice::from_ref(&pipes_name));
    assert_eq!(beside(cx), None, "no line of it is offered");
    let was = before(&pipes, cx);
    press("enter", cx);
    wait(1000, cx);
    assert!(desk.line(cx).is_none(), "it is opened");
    assert_eq!(before(&pipes, cx).cursor, was.cursor);

    // Another note that has the name in it does not stand in its place.
    desk.open_note(cx).await;
    let plan = Path::new(path!("/course/Plan.md"));
    let words = "# Plan\n\nThe pipes come after the walls.\n";
    desk.file_system.insert_file(plan, words.into()).await;
    wait(3000, cx);
    assert_eq!(ask("pipes", cx), [pipes_name.as_str(), "Plan"]);
    press("enter", cx);
    wait(1000, cx);
    let shown = desk.workspace.read_with(cx, |workspace, cx| {
        workspace.active_item_as::<Editor>(cx).expect("a note")
    });
    assert_eq!(shown, pipes, "it opens where its cover is");

    desk.open_note(cx).await;
    keep_off(&pipes, false, cx);
    ask("pipes:5", cx);
    assert_eq!(beside(cx), Some("line 5".into()));
}

/// The preview of a find has no edge of a column to put a number at, so it draws it beside the
/// formula, and the formula is not made smaller to have them in the room of one without.
#[gpui::test]
async fn test_a_found_formula_is_shown_with_its_number(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    for (name, words, formula) in [
        ("Plain", "The quince ratio is", r"r = \frac{a}{b}"),
        (
            "Numbered",
            "The walnut ratio is",
            r"r = \frac{a}{b} \tag{7}",
        ),
    ] {
        let text = format!("# {name}\n\n{words}\n\n$$\n{formula}\n$$\n");
        desk.file_system
            .insert_file(format!("{}/{name}.md", path!("/course")), text.into())
            .await;
    }
    desk.open_note(cx).await;
    let mut shown = |typed: &str| {
        open_line(cx);
        cx.simulate_input(typed);
        wait(1500, cx);
        let formula = cx.debug_bounds("mdlp-found-formula").expect("a formula");
        press("escape", cx);
        wait(700, cx);
        formula.size
    };
    let plain = shown("quince ratio");
    let numbered = shown("walnut ratio");
    assert_eq!(numbered.height, plain.height);
    assert!(
        numbered.width > plain.width + plain.height,
        "{numbered:?} and {plain:?}"
    );
}

#[gpui::test]
async fn test_a_file_that_is_no_note(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    for (name, text) in [
        ("zeppelin list.txt", "one\ntwo\nthree\nfour\n".into()),
        ("zeppelin old.dat", vec![0, 159, 146, 150]),
    ] {
        let path = Path::new(path!("/course/Heat")).join(name);
        desk.file_system.insert_file(path, text).await;
    }
    wait(3000, cx);
    let note = desk.open_note(cx).await;
    let was = before(&note, cx);

    open_line(cx);
    cx.simulate_input("zeppelin");
    wait(100, cx);
    // A file is there at once, and a new note is offered only when the word seems to be whole.
    let files = ["zeppelin list", "zeppelin old"];
    assert_eq!(desk.found(cx), files);
    press("down", cx);
    wait(700, cx);
    assert_eq!(desk.found(cx), [files[0], files[1], "new: zeppelin"]);
    assert_eq!(desk.foot(cx), "");
    let chosen = desk.line(cx).expect("the line is open");
    assert_eq!(chosen.read_with(cx, |line, _| line.chosen), 1);

    // To a line of it.
    press("secondary-a backspace", cx);
    cx.simulate_input("zep lis:3:2");
    press("enter", cx);
    wait(700, cx);
    assert!(desk.line(cx).is_none());
    let text = desk.workspace.read_with(cx, |workspace, cx| {
        workspace.active_item_as::<Editor>(cx).expect("a text")
    });
    assert_ne!(text, note);
    let there = before(&text, cx);
    assert!(there.is_focused);
    assert_eq!(there.cursor, TextPoint::new(2, 1));
    assert_eq!(before(&note, cx).text, was.text);

    // The way back leads to both, and not to where one is.
    open_line(cx);
    assert_eq!(desk.found(cx), ["Kiln"]);
    press("enter", cx);
    wait(700, cx);
    assert_eq!(before(&note, cx), was);
    open_line(cx);
    assert_eq!(desk.found(cx), ["zeppelin list"]);

    // What Suzuri cannot show is told in its place, as it always is.
    cx.simulate_input("zeppelin");
    wait(100, cx);
    assert_eq!(desk.found(cx), ["zeppelin list", "zeppelin old"]);
    press("down", cx);
    press("enter", cx);
    wait(1000, cx);
    assert!(desk.line(cx).is_none());
    let open = desk
        .workspace
        .read_with(cx, |workspace, cx| open_file(workspace, cx));
    let open = open.expect("something is open");
    assert!(open.ends_with("Heat/zeppelin old.dat"), "{open:?}");
    assert_eq!(before(&note, cx).text, was.text);

    // What was open comes first.
    open_line(cx);
    cx.simulate_input("zeppelin");
    wait(100, cx);
    assert_eq!(desk.found(cx), ["zeppelin old", "zeppelin list"]);
}

#[gpui::test]
async fn test_a_picture_opens_as_it_does_elsewhere(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(4, 3, image::Rgba([200, 30, 30, 255]))
        .write_to(&mut png, image::ImageFormat::Png)
        .expect("it is a picture");
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="3"></svg>"#;
    for (name, content) in [
        ("zeppelin.png", png.into_inner()),
        ("airship.svg", svg.into()),
    ] {
        let path = Path::new(path!("/course/Heat")).join(name);
        desk.file_system.insert_file(path, content).await;
    }
    wait(3000, cx);
    desk.open_note(cx).await;
    // A drawing in letters opens as these, as it does from the finder and from the list of files.
    for (typed, name, is_picture) in [
        ("zeppelin", "Heat/zeppelin.png", true),
        ("airship", "Heat/airship.svg", false),
    ] {
        open_line(cx);
        cx.simulate_input(typed);
        press("enter", cx);
        wait(700, cx);
        assert!(desk.line(cx).is_none());
        cx.update(|window, cx| {
            let workspace = desk.workspace.read(cx);
            let open = open_file(workspace, cx).expect("something is open");
            assert!(open.ends_with(name), "{open:?}");
            let picture = workspace.active_item_as::<image_viewer::ImageView>(cx);
            assert_eq!(picture.is_some(), is_picture, "{name}");
            let item = workspace.active_item(cx).expect("something is open");
            assert!(item.item_focus_handle(cx).contains_focused(window, cx));
        });
    }
}

#[gpui::test]
async fn test_control_and_enter_open_it_beside(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let long = (1..200).map(|line| format!("Line {line}.\n\n"));
    let long = long.collect::<String>() + "The zeppelin is light.\n\nThe end.\n";
    for (name, text) in [
        ("Long.md", long.as_str()),
        ("masts.txt", "one\ntwo\nthree\n"),
    ] {
        let path = Path::new(path!("/course/Heat")).join(name);
        desk.file_system.insert_file(path, text.into()).await;
    }
    wait(3000, cx);
    let note = desk.open_note(cx).await;
    let was = before(&note, cx);
    let panes = |cx: &mut VisualTestContext| {
        desk.workspace
            .read_with(cx, |workspace, _| workspace.panes().len())
    };
    let open = |cx: &mut VisualTestContext| {
        desk.workspace.read_with(cx, |workspace, cx| {
            workspace.active_item_as::<Editor>(cx).expect("a text")
        })
    };

    // A place in a note.
    open_line(cx);
    cx.simulate_input("zeppelin");
    wait(700, cx);
    press("secondary-enter", cx);
    wait(3000, cx);
    assert!(desk.line(cx).is_none());
    assert_eq!(panes(cx), 2);
    let there = open(cx);
    assert_ne!(there, note);
    cx.update(|window, cx| {
        assert!(there.focus_handle(cx).is_focused(window));
        let place = there.read(cx).selections.newest_anchor().head();
        let snapshot = there.read(cx).buffer().read(cx).snapshot(cx);
        let start = place.to_offset(&snapshot).0;
        assert!(there.read(cx).text(cx)[start..].starts_with("The zeppelin"));
        let line = markdown_live_preview::drawn_line(&there, place, window, cx);
        let line = line.expect("it is in sight");
        let page = there.read(cx).drawn_text().expect("it is drawn").bounds();
        assert!(line.top() > page.top() && line.bottom() < page.bottom());
        let left = note.read(cx).drawn_text().expect("it is drawn").bounds();
        assert!(left.right() <= page.left(), "it is at the right");
    });
    let after = before(&note, cx);
    assert_eq!((&after.text, after.cursor), (&was.text, was.cursor));
    assert_eq!(after.scrolled, was.scrolled);
    // The page is closed again.
    let line_at = |row, cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            let snapshot = note.read(cx).buffer().read(cx).snapshot(cx);
            let place = snapshot.anchor_before(TextPoint::new(row, 0));
            markdown_live_preview::drawn_line(&note, place, window, cx).expect("it is drawn")
        })
    };
    let (above, below) = (line_at(0, cx), line_at(8, cx));
    assert!(below.top() - above.top() < px(330.), "{above:?} {below:?}");

    // A file, and a line of it, before there is an answer.
    open_line(cx);
    cx.simulate_input("masts:2");
    cx.simulate_keystrokes("secondary-enter");
    wait(1000, cx);
    assert_eq!(panes(cx), 3);
    let text = open(cx);
    assert_eq!(before(&text, cx).text, "one\ntwo\nthree\n");
    assert_eq!(before(&text, cx).cursor, TextPoint::new(1, 0));

    // A wish is granted as it is by Enter.
    desk.open_note(cx).await;
    let note = open(cx);
    let width = before(&note, cx).width;
    let letters = before(&note, cx).letters;
    open_line(cx);
    cx.simulate_input("larger letters");
    wait(300, cx);
    press("secondary-enter", cx);
    wait(300, cx);
    assert!(before(&note, cx).letters > letters);
    press("escape", cx);
    wait(700, cx);
    assert_eq!(before(&note, cx).letters, letters);
    assert_eq!(before(&note, cx).width, width);
    assert_eq!(panes(cx), 3);
}

/// "closed" ends like "close" and "close" alike once endings are cut, and Enter closed the note.
#[gpui::test]
async fn test_enter_does_no_command_for_another_form_of_its_word(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let path = Path::new(path!("/course/Heat/closed.md"));
    desk.file_system
        .insert_file(path, "# closed\n\nA valve.\n".into())
        .await;
    wait(3000, cx);
    let note = desk.open_note(cx).await;

    open_line(cx);
    cx.simulate_input("closed");
    // At once, before anything that was asked for is there.
    press("enter", cx);
    wait(1500, cx);
    let open = desk.workspace.read_with(cx, |workspace, cx| {
        let editors = workspace.items_of_type::<Editor>(cx).collect::<Vec<_>>();
        let active = workspace.active_item_as::<Editor>(cx).expect("a note");
        (editors, active)
    });
    assert!(open.0.contains(&note), "the note that was open stays");
    assert_eq!(
        open.1.read_with(cx, |note, cx| note.text(cx)),
        "# closed\n\nA valve.\n"
    );
}

/// A paragraph in two versions has room opened under it, which the line takes for itself.
#[gpui::test]
async fn test_escape_gives_back_the_room_that_was_open(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let note = desk.open_note(cx).await;
    let room = note.update(cx, |note, cx| {
        let text = note.buffer().read(cx).snapshot(cx);
        let room = Some((
            text.anchor_before(MultiBufferOffset(text.len().0)),
            px(1500.),
        ));
        note.set_opening(room, cx);
        room
    });
    wait(100, cx);
    // Far down, where there is nothing but the room.
    note.update_in(cx, |note, window, cx| {
        note.set_scroll_position(point(0., 30.), window, cx)
    });
    wait(100, cx);
    let was = before(&note, cx);
    assert!(was.scrolled.y > 8., "{was:?}");
    for _ in 0..2 {
        open_line(cx);
        press("escape", cx);
        wait(600, cx);
        assert_eq!(note.update(cx, |note, cx| note.opening(cx)), room);
        assert_eq!(before(&note, cx).scrolled, was.scrolled);
    }
}

#[gpui::test]
async fn test_help_opens_narrows_and_goes(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    open_at(&desk, path!("/course/Fluids/Pipes.md"), cx).await;
    let note = desk.open_note(cx).await;
    let was = before(&note, cx);

    open_line(cx);
    assert!(desk.foot(cx).contains("? for help."), "{}", desk.foot(cx));
    assert_eq!(desk.found(cx), ["Pipes"]);

    cx.simulate_input("?");
    wait(40, cx);
    let line = desk.line(cx).expect("the line is open");
    let all = line.read_with(cx, |line, _| line.help_items());
    assert!(all.len() > 5, "first list is there within 40 ms");

    cx.simulate_input(" lamp");
    wait(40, cx);
    let narrowed = line.read_with(cx, |line, _| line.help_items());
    assert!(!narrowed.is_empty() && narrowed.len() < all.len());
    assert_eq!(narrowed[0].word, "lamp");

    // Backspace widens back to the first list.
    for _ in 0..5 {
        press("backspace", cx);
    }
    let widened = line.read_with(cx, |line, _| line.help_items());
    assert_eq!(widened.len(), all.len());

    // `? xyz` with no hit offers no new note and tells why.
    cx.simulate_input(" xyz");
    wait(100, cx);
    assert!(desk.found(cx).is_empty());
    assert_eq!(desk.foot(cx), "There is no word for “xyz” here.");
    for _ in 0..4 {
        press("backspace", cx);
    }

    // Removing `?` brings the last places back.
    press("backspace", cx);
    assert_eq!(desk.found(cx), ["Pipes"]);

    // `help xyz` without a hit falls back to searching the notes.
    cx.simulate_input("help hoop");
    wait(700, cx);
    assert_eq!(desk.found(cx).first().map(String::as_str), Some("Tanks"));

    press("escape", cx);
    wait(700, cx);
    assert!(desk.line(cx).is_none());
    assert_eq!(before(&note, cx), was);
}

#[gpui::test]
async fn test_looking_for_a_word_does_nothing(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let note = desk.open_note(cx).await;
    let was = before(&note, cx);
    open_line(cx);

    for query in ["? night", "? wider", "? cover"] {
        press("secondary-a backspace", cx);
        for letter in query.chars() {
            cx.simulate_input(&letter.to_string());
            wait(20, cx);
            let now = before(&note, cx);
            assert_eq!(now.is_light, was.is_light, "{query}");
            assert_eq!(now.width, was.width, "{query}");
            assert_eq!(now.is_covered, was.is_covered, "{query}");
        }
        wait(400, cx);
        let now = before(&note, cx);
        assert_eq!(now.is_light, was.is_light, "{query}");
        assert_eq!(now.width, was.width, "{query}");
        assert_eq!(now.is_covered, was.is_covered, "{query}");
    }

    press("escape", cx);
    wait(700, cx);
    assert_eq!(before(&note, cx), was);
}

#[gpui::test]
async fn test_enter_in_the_help_does_it(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let note = desk.open_note(cx).await;
    let outline_calls = std::rc::Rc::new(std::cell::Cell::new(0));
    desk.workspace.update(cx, |workspace, _| {
        let calls = outline_calls.clone();
        workspace.register_action(move |_, _: &zed_actions::outline::ToggleOutline, _, _| {
            calls.set(calls.get() + 1);
        });
    });
    let was = before(&note, cx);

    open_line(cx);
    cx.simulate_input("? wider");
    wait(60, cx);
    press("enter", cx);
    wait(700, cx);
    assert!(desk.line(cx).is_none());
    assert!(before(&note, cx).width > was.width);
    let settings = desk
        .file_system
        .load(paths::settings_file())
        .await
        .expect("settings written");
    assert!(settings.contains("column_width"));

    open_line(cx);
    cx.simulate_input("? contents");
    wait(60, cx);
    press("enter", cx);
    wait(200, cx);
    assert_eq!(desk.found(cx), ["# Kiln"]);
    assert_eq!(outline_calls.get(), 0);
}

#[gpui::test]
async fn test_help_stays_while_the_notes_are_read(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.open_note(cx).await;
    open_line(cx);
    cx.simulate_input("?");
    wait(40, cx);
    let line = desk.line(cx).expect("the line is open");
    let before_keys: Vec<RowKey> = line.read_with(cx, |line, _| {
        line.rows.iter().map(|r| r.key.clone()).collect()
    });
    assert!(!before_keys.is_empty());

    // The reader announces a change while help is open.
    desk.file_system
        .insert_file(path!("/course/Fresh.md"), "# Fresh\n\nNew note.\n".into())
        .await;
    line.update(cx, |line, cx| {
        line.reader.update(cx, |_, cx| cx.notify());
    });
    wait(600, cx);
    let after_keys: Vec<RowKey> = line.read_with(cx, |line, _| {
        line.rows.iter().map(|r| r.key.clone()).collect()
    });
    assert_eq!(after_keys, before_keys);
}

#[gpui::test]
async fn test_help_begins_at_what_can_be_done(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.open_note(cx).await;
    open_line(cx);
    cx.simulate_input("?");
    wait(60, cx);
    let line = desk.line(cx).expect("the line is open");
    line.read_with(cx, |line, _| {
        let items = line.help_items();
        let first = items.iter().position(|item| item.why_not.is_none());
        assert_eq!(Some(line.chosen), first);
        assert!(items.iter().any(|item| item.why_not.is_some()));
    });
    assert_eq!(desk.foot(cx), "Enter does it. ↓ shows the rest.");
}

fn turn_wheel(at: gpui::Point<Pixels>, by: Pixels, cx: &mut VisualTestContext) {
    cx.simulate_event(gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Pixels(point(px(0.), by)),
        ..Default::default()
    });
    wait(300, cx);
}

fn click_on(selector: &'static str, cx: &mut VisualTestContext) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is not drawn"));
    cx.simulate_mouse_move(bounds.center(), None, Modifiers::none());
    cx.simulate_click(bounds.center(), Modifiers::none());
    wait(300, cx);
}

#[gpui::test]
async fn test_the_wheel_goes_through_the_help(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let note = desk.open_note(cx).await;
    let was = before(&note, cx);
    open_line(cx);
    cx.simulate_input("?");
    wait(700, cx);
    let line = desk.line(cx).expect("the line is open");
    let shown = |cx: &mut VisualTestContext| {
        line.read_with(cx, |line, _| {
            assert!((line.first..line.first + line.fitting).contains(&line.chosen));
            (line.first, line.first + line.fitting, line.rows.len())
        })
    };
    let (first, end, count) = shown(cx);
    assert_eq!(first, 0);
    assert!(end < count, "not all of it fits");

    let row = cx.debug_bounds("the-line-row-3").expect("a row");
    turn_wheel(row.center(), px(-60.), cx);
    let (first, ..) = shown(cx);
    assert!((1..5).contains(&first), "{first}");
    // Between two rows too, and to the end.
    let next = cx.debug_bounds("the-line-row-6").expect("a row");
    turn_wheel(point(next.center().x, next.top() - px(1.)), px(-90.), cx);
    assert!(shown(cx).0 > first);
    for _ in 0..30 {
        turn_wheel(row.center(), px(-120.), cx);
    }
    let (_, end, _) = shown(cx);
    assert_eq!(end, count);
    for _ in 0..30 {
        turn_wheel(row.center(), px(120.), cx);
    }
    assert_eq!(shown(cx).0, 0);
    press("escape", cx);
    wait(600, cx);
    assert_eq!(before(&note, cx), was);
}

#[gpui::test]
async fn test_a_click_on_a_hint_does_what_it_says(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.open_note(cx).await;
    open_line(cx);
    let at = cx
        .debug_bounds("the-line-hint-Help")
        .expect("a hint")
        .center();
    let (left, none) = (gpui::MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_down(at, left, none);
    cx.simulate_mouse_up(at + point(px(3.), px(3.)), left, none);
    wait(300, cx);
    let line = desk.line(cx).expect("the line stays open");
    assert_eq!(
        line.read_with(cx, |line, cx| line.text(cx)),
        "",
        "a drag types nothing"
    );
    click_on("the-line-hint-Help", cx);
    assert_eq!(line.read_with(cx, |line, cx| line.text(cx)), "?");
    assert_eq!(desk.foot(cx), "Enter does it. ↓ shows the rest.");

    let last_shown = line.read_with(cx, |line, _| line.first + line.fitting);
    click_on("the-line-hint-Down", cx);
    assert!(desk.line(cx).is_some(), "the line stays open");
    line.read_with(cx, |line, _| {
        assert!(line.first + line.fitting > last_shown);
    });
    // Beside the words is not beside the line.
    let foot = cx.debug_bounds(FOOT).expect("a foot");
    cx.simulate_click(foot.origin + point(px(5.), px(5.)), Modifiers::none());
    wait(300, cx);
    assert!(desk.line(cx).is_some());

    press("secondary-a backspace", cx);
    cx.simulate_input("? contents");
    wait(100, cx);
    click_on("the-line-hint-Enter", cx);
    assert_eq!(desk.found(cx), ["# Kiln"]);
}

/// Who has only the mouse finds the line in the menu of the note.
#[gpui::test]
async fn test_the_menu_of_a_note_opens_the_line(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let note = desk.open_note(cx).await;
    let page = note.read_with(cx, |note, _| note.drawn_text().expect("drawn").bounds());
    cx.simulate_mouse_down(page.center(), gpui::MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(page.center(), gpui::MouseButton::Right, Modifiers::none());
    wait(100, cx);
    click_on("MENU_ITEM-Find or Do…", cx);
    wait(700, cx);
    assert!(desk.line(cx).is_some());
    cx.simulate_input("hoop stress");
    wait(700, cx);
    assert_eq!(desk.found(cx).first().map(String::as_str), Some("Tanks"));
}

/// So does who came to read a PDF.
#[gpui::test]
async fn test_the_menu_of_a_pdf_opens_the_line(cx: &mut TestAppContext) {
    // Its pages are drawn on a thread of their own.
    cx.executor().allow_parking();
    let (desk, cx) = Desk::with(cx, pdf_viewer::init).await;
    // The bytes of a PDF are read from the disk itself.
    let directory = tempfile::tempdir().expect("a temp dir");
    let path = directory.path().join("Kilns.pdf");
    let sheet = crate::reach::invented::sheet();
    std::fs::write(&path, &sheet).expect("the PDF is written");
    desk.file_system
        .insert_tree(directory.path(), serde_json::json!({}))
        .await;
    desk.file_system.insert_file(&path, sheet).await;
    desk.workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.open_abs_path(path, OpenOptions::default(), window, cx)
        })
        .await
        .expect("the PDF opens");
    wait(300, cx);
    // The page is longer than the window.
    let page = cx.debug_bounds("pdf-page-0").expect("the PDF is drawn");
    let at = page.origin + point(px(100.), px(100.));
    cx.simulate_mouse_down(at, gpui::MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, gpui::MouseButton::Right, Modifiers::none());
    wait(100, cx);
    assert!(cx.debug_bounds("MENU_ITEM-Copy").is_none(), "none selected");
    click_on("MENU_ITEM-Find or Do…", cx);
    wait(700, cx);
    assert!(desk.line(cx).is_some());
    cx.simulate_input("hoop stress");
    wait(700, cx);
    assert_eq!(desk.found(cx).first().map(String::as_str), Some("Tanks"));
}

#[gpui::test]
async fn test_help_says_why_not(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let note = desk.open_note(cx).await;
    let asked = std::rc::Rc::new(std::cell::Cell::new(0));
    desk.workspace.update(cx, |workspace, _| {
        let (note, asked) = (note.clone(), asked.clone());
        workspace.register_action_renderer(move |div, _, _, cx| {
            let asked = asked.clone();
            div.when(is_reading(note.read(cx)), |div| {
                div.on_action(move |_: &AnExam, _, _| asked.set(asked.get() + 1))
            })
        });
    });

    open_line(cx);
    cx.simulate_input("? exam");
    wait(60, cx);
    assert_eq!(desk.foot(cx), "Only in reading view.");
    press("enter", cx);
    wait(200, cx);
    assert!(desk.line(cx).is_some(), "line stays open");
    assert_eq!(asked.get(), 0, "exam did not start");
    assert_eq!(desk.foot(cx), "Only in reading view.");
}

#[gpui::test]
async fn test_help_fits_a_narrow_window(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let _note = desk.open_note(cx).await;
    cx.update(|_, cx| {
        cx.set_reduce_motion(true);
        theme_settings::adjust_buffer_font_size(cx, |_| px(48.));
    });
    wait(100, cx);

    for width in [700., 420., 360.] {
        cx.simulate_resize(size(px(width), px(700.)));
        wait(100, cx);
        open_line(cx);
        cx.simulate_input("?");
        wait(60, cx);

        let line = desk.line(cx).expect("the line is open");
        let (page, column) =
            cx.update(|window, cx| line.read(cx).place(window, cx).expect("line has a page"));
        assert!(column.width <= page.size.width + px(0.5), "width {width}");

        for step in 0..=30 {
            let (first, fitting, chosen) =
                line.read_with(cx, |line, _| (line.first, line.fitting, line.chosen));
            assert!(
                chosen >= first && chosen < first + fitting,
                "chosen {chosen} in {first}..{} at width {width}, step {step}",
                first + fitting
            );
            for selector in [HELP_WORD, HELP_SENTENCE, HELP_KEY] {
                if let Some(bounds) = cx.debug_bounds(selector) {
                    assert!(
                        bounds.left() >= column.left - px(0.5)
                            && bounds.right() <= column.left + column.width + px(0.5),
                        "{selector} {bounds:?} exceeds column {:?} at width {width}, step {step}",
                        (column.left, column.left + column.width)
                    );
                }
            }
            let chosen_bounds = cx.debug_bounds(CHOSEN_ROW).expect("chosen row is drawn");
            assert!(
                chosen_bounds.top() >= page.top() - px(0.5)
                    && chosen_bounds.bottom() <= page.bottom() + px(0.5),
                "chosen row {chosen_bounds:?} clipped in {page:?} at width {width}, step {step}"
            );
            if step < 30 {
                press("down", cx);
            }
        }

        press("escape", cx);
        wait(100, cx);
        assert!(desk.line(cx).is_none());
    }
}

const DERIVATION: &str = "# Derivation\n\n\
    Start with the beam.\n\n\
    $$\n\
    \\begin{aligned}\n\
    a &= 1 \\\\\n\
    b &= 2 \\\\\n\
    c &= 3 \\\\\n\
    d &= 4\n\
    \\end{aligned}\n\
    $$\n\n\
    First paragraph after the formula.\n\n\
    Second paragraph after the formula.\n\n\
    Third paragraph after the formula.\n\n\
    Fourth paragraph after the formula.\n\n\
    Fifth paragraph after the formula.\n";

fn first_covered_line(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Option<String> {
    note.update(cx, |note, cx| {
        let row = covered_from(note, cx)?.row as usize;
        note.text(cx).lines().nth(row).map(str::to_string)
    })
}

fn chosen_text(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Option<String> {
    note.read_with(cx, |note, cx| {
        let row = chosen_row(note)?;
        let snapshot = note.buffer().read(cx).snapshot(cx);
        Some(snapshot.text_for_range(row.range.clone()).collect())
    })
}

fn choose_text(note: &Entity<Editor>, needle: &str, cx: &mut VisualTestContext) {
    let range = note.read_with(cx, |note, cx| {
        let snapshot = note.buffer().read(cx).snapshot(cx);
        let start = snapshot.text().find(needle).expect("text in note");
        let start = snapshot.anchor_after(MultiBufferOffset(start));
        start..start
    });
    let chosen = cx.update(|window, cx| choose_row(note, range, window, cx));
    assert!(chosen, "could not choose {needle}");
    wait(200, cx);
}

#[gpui::test]
async fn test_cover_covers_below_the_chosen_row(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let path = path!("/course/Derivation.md");
    desk.file_system
        .insert_file(Path::new(path), DERIVATION.into())
        .await;
    let note = open_at(&desk, path, cx).await;
    cx.dispatch_action(ToggleReadingMode);
    wait(300, cx);
    assert!(note.read_with(cx, |note, _| is_reading(note)));

    choose_text(&note, "b &= 2", cx);
    assert!(chosen_text(&note, cx).is_some_and(|text| text.contains("b &= 2")));
    let was = before(&note, cx);

    // Opening the line and pressing Escape keeps the choice and gives the page back.
    open_line(cx);
    press("escape", cx);
    wait(700, cx);
    assert!(desk.line(cx).is_none());
    assert_eq!(before(&note, cx), was);
    assert!(chosen_text(&note, cx).is_some_and(|text| text.contains("b &= 2")));

    // Typing "cover" previews covering rows 3 and 4; typing on takes it back and keeps the choice.
    open_line(cx);
    cx.simulate_input("cover");
    wait(400, cx);
    assert!(
        first_covered_line(&note, cx).is_some_and(|line| line.contains("c &= 3")),
        "{:?}",
        first_covered_line(&note, cx)
    );
    assert_eq!(
        note.update(cx, |note, cx| covered_formula(note, cx).and_then(|f| f.row)),
        Some(2)
    );
    cx.simulate_input(" plate");
    wait(400, cx);
    assert_eq!(first_covered_line(&note, cx), None);
    press("escape", cx);
    wait(700, cx);
    assert!(desk.line(cx).is_none());
    assert_eq!(before(&note, cx), was);
    assert!(chosen_text(&note, cx).is_some_and(|text| text.contains("b &= 2")));

    // Escape directly while "cover" is shown uncovers and keeps the choice (also without motion).
    for reduce_motion in [false, true] {
        cx.update(|_, cx| cx.set_reduce_motion(reduce_motion));
        open_line(cx);
        cx.simulate_input("cover");
        wait(400, cx);
        assert!(
            first_covered_line(&note, cx).is_some_and(|line| line.contains("c &= 3")),
            "reduce_motion={reduce_motion}"
        );
        press("escape", cx);
        wait(700, cx);
        assert!(desk.line(cx).is_none());
        assert_eq!(before(&note, cx), was, "reduce_motion={reduce_motion}");
        assert!(
            chosen_text(&note, cx).is_some_and(|text| text.contains("b &= 2")),
            "reduce_motion={reduce_motion}"
        );
    }
    cx.update(|_, cx| cx.set_reduce_motion(false));

    // Confirming "cover" keeps rows 3 and 4 covered and lets go of the chosen row.
    open_line(cx);
    cx.simulate_input("cover");
    wait(400, cx);
    press("enter", cx);
    wait(700, cx);
    assert!(desk.line(cx).is_none());
    assert!(first_covered_line(&note, cx).is_some_and(|line| line.contains("c &= 3")));
    assert_eq!(
        note.update(cx, |note, cx| covered_formula(note, cx).and_then(|f| f.row)),
        Some(2)
    );
    assert_eq!(chosen_text(&note, cx), None);

    // Down uncovers row 3.
    press("down", cx);
    assert!(first_covered_line(&note, cx).is_some_and(|line| line.contains("d &= 4")));

    // Uncover, choose row 2 again, and confirm "cover" through `? cover`.
    open_line(cx);
    cx.simulate_input("uncover");
    press("enter", cx);
    wait(500, cx);
    assert_eq!(first_covered_line(&note, cx), None);

    choose_text(&note, "b &= 2", cx);
    open_line(cx);
    cx.simulate_input("? cover");
    wait(60, cx);
    press("enter", cx);
    wait(700, cx);
    assert!(desk.line(cx).is_none());
    assert!(first_covered_line(&note, cx).is_some_and(|line| line.contains("c &= 3")));
    assert_eq!(chosen_text(&note, cx), None);
}

#[gpui::test]
async fn test_cover_without_a_choice_is_as_before(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let path = path!("/course/Derivation.md");
    desk.file_system
        .insert_file(Path::new(path), DERIVATION.into())
        .await;
    let note = open_at(&desk, path, cx).await;
    cx.dispatch_action(ToggleReadingMode);
    wait(300, cx);
    assert_eq!(chosen_text(&note, cx), None);

    // Without a choice, "cover" covers below what stands at 40% of the page height.
    open_line(cx);
    cx.simulate_input("cover");
    wait(400, cx);
    let without_choice = first_covered_line(&note, cx).expect("something is covered");
    assert!(
        !without_choice.contains("b &= 2"),
        "not row 2: {without_choice}"
    );
    press("escape", cx);
    wait(700, cx);
    assert_eq!(first_covered_line(&note, cx), None);

    // Pointing at row 1 without choosing it does not change where "cover" covers.
    let row_1 = cx.update(|_, cx| {
        let snapshot = note.read(cx).buffer().read(cx).snapshot(cx);
        let start = snapshot.text().find("a &= 1").expect("row 1");
        let start = snapshot.anchor_after(MultiBufferOffset(start));
        let thing = thing_containing(&note, start..start, cx).expect("row 1 thing");
        bounds_of(&note, &thing, cx).expect("row 1 drawn")
    });
    cx.simulate_mouse_move(row_1.center(), None, Modifiers::none());
    wait(100, cx);
    let meant = cx.update(|window, cx| row_meant(&note, window, cx));
    assert_eq!(meant.map(|meant| meant.by), Some(MeantBy::Pointer));

    open_line(cx);
    cx.simulate_input("cover");
    wait(400, cx);
    assert_eq!(first_covered_line(&note, cx), Some(without_choice));
    press("escape", cx);
    wait(700, cx);
    assert_eq!(first_covered_line(&note, cx), None);
}

const EXCHANGER: &str = "# Heat exchanger\n\n\
    ## Step 1: Inlet\n\n\
    The fluid enters at temperature $T_0$.\n\n\
    ## Step 2: Thermal balance\n\n\
    Balance the enthalpy along the shell.\n\n\
    ## Step 3: Wombat derivation\n\n\
    The hidden word is quasar.\n\n\
    ## Step 4: Final check\n\n\
    Verify the outlet temperature.\n";
const EXCHANGER_PATH: &str = path!("/course/Exchanger.md");

/// The range of `note` from `from` up to `to`.
fn between(
    note: &Entity<Editor>,
    from: &str,
    to: &str,
    cx: &mut VisualTestContext,
) -> Range<Anchor> {
    note.read_with(cx, |note, cx| {
        let snapshot = note.buffer().read(cx).snapshot(cx);
        let text = snapshot.text();
        let start = text.find(from).expect("from");
        let end = text.find(to).expect("to");
        snapshot.anchor_after(MultiBufferOffset(start))
            ..snapshot.anchor_before(MultiBufferOffset(end))
    })
}

fn ask(desk: &Desk, typed: &str, cx: &mut VisualTestContext) -> Vec<String> {
    open_line(cx);
    cx.simulate_input(typed);
    wait(1500, cx);
    desk.found(cx)
}

fn close(cx: &mut VisualTestContext) {
    press("escape", cx);
    wait(700, cx);
}

/// Whether there is a note of this name, as a file or only on the page.
async fn is_made(desk: &Desk, name: &str, cx: &mut VisualTestContext) -> bool {
    let name = format!("{name}.md");
    let is_open = desk.workspace.read_with(cx, |workspace, cx| {
        open_file(workspace, cx).is_some_and(|open| open.ends_with(&name))
    });
    let path = Path::new(path!("/course")).join(name);
    is_open || desk.file_system.is_file(&path).await
}

/// The text of `note` from the cursor on.
fn from_cursor(note: &Entity<Editor>, cx: &mut VisualTestContext) -> String {
    note.read_with(cx, |note, cx| {
        let snapshot = note.buffer().read(cx).snapshot(cx);
        let cursor = note.selections.newest_anchor().head().to_offset(&snapshot);
        note.text(cx)[cursor.0..].to_string()
    })
}

async fn covered_exchanger(
    cx: &mut TestAppContext,
) -> (Desk, Entity<Editor>, &mut VisualTestContext) {
    let (desk, cx) = Desk::new(cx).await;
    let file_system = &desk.file_system;
    file_system
        .insert_file(Path::new(EXCHANGER_PATH), EXCHANGER.into())
        .await;
    // Another note has the same words in a shorter heading: the open note still comes first.
    let other = "# Other\n\n## Step 2\n\nSomething else.\n";
    file_system
        .insert_file(Path::new(path!("/course/Other.md")), other.into())
        .await;
    wait(3000, cx);
    let note = open_at(&desk, EXCHANGER_PATH, cx).await;
    cx.dispatch_action(ToggleReadingMode);
    wait(300, cx);
    (desk, note, cx)
}

#[gpui::test]
async fn test_a_covered_note_is_searched_by_the_headings_that_show(cx: &mut TestAppContext) {
    let (desk, note, cx) = covered_exchanger(cx).await;
    // As in an exam: a part is off the page, its heading with it.
    let off = between(&note, "## Step 3", "## Step 4", cx);
    note.update_in(cx, |note, window, cx| {
        lay_cover(
            note,
            CoverOf::Exam,
            Cover::parts(vec![off], vec![]),
            window,
            cx,
        )
    });
    wait(100, cx);

    let found = ask(&desk, "step 2", cx);
    assert_eq!(
        found.first().map(String::as_str),
        Some("Exchanger"),
        "{found:?}"
    );
    press("enter", cx);
    wait(2000, cx);
    assert!(desk.line(cx).is_none());
    assert!(from_cursor(&note, cx).starts_with("## Step 2: Thermal balance"));

    // Neither a word under the cover nor a heading there is found, or said to be anywhere.
    for typed in ["quasar", "wombat"] {
        assert_eq!(ask(&desk, typed, cx), [format!("new: {typed}")]);
        assert_eq!(
            desk.foot(cx),
            "A part of this note is covered. ↓ to begin a new note."
        );
        press("enter", cx);
        wait(400, cx);
        press("enter", cx);
        wait(400, cx);
        assert!(desk.line(cx).is_some() && !is_made(&desk, typed, cx).await);
        close(cx);
    }
    assert!(!ask(&desk, "step 3", cx).contains(&"Exchanger".to_string()));
    assert!(desk.foot(cx).starts_with("A part of this note is covered."));
    close(cx);

    // Down chooses the offer, and a letter more takes the choice back.
    ask(&desk, "quasa", cx);
    press("down", cx);
    cx.simulate_input("r");
    wait(1500, cx);
    press("enter", cx);
    wait(400, cx);
    assert!(desk.line(cx).is_some() && !is_made(&desk, "quasar", cx).await);
    press("down", cx);
    press("enter", cx);
    wait(2000, cx);
    assert!(desk.line(cx).is_none() && is_made(&desk, "quasar", cx).await);
}

/// The same where the offer stands under a file, so that typing on has a row to go back to.
#[gpui::test]
async fn test_a_letter_more_leaves_the_offer_of_a_new_note(cx: &mut TestAppContext) {
    let (desk, note, cx) = covered_exchanger(cx).await;
    desk.file_system
        .insert_file(Path::new(path!("/course/quasar list.txt")), "one\n".into())
        .await;
    wait(3000, cx);
    let off = between(&note, "## Step 3", "## Step 4", cx);
    note.update_in(cx, |note, window, cx| {
        lay_cover(
            note,
            CoverOf::Exam,
            Cover::parts(vec![off], vec![]),
            window,
            cx,
        )
    });
    wait(100, cx);

    assert_eq!(ask(&desk, "quasa", cx), ["quasar list", "new: quasa"]);
    press("down", cx);
    // A space ends the word, and so the answer comes at once, with the offer in it.
    cx.simulate_input(" ");
    wait(1500, cx);
    assert_eq!(desk.found(cx), ["quasar list", "new: quasa"]);
    // Enter goes to the first row again, and not to the offer, nor nowhere.
    press("enter", cx);
    wait(2000, cx);
    assert!(desk.line(cx).is_none() && !is_made(&desk, "quasa", cx).await);
}

#[gpui::test]
async fn test_a_covered_step_keeps_its_heading_in_the_line(cx: &mut TestAppContext) {
    let (desk, note, cx) = covered_exchanger(cx).await;
    let body = between(&note, "Balance the", "## Step 3", cx);
    note.update_in(cx, |note, window, cx| {
        lay_cover(
            note,
            CoverOf::Paper,
            Cover::parts(vec![], vec![body]),
            window,
            cx,
        );
    });
    wait(100, cx);

    assert_eq!(ask(&desk, "enthalpy", cx), ["new: enthalpy"]);
    close(cx);
    let found = ask(&desk, "thermal balance", cx);
    assert_eq!(
        found.first().map(String::as_str),
        Some("Exchanger"),
        "{found:?}"
    );
    press("enter", cx);
    wait(2000, cx);
    assert!(from_cursor(&note, cx).starts_with("## Step 2: Thermal balance"));
}

#[gpui::test]
async fn test_one_enter_makes_no_note_of_a_wish_or_a_heading(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.open_note(cx).await;

    // In the writing view an exam and a sheet cannot be had. Other notes may answer.
    for typed in ["exam", "exa", "ex", "sh", "uncov", "good night"] {
        ask(&desk, typed, cx);
        press("enter", cx);
        wait(1000, cx);
        assert!(!is_made(&desk, typed, cx).await, "a note called {typed}");
        if desk.line(cx).is_some() {
            close(cx);
        }
        desk.open_note(cx).await;
    }

    // The headings of a note from outside the folder are found as well.
    let outside = path!("/elsewhere/Loose.md");
    desk.file_system
        .create_dir(Path::new(path!("/elsewhere")))
        .await
        .expect("it is made");
    let text = "# Loose\n\n## Zanzibar kettle\n\nBoils.\n";
    desk.file_system
        .insert_file(Path::new(outside), text.into())
        .await;
    open_at(&desk, outside, cx).await;
    for typed in ["zanzibar", "zanzibar ket"] {
        assert_eq!(ask(&desk, typed, cx), ["Loose"]);
        press("enter", cx);
        wait(1000, cx);
        assert!(desk.line(cx).is_none() && !is_made(&desk, typed, cx).await);
    }

    // What is no wish and no heading is begun by one Enter, as before.
    desk.open_note(cx).await;
    ask(&desk, "xylophone", cx);
    press("enter", cx);
    wait(2000, cx);
    assert!(is_made(&desk, "xylophone", cx).await);
}

#[gpui::test]
async fn test_a_wish_comes_before_a_note_of_its_name(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.file_system
        .insert_file(Path::new(path!("/course/exam.md")), "# exam\n".into())
        .await;
    wait(3000, cx);
    let note = desk.open_note(cx).await;
    let exam_calls = std::rc::Rc::new(std::cell::Cell::new(0));
    desk.workspace.update(cx, |workspace, _| {
        let (note, exam_calls) = (note.clone(), exam_calls.clone());
        workspace.register_action_renderer(move |div, _, _, cx| {
            let exam_calls = exam_calls.clone();
            div.when(is_reading(note.read(cx)), |div| {
                div.on_action(move |_: &AnExam, _, _| exam_calls.set(exam_calls.get() + 1))
            })
        });
    });
    cx.dispatch_action(ToggleReadingMode);
    wait(300, cx);
    let off = between(&note, "The flux", "The layers", cx);
    note.update_in(cx, |note, window, cx| {
        lay_cover(
            note,
            CoverOf::Exam,
            Cover::parts(vec![off], vec![]),
            window,
            cx,
        )
    });
    wait(100, cx);
    ask(&desk, "exam", cx);
    press("enter", cx);
    wait(1000, cx);
    assert!(desk.line(cx).is_none());
    assert_eq!(exam_calls.get(), 1);
}

#[gpui::test]
async fn test_a_long_note_name_stays_inside_the_window(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let name = "A very long name of a note about the heat that goes through the wall of the \
        old brick kiln and on into the drying hall behind it, part two";
    let text = "## Marzipan\n\nThe quince stands alone.\n";
    desk.file_system
        .insert_file(
            Path::new(path!("/course")).join(format!("{name}.md")),
            text.into(),
        )
        .await;
    // A long heading, over a piece of a page.
    let text = "## The floor joist of the old brick kiln under a load that is the same on every \
        metre of its span\n\nThe fennel stands alone.\n";
    desk.file_system
        .insert_file(Path::new(path!("/course/Joist.md")), text.into())
        .await;
    // A heading with nothing under it is a row of its own.
    desk.file_system
        .insert_file(Path::new(path!("/course/Husks.md")), "## Walnut\n".into())
        .await;
    wait(3000, cx);
    desk.open_note(cx).await;
    cx.dispatch_action(ToggleReadingMode);
    wait(300, cx);
    for width in [px(1400.), px(700.)] {
        cx.simulate_resize(size(width, px(900.)));
        wait(300, cx);
        // A heading, and a piece of a page under it.
        for typed in ["marzipan", "quince", "fennel"] {
            ask(&desk, typed, cx);
            let row = cx.debug_bounds("the-line-row-0").expect("it is found");
            let whence = cx
                .debug_bounds("the-line-whence-0")
                .unwrap_or_else(|| panic!("{typed} at {width}: nothing says where it is from"));
            assert!(
                whence.left() > px(0.) && whence.right() <= width,
                "{typed} at {width}: {whence:?}"
            );
            // Shortened, and not broken into lines. In the margin the folder, the note and for a
            // piece its heading stand under each other, and over the row they are one line.
            let lines = match (width == px(1400.), typed) {
                (true, "quince" | "fennel") => 3.,
                (true, _) => 2.,
                (false, _) => 1.,
            };
            assert!(
                whence.size.height <= px(18.) * lines && row.size.height < px(150.),
                "{typed} at {width}: {whence:?} in {row:?}"
            );
            close(cx);
        }
        // Its note stands beside it in the margin, and without one over it: beside it there, it
        // would be written over the heading.
        ask(&desk, "walnut", cx);
        let row = cx.debug_bounds("the-line-row-0").expect("it is found");
        let whence = cx.debug_bounds("the-line-whence-0").expect("its note");
        assert!(
            whence.left() < width / 3.,
            "at {width}: {whence:?} in {row:?}"
        );
        close(cx);
    }
}

/// Where the name of a note is itself the row, in large letters.
#[gpui::test]
async fn test_a_long_note_name_as_a_row_is_shortened(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let name = "Quincunx_of_the_old_brick_kiln_and_of_the_drying_hall_behind_it_sheet_three";
    let path = Path::new(path!("/course")).join(format!("{name}.md"));
    desk.file_system
        .insert_file(&path, "Nothing here.\n".into())
        .await;
    wait(3000, cx);
    open_at(&desk, path.to_str().expect("letters"), cx).await;
    desk.open_note(cx).await;
    // Among the places that were open, and found by a word of its name.
    for typed in ["", "quincunx"] {
        ask(&desk, typed, cx);
        let line = desk.line(cx).expect("the line is open");
        let shown = line.read_with(cx, |line, _| {
            let row = line.rows.first().expect("it is there");
            let file = row.file.as_ref().expect("one line, of a known width");
            file.name.to_string()
        });
        assert!(
            shown.chars().count() <= 44 && shown.contains('…') && shown.ends_with("three"),
            "{typed:?}: {shown}"
        );
        close(cx);
    }
}

/// A note with a step of an exercise, a question for an exam, and room for a sheet.
const WORKBOOK: &str = "\
# A copper rod

## Question 1

It is $2\\,\\text{m}$ long. How warm is its middle?

**Step 1, balance a slice.** It is pelican the flow in, less the flow out.

$$q = 14x + 91$$

**Step 2, let it shrink.** It is a walrus derivative.

## Tortoise ends

Is the left one cold?

> [!success]- Solution
> It is a narwhal at zero.
";
const WORKBOOK_PATH: &str = path!("/course/Workbook.md");

/// The workbook as it is read, with the crates that cover a note.
async fn workbook(cx: &mut TestAppContext) -> (Desk, Entity<Editor>, &mut VisualTestContext) {
    let (desk, cx) = Desk::with(cx, |cx| {
        cx.set_global(db::AppDatabase::test_new());
        suzuri_clock::init(cx);
        suzuri_paper::init(cx);
        suzuri_lines::init(cx);
    })
    .await;
    desk.file_system
        .insert_file(Path::new(WORKBOOK_PATH), WORKBOOK.into())
        .await;
    wait(3000, cx);
    let note = open_at(&desk, WORKBOOK_PATH, cx).await;
    cx.dispatch_action(ToggleReadingMode);
    wait(600, cx);
    (desk, note, cx)
}

/// What `typed` finds, and then the line is closed.
fn asked(desk: &Desk, typed: &str, cx: &mut VisualTestContext) -> Vec<String> {
    let found = ask(desk, typed, cx);
    close(cx);
    found
}

fn has_note(found: &[String]) -> bool {
    found.iter().any(|name| name == "Workbook")
}

#[gpui::test]
async fn test_nothing_under_a_sheet_is_found(cx: &mut TestAppContext) {
    let (desk, note, cx) = workbook(cx).await;
    assert!(has_note(&asked(&desk, "walrus", cx)));
    assert!(has_note(&asked(&desk, "tortoise", cx)));

    note.update_in(cx, |note, window, cx| {
        let snapshot = note.buffer().read(cx).snapshot(cx);
        let below = snapshot.text().find("It is $2").expect("the question");
        let below = snapshot.anchor_before(MultiBufferOffset(below));
        markdown_live_preview::lay_sheet(note, below, window, cx);
    });
    wait(600, cx);
    for typed in ["walrus", "tortoise", "narwhal"] {
        assert_eq!(asked(&desk, typed, cx), [format!("new: {typed}")]);
    }
    assert_eq!(
        asked(&desk, "copper rod", cx).first().map(String::as_str),
        Some("Workbook")
    );

    // The sheet moves on while the line is open: what shows is found, and no more than that.
    assert!(!has_note(&ask(&desk, "tortoise", cx)));
    note.update_in(cx, |note, window, cx| {
        for _ in 0..12 {
            if covered_from(note, cx).is_none() {
                break;
            }
            markdown_live_preview::uncover_next(note, window, cx);
            if let Some(from) = covered_from(note, cx)
                && from.row > 13
            {
                break;
            }
        }
    });
    wait(1500, cx);
    assert!(
        has_note(&desk.found(cx)),
        "the heading is out: {:?}",
        desk.found(cx)
    );
    close(cx);

    // In another pane, or behind another note, a sheet counts as much.
    note.update_in(cx, |note, window, cx| {
        markdown_live_preview::uncover_below(note, window, cx);
        let snapshot = note.buffer().read(cx).snapshot(cx);
        let below = snapshot.text().find("It is $2").expect("the question");
        let below = snapshot.anchor_before(MultiBufferOffset(below));
        markdown_live_preview::lay_sheet(note, below, window, cx);
    });
    wait(300, cx);
    desk.open_note(cx).await;
    assert!(!has_note(&asked(&desk, "walrus", cx)));
}

#[gpui::test]
async fn test_nothing_under_paper_is_found(cx: &mut TestAppContext) {
    let (desk, note, cx) = workbook(cx).await;
    assert!(has_note(&asked(&desk, "pelican", cx)));
    cx.dispatch_action(suzuri_paper::CoverThisStep);
    wait(600, cx);
    assert!(note.read_with(cx, |note, _| is_partly_off_page(note)));
    assert_eq!(asked(&desk, "pelican", cx), ["new: pelican"]);
    let found = ask(&desk, "tortoise", cx);
    assert_eq!(
        found.first().map(String::as_str),
        Some("Workbook"),
        "{found:?}"
    );
    press("enter", cx);
    wait(2000, cx);
    assert!(from_cursor(&note, cx).starts_with("## Tortoise ends"));
}

#[gpui::test]
async fn test_nothing_off_the_page_of_an_exam_is_found(cx: &mut TestAppContext) {
    let (desk, note, cx) = workbook(cx).await;
    cx.dispatch_action(AnExam);
    wait(600, cx);
    press("enter", cx);
    wait(1500, cx);
    assert!(note.read_with(cx, |note, _| suzuri_clock::is_under_way(note)));
    for typed in ["narwhal", "walrus"] {
        let found = asked(&desk, typed, cx);
        assert!(!has_note(&found), "{typed}: {found:?}");
    }
}

#[test]
fn test_what_belongs_to_a_hint() {
    let pieces = |foot: &str| {
        let pieces = hints(with_keys(foot)).into_iter();
        let pieces = pieces.map(|(words, press)| {
            let words = words.iter().map(|(part, _)| part.as_ref());
            (words.collect::<String>(), press)
        });
        pieces.collect::<Vec<_>>()
    };
    let piece = |words: &str, press| (words.to_string(), press);
    assert_eq!(
        pieces("Now dark. **Enter** keeps it so, **Esc** gives it back."),
        [
            piece("Now dark. ", None),
            piece("Enter keeps it so", Some(Press::Enter)),
            piece(", ", None),
            piece("Esc gives it back.", Some(Press::Escape)),
        ]
    );
    // These keys are for the page.
    for foot in [
        "Hold **Enter** to see how the chosen row came about.",
        "Press **F2** on the chosen row.",
    ] {
        assert_eq!(pieces(foot), [piece(&foot.replace("**", ""), None)]);
    }
}

#[gpui::test]
async fn ask_me_later_follows_the_chosen_row_when_the_line_closes(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::with(cx, |cx| cx.set_global(db::AppDatabase::test_new())).await;
    cx.simulate_resize(gpui::size(px(1280.), px(900.)));
    let path = path!("/course/Plate.md");
    let text = format!(
        "---\ntitle: A plate\nmetal: tin\nthickness: thin\n---\n\n# A plate\n\n{}\n\nThe plate is resting on a scale at $x = 0$.\n\n{}",
        "A little more about the material.\n\n".repeat(8),
        "Another piece.\n\n".repeat(20)
    );
    desk.file_system
        .insert_file(Path::new(path), text.into_bytes())
        .await;
    let note = open_at(&desk, path, cx).await;
    cx.dispatch_action(ToggleReadingMode);
    wait(300, cx);
    choose_text(&note, "The plate is resting", cx);
    let row = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let chosen = chosen_row(note.read(cx)).expect("chosen");
            markdown_live_preview::bounds_of(&note, chosen, cx).expect("row on the page")
        })
    };
    let before = row(cx);
    open_line(cx);
    cx.simulate_input("ask me later");
    wait(400, cx);
    press("enter", cx);
    wait(500, cx);
    let field = cx.debug_bounds("mdlp-question-box").expect("question");
    let after = row(cx);
    assert!(
        field.top() >= after.bottom() - px(1.) && field.top() <= after.bottom() + px(12.),
        "before {before:?}, after {after:?}, box {field:?}"
    );
    cx.simulate_input("What does the scale read?");
    press("enter", cx);
    let kept = cx.debug_bounds("mdlp-question-kept").expect("saved");
    assert!(kept.intersects(&field), "{kept:?} away from {field:?}");
}

#[gpui::test]
async fn the_next_size_command_starts_afresh(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let note = desk.open_note(cx).await;
    for command in ["larger", "smaller", "wider", "narrower"] {
        open_line(cx);
        cx.simulate_input(command);
        wait(400, cx);
        press("enter", cx);
        wait(700, cx);
        if desk.line(cx).is_some() {
            if command == "smaller" {
                press("secondary-p", cx);
                wait(700, cx);
                assert!(desk.line(cx).is_some());
            }
            cx.simulate_input("back");
            wait(100, cx);
            assert_eq!(
                desk.line(cx)
                    .unwrap()
                    .read_with(cx, |line, cx| line.text(cx)),
                "back",
                "{command}"
            );
            press("escape", cx);
            wait(700, cx);
        }
        assert_eq!(
            desk.workspace
                .read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx)),
            Some(note.clone())
        );
    }
}

#[gpui::test]
async fn first_save_with_the_same_name_in_two_panes(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.open_note(cx).await;
    for (key, result) in [("enter", "new: airship"), ("secondary-enter", "airship")] {
        assert_eq!(ask(&desk, "airship", cx), [result]);
        press(key, cx);
        wait(500, cx);
        if key == "enter" {
            cx.simulate_input("It floats.");
        }
    }
    let note = desk.workspace.read_with(cx, |workspace, cx| {
        workspace.active_item_as::<Editor>(cx).expect("the note")
    });
    assert_eq!(note.read_with(cx, |note, cx| note.text(cx)), "It floats.");
    cx.dispatch_action(workspace::CloseActiveItem::default());
    wait(500, cx);
    assert!(!cx.has_pending_prompt());
    cx.dispatch_action(workspace::CloseActiveItem::default());
    wait(500, cx);
    assert!(!cx.has_pending_prompt());
    let made = Path::new(path!("/course/airship.md"));
    assert_eq!(
        desk.file_system.load(made).await.unwrap().trim_end(),
        "It floats."
    );
}

/// The boxes of a formula book, a word in each, and whether the line may find it before anybody has
/// opened or closed one.
const BOXES: [(&str, &str, bool); 26] = [
    (
        "> [!hint]- Check the units\n> Zirconium has $q = 4207$.",
        "zirconium",
        false,
    ),
    ("", "4207", false),
    ("> [!answer]- Result\n> Hafnium.", "hafnium", false),
    ("> [!note]- A plain box\n> Copper.", "copper", true),
    ("> [!hint]+ An open hint\n> Caesium.", "caesium", true),
    // Every box around the words counts, and not the outer one alone.
    (
        "> [!question]- Exercise 3\n> Take tungsten.\n>\n> > [!answer]- Answer\n> > Vanadium.",
        "vanadium",
        false,
    ),
    ("", "tungsten", true),
    (
        "> [!note]- A folded box\n> > [!hint]- Look\n> > Niobium has $q = 8871$.",
        "niobium",
        false,
    ),
    ("", "8871", false),
    // What stands beside a folded box, however close, is not in it.
    (
        "> [!note] An open box\n> Gallium.\n> > [!hint]- Look\n> > Indium.",
        "gallium",
        true,
    ),
    ("", "indium", false),
    (
        "> [!question] Exercise 4\n> Find it.\n>\n> > [!hint]- Look\n> > Thorium.\n>\n> $$r_w = 5516$$",
        "thorium",
        false,
    ),
    ("", "5516", true),
    ("> [!hint]- Look\n>\n> $$s_w = 8123$$", "8123", false),
    (
        "> [!hint]- Look\n> First words\nand osmium goes on.",
        "osmium",
        false,
    ),
    // The kind or the title says what a box holds.
    ("> [!success]- Solution\n> Iridium.", "iridium", false),
    ("> [!note]- Solution\n> Astatine.", "astatine", false),
    ("> [!tip]- Hint\n> Polonium.", "polonium", false),
    ("> [!hint|wide]- Look\n> Rhenium.", "rhenium", false),
    ("> [!tip]- What floats?\n> Krypton.", "krypton", false),
    ("> [!info]- **Why** *so*?\n> Xenon.", "xenon", false),
    ("> [!info]- Given values\n> Yttrium.", "yttrium", true),
    (
        "> [!question]- What does it weigh?\n> Take lanthanum.",
        "lanthanum",
        true,
    ),
    (
        "> [!info] How is it held?\n> > [!note]- Units\n> > Strontium.",
        "strontium",
        true,
    ),
    // More of them than the line has rows.
    ("SCANDIUM", "scandium", true),
    ("Radium stands in no box.", "radium", true),
];

#[gpui::test]
async fn search_keeps_a_formula_book_hint_folded(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let many = "> [!hint]- One of many\n> Scandium.\n\n".repeat(16)
        + "A long row of other words before the one that is meant, scandium, and more after it.";
    let boxes = BOXES.map(|(source, ..)| source).join("\n\n");
    let book = format!("# Formula Book\n\n{}\n", boxes.replace("SCANDIUM", &many));
    let path = path!("/course/Formula Book.md");
    desk.file_system.insert_file(path, book.into()).await;
    desk.open_note(cx).await;
    wait(2500, cx);
    // Whether the word is found, and what is said when it is not.
    let find = |typed: &str, cx: &mut VisualTestContext| {
        let is_found = ask(&desk, typed, cx)
            .iter()
            .any(|name| name == "Formula Book");
        let foot = desk.foot(cx);
        close(cx);
        (is_found, foot)
    };
    let mut wrong = Vec::new();
    let mut check_boxes = |when: &str, cx: &mut VisualTestContext| {
        for (_, word, may_be_found) in BOXES {
            let (is_found, foot) = find(word, cx);
            // The same as for a word that is nowhere, so that nobody learns that it is there.
            let nowhere = format!("“{word}” is not in what your notes show.");
            if is_found != may_be_found || !is_found && foot != nowhere {
                wrong.push(format!("{when}, {word}: found {is_found}, {foot:?}"));
            }
        }
    };
    check_boxes("in a closed file", cx);
    let note = open_at(&desk, path, cx).await;
    if !note.read_with(cx, |note, _| is_reading(note)) {
        cx.dispatch_action(ToggleReadingMode);
    }
    wait(800, cx);
    check_boxes("on its page", cx);
    for is_open in [true, false] {
        let title = cx.debug_bounds("mdlp-callout-title-Check the units");
        cx.simulate_click(title.expect("hint").center(), Modifiers::none());
        wait(500, cx);
        for word in ["zirconium", "4207"] {
            if find(word, cx).0 != is_open {
                wrong.push(format!("{word}, turned by hand, open {is_open}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A jump to a step by its heading leaves the heading in sight, whatever the step begins with.
#[gpui::test]
async fn test_a_step_is_arrived_at_with_its_heading(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    // A picture is drawn only from a file that is really on disk.
    let folder = tempfile::tempdir().expect("a folder for the pictures");
    let picture = |height: u32| {
        let path = folder.path().join(format!("{height}.svg"));
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="{height}"></svg>"#
        );
        std::fs::write(&path, svg).expect("the picture is written");
        format!("![Barrel]({})\n\n", path.display())
    };
    let (small, tall) = (picture(420), picture(900));
    // A part of the step, with a heading that says what was typed as well.
    let part = format!("{small}### Step 9 a\n\n");
    // What the step begins with, what is typed, whether the note is read or written, and whether
    // it is opened beside.
    let rows = [
        ("Ash", small.as_str(), "step 1", true, false),
        ("Beech", small.as_str(), "step 2", false, false),
        ("Cedar", tall.as_str(), "step 3", true, false),
        ("Elm", tall.as_str(), "step 4", false, false),
        ("Fir", "", "step 5", true, false),
        ("Holly", "", "hollywort", true, false),
        ("Larch", "", "step 7", false, false),
        ("Maple", "", "maplewort", false, false),
        ("Nettle", part.as_str(), "step 9", true, false),
        ("Oak", small.as_str(), "step 10", false, true),
        ("Pine", "", "step 11", false, true),
        ("Rowan", "", "rowanwort", false, true),
    ];
    let lines = "A line.\n\n".repeat(60);
    for (number, (name, begins, ..)) in rows.iter().enumerate() {
        let number = number + 1;
        let text =
            format!("# Barrel\n\n{lines}## Step {number}\n\n{begins}{name}wort water.\n\n{lines}");
        let path = Path::new(path!("/course")).join(format!("{name}.md"));
        desk.file_system.insert_file(path, text.into_bytes()).await;
    }
    wait(3000, cx);
    let (mut landed, mut wrong) = (Vec::new(), Vec::new());
    for (name, begins, typed, is_read, is_beside) in rows {
        let path = Path::new(path!("/course")).join(format!("{name}.md"));
        let note = open_at(&desk, path.to_str().expect("a way"), cx).await;
        if is_read {
            cx.dispatch_action(ToggleReadingMode);
            wait(300, cx);
        }
        ask(&desk, typed, cx);
        press(
            if is_beside {
                "secondary-enter"
            } else {
                "enter"
            },
            cx,
        );
        wait(3000, cx);
        let note = if is_beside {
            desk.workspace.read_with(cx, |workspace, cx| {
                let beside = workspace.active_item_as::<Editor>(cx).expect("a page");
                assert_ne!(beside, note, "{name}");
                beside
            })
        } else {
            note
        };
        let water = format!("{name}wort water.");
        let words = between(&note, &water, &water, cx).start;
        let heading = between(&note, "## Step", "## Step", cx).start;
        cx.update(|window, cx| {
            let top = |at, cx: &mut App| {
                let line = markdown_live_preview::drawn_line(&note, at, window, cx);
                line.map(|line| line.top())
            };
            let (heading, words_at) = (top(heading, cx), top(words, cx));
            let page = note.read(cx).drawn_text().expect("it is drawn").bounds();
            let cursor = note.read(cx).selections.newest_anchor().head();
            let snapshot = note.read(cx).buffer().read(cx).snapshot(cx);
            if cursor.to_offset(&snapshot) != words.to_offset(&snapshot) {
                wrong.push(format!("{name}: the cursor is not on the words"));
            }
            let near_the_top = page.top() + page.size.height * 0.25;
            let under = words_at.filter(|y| *y < page.bottom());
            let is_right = heading.is_some_and(|heading| {
                if begins.is_empty() {
                    heading >= page.top()
                } else if heading < page.top() || heading > near_the_top {
                    false
                } else if begins == tall {
                    under.is_none()
                } else {
                    under.is_some_and(|y| y - heading > px(300.))
                }
            });
            if !is_right {
                wrong.push(format!("{name}: heading {heading:?}, words {words_at:?}"));
            }
            if begins.is_empty() {
                landed.push(words_at);
            }
        });
        if is_beside {
            // The next one has the whole width again.
            desk.workspace
                .update_in(cx, |workspace, window, cx| {
                    workspace.active_pane().update(cx, |pane, cx| {
                        pane.close_items(window, cx, workspace::SaveIntent::Skip, &|_| true)
                    })
                })
                .await
                .expect("it closes");
            wait(300, cx);
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // A step that begins with words lands where its words do when they were asked for. The rows
    // of the two lists are not of one height, hence the few pixels.
    let [
        step,
        own,
        written_step,
        written_own,
        beside_step,
        beside_own,
    ] = landed[..]
    else {
        panic!("six jumps to words: {landed:?}");
    };
    let pairs = [
        (step, own),
        (written_step, written_own),
        (beside_step, beside_own),
    ];
    for (step, own) in pairs {
        let (step, own) = (step.expect("in sight"), own.expect("in sight"));
        assert!((step - own).abs() < px(10.), "{step:?} {own:?}");
    }
}
