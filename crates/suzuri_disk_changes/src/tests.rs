use super::*;
use chrono::TimeZone as _;
use gpui::{Global, TestAppContext, UpdateGlobal as _, VisualTestContext};
use project::{FakeFs, RealFs};
use serde_json::json;
use settings::SettingsStore;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};
use util::{path, rel_path::rel_path, test::TempTree};
use workspace::{
    CloseIntent, MultiWorkspace, PathList, SaveIntent, SerializedWorkspaceLocation,
    SessionWorkspace,
    item::{Item as _, SerializableItem as _},
};

mod arrivals;
mod drafts;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod rename_at_save;
mod rules;
mod spread;
mod starts;
mod two_pens;
mod two_versions;
mod ways_to_lose;

const AUTOSAVE_DELAY: Duration = Duration::from_millis(1000);
/// By now a change from somewhere else is told or mended.
const SETTLED: Duration = Duration::from_secs(3);

const NOTE: &str = "# Beam\n\nFirst.\n\nSecond.\n\nThird.\n\nFourth.\n";

/// The keepers of all windows, in the order in which the windows were opened.
#[derive(Default)]
struct Keepers(Vec<WeakEntity<Keeper>>);

impl Global for Keepers {}

/// Call this before the first window is opened.
fn remember_keepers(cx: &mut App) {
    cx.set_global(Keepers::default());
    cx.observe_new(|_: &mut Keeper, _, cx| {
        let keeper = cx.weak_entity();
        Keepers::update_global(cx, |keepers, _| keepers.0.push(keeper));
    })
    .detach();
}

fn init_test(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let settings_store = SettingsStore::test(cx);
        cx.set_global(settings_store);
        // With a common one, tests with the same folder remove each other's windows from it.
        cx.set_global(db::AppDatabase::test_new());
        theme_settings::init(theme::LoadThemes::JustBase, cx);
        editor::init(cx);
        remember_keepers(cx);
        watch_notes(cx);
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.workspace.autosave = Some(AutosaveSetting::AfterDelay {
                    milliseconds: settings::DelayMs(1000),
                });
            })
        });
    });
}

async fn notes(cx: &mut TestAppContext, text: &str) -> Arc<FakeFs> {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());
    fs.set_next_mtime(SystemTime::UNIX_EPOCH + Duration::from_secs(1000));
    fs.insert_tree(
        path!("/notes"),
        json!({ "note.md": text, "data.txt": text }),
    )
    .await;
    fs
}

/// What is kept of real files is to be on a real disk too. As in the app, that is outside the folder
/// with the notes: what the store writes is not to be news about them. It is deleted with the result.
#[must_use]
fn keep_elsewhere(cx: &mut TestAppContext) -> TempTree {
    let kept = TempTree::new(json!({}));
    let fs = RealFs::new(None, cx.executor());
    cx.update(|cx| KeptVersions::init(kept.path().into(), fs, cx));
    kept
}

async fn open_window(
    fs: Arc<dyn project::Fs>,
    folder: &Path,
    file: &str,
    cx: &mut TestAppContext,
) -> (Entity<Workspace>, Entity<Editor>, VisualTestContext) {
    if cx.update(|cx| KeptVersions::global(cx).is_none()) {
        assert!(fs.is_fake(), "real files need `keep_elsewhere` first");
        cx.update(|cx| KeptVersions::init(path!("/kept").into(), fs.clone(), cx));
    }
    let project = Project::test(fs, [folder], cx).await;
    let worktree_id = project.read_with(cx, |project, cx| {
        project.worktrees(cx).next().unwrap().read(cx).id()
    });
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let workspace = window
        .read_with(&cx, |multi_workspace, _| {
            multi_workspace.workspace().clone()
        })
        .unwrap();
    let editor = workspace
        .update_in(&mut cx, |workspace, window, cx| {
            workspace.open_path((worktree_id, rel_path(file)), None, true, window, cx)
        })
        .await
        .unwrap()
        .downcast::<Editor>()
        .unwrap();
    cx.run_until_parked();
    (workspace, editor, cx)
}

async fn open_note(
    text: &str,
    cx: &mut TestAppContext,
) -> (
    Arc<FakeFs>,
    Entity<Workspace>,
    Entity<Editor>,
    VisualTestContext,
) {
    let fs = notes(cx, text).await;
    let (workspace, editor, cx) =
        open_window(fs.clone(), path!("/notes").as_ref(), "note.md", cx).await;
    (fs, workspace, editor, cx)
}

/// Writes `new` in the place of `old`, as the student does.
fn write(editor: &Entity<Editor>, old: &str, new: &str, cx: &mut VisualTestContext) {
    editor.update_in(cx, |editor, window, cx| {
        let start = editor.text(cx).find(old).unwrap();
        let place = MultiBufferOffset(start)..MultiBufferOffset(start + old.len());
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([place])
        });
        editor.insert(new, window, cx);
    });
    cx.run_until_parked();
}

async fn write_elsewhere(fs: &FakeFs, text: &str, cx: &VisualTestContext) {
    fs.write(Path::new(path!("/notes/note.md")), text.as_bytes())
        .await
        .unwrap();
    cx.run_until_parked();
}

async fn delete_elsewhere(fs: &FakeFs, cx: &VisualTestContext) {
    fs.remove_file(Path::new(path!("/notes/note.md")), Default::default())
        .await
        .unwrap();
    cx.run_until_parked();
}

async fn file(fs: &FakeFs) -> String {
    fs.load(Path::new(path!("/notes/note.md"))).await.unwrap()
}

fn page(editor: &Entity<Editor>, cx: &VisualTestContext) -> String {
    editor.read_with(cx, |editor, cx| editor.text(cx))
}

/// The line at the top of the screen.
fn first_line(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> String {
    editor.update(cx, |editor, cx| {
        let row = editor.scroll_position(cx).y as usize;
        editor.text(cx).lines().nth(row).unwrap().to_string()
    })
}

fn undo(editor: &Entity<Editor>, cx: &mut VisualTestContext) {
    editor.update_in(cx, |editor, window, cx| {
        editor.undo(&Default::default(), window, cx)
    });
    cx.run_until_parked();
}

fn wait(duration: Duration, cx: &VisualTestContext) {
    cx.executor().advance_clock(duration);
    cx.run_until_parked();
}

fn key(editor: &Entity<Editor>, cx: &VisualTestContext) -> EntityId {
    cx.read(|cx| note_key(editor, cx))
}

fn is_told(workspace: &Entity<Workspace>, editor: &Entity<Editor>, cx: &VisualTestContext) -> bool {
    let key = key(editor, cx);
    cx.read(|cx| {
        let keepers = &cx.global::<Keepers>().0;
        keepers
            .iter()
            .filter_map(|keeper| keeper.upgrade())
            .find(|keeper| keeper.read(cx).workspace == workspace.downgrade())
            .is_some_and(|keeper| keeper.read(cx).is_told(key))
    })
}

fn is_said_to_be_mended(
    workspace: &Entity<Workspace>,
    editor: &Entity<Editor>,
    cx: &VisualTestContext,
) -> bool {
    let id = toast_id(key(editor, cx));
    workspace.read_with(cx, |workspace, _| workspace.has_notification(&id))
}

/// What the windows say is kept.
fn kept_lines(cx: &VisualTestContext) -> Vec<Kept> {
    cx.read(|cx| {
        let keepers = cx.global::<Keepers>().0.iter();
        let keepers = keepers.filter_map(|keeper| keeper.upgrade());
        keepers
            .flat_map(|keeper| keeper.read(cx).kept_lines())
            .collect()
    })
}

/// Whether the student was told of a kept version that has `words`.
async fn is_kept(fs: &dyn project::Fs, words: &str, cx: &VisualTestContext) -> bool {
    for kept in kept_lines(cx) {
        if fs.load(&kept.path).await.unwrap().contains(words) {
            return true;
        }
    }
    false
}

/// Presses a button of the notice in the window that was opened last.
fn answer(
    editor: &Entity<Editor>,
    answer: fn(&mut Keeper, EntityId, &mut Window, &mut Context<Keeper>),
    cx: &mut VisualTestContext,
) {
    let key = key(editor, cx);
    let keeper = cx.read(|cx| cx.global::<Keepers>().0.last().unwrap().upgrade().unwrap());
    keeper.update_in(cx, |keeper, window, cx| answer(keeper, key, window, cx));
    cx.run_until_parked();
}

fn keep_both(keeper: &mut Keeper, key: EntityId, window: &mut Window, cx: &mut Context<Keeper>) {
    keeper.keep_both(key, true, window, cx);
}

/// What saving by hand does.
fn keep_both_in_place(
    keeper: &mut Keeper,
    key: EntityId,
    window: &mut Window,
    cx: &mut Context<Keeper>,
) {
    keeper.keep_both(key, false, window, cx);
}

/// Quits and starts again. The page is written down and read again as the app does it.
async fn restart(
    workspace: Entity<Workspace>,
    editor: Entity<Editor>,
    fs: Arc<FakeFs>,
    cx: &mut VisualTestContext,
    while_closed: impl AsyncFnOnce(&FakeFs, &VisualTestContext),
) -> (Entity<Workspace>, Entity<Editor>, VisualTestContext) {
    restart_in(
        path!("/notes").as_ref(),
        workspace,
        editor,
        fs.clone(),
        cx,
        async |cx: &VisualTestContext| while_closed(&fs, cx).await,
    )
    .await
}

async fn restart_in(
    folder: &Path,
    workspace: Entity<Workspace>,
    editor: Entity<Editor>,
    fs: Arc<dyn project::Fs>,
    cx: &mut VisualTestContext,
    while_closed: impl AsyncFnOnce(&VisualTestContext),
) -> (Entity<Workspace>, Entity<Editor>, VisualTestContext) {
    workspace.update(cx, |workspace, _| workspace.set_random_database_id());
    workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.flush_serialization(window, cx)
        })
        .await;
    let item_id = editor.entity_id().as_u64();
    let workspace_id = workspace.read_with(cx, |workspace, _| workspace.database_id().unwrap());
    let serialized = workspace.update(cx, |workspace, cx| {
        editor.update(cx, |editor, cx| {
            editor.serialize(workspace, item_id, true, cx).unwrap()
        })
    });
    serialized.await.unwrap();
    cx.update(|window, _| window.remove_window());
    drop((workspace, editor));
    cx.run_until_parked();
    while_closed(cx).await;

    let project = Project::test(fs, [folder], &mut cx.cx).await;
    let window = cx
        .cx
        .add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let mut cx = VisualTestContext::from_window(window.into(), &cx.cx);
    let workspace = window
        .read_with(&cx, |multi_workspace, _| {
            multi_workspace.workspace().clone()
        })
        .unwrap();
    let editor = workspace
        .update_in(&mut cx, |workspace, window, cx| {
            Editor::deserialize(
                project,
                workspace.weak_handle(),
                workspace_id,
                item_id,
                window,
                cx,
            )
        })
        .await
        .unwrap();
    workspace.update_in(&mut cx, |workspace, window, cx| {
        workspace.add_item_to_active_pane(Box::new(editor.clone()), None, true, window, cx)
    });
    cx.run_until_parked();
    (workspace, editor, cx)
}

#[gpui::test]
async fn saving_undisturbed_says_nothing(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    for word in ["one ", "two ", "three "] {
        write(&editor, "Second.", &format!("{word}Second."), cx);
        for _ in 0..30 {
            wait(Duration::from_millis(50), cx);
            assert!(!is_told(&workspace, &editor, cx));
            assert!(
                workspace.read_with(cx, |workspace, _| workspace.notification_ids().is_empty())
            );
        }
    }
    assert_eq!(file(&fs).await, page(&editor, cx));
    assert!(page(&editor, cx).contains("one two three Second."));
}

#[gpui::test]
async fn a_change_to_the_same_block_is_asked_about(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write(&editor, "Second.", "Mine.", cx);
    let elsewhere = NOTE.replace("Second.", "Theirs.");
    write_elsewhere(&fs, &elsewhere, cx).await;
    wait(SETTLED, cx);
    assert!(is_told(&workspace, &editor, cx));
    assert!(page(&editor, cx).contains("Mine."));

    write(&editor, "Fourth.", "More.", cx);
    wait(SETTLED, cx);
    assert!(is_told(&workspace, &editor, cx));
    assert_eq!(file(&fs).await, elsewhere, "nothing is overwritten");

    let mine = page(&editor, cx);
    answer(&editor, Keeper::take_the_other, cx);
    assert_eq!(page(&editor, cx), elsewhere);
    assert!(!is_told(&workspace, &editor, cx));
    wait(SETTLED, cx);
    assert!(is_kept(fs.as_ref(), &mine, cx).await);

    undo(&editor, cx);
    assert_eq!(page(&editor, cx), mine, "one Undo brings mine back");
    wait(SETTLED, cx);
    assert!(is_kept(fs.as_ref(), "Theirs.", cx).await);
    assert!(
        !is_kept(fs.as_ref(), "Mine.", cx).await,
        "it is on the page"
    );
    assert_eq!(file(&fs).await, mine);
    assert!(!is_told(&workspace, &editor, cx));
}

#[gpui::test]
async fn both_can_be_kept(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write(&editor, "Second.", "Mine.", cx);
    write_elsewhere(&fs, &NOTE.replace("Second.", "Theirs."), cx).await;
    wait(SETTLED, cx);
    let mine = page(&editor, cx);

    answer(&editor, keep_both, cx);
    let both = NOTE.replace("Second.", "Mine.\n\nTheirs.");
    assert_eq!(page(&editor, cx), both);
    assert_eq!(file(&fs).await, both);
    assert!(!is_told(&workspace, &editor, cx));
    let cursor = editor.update(cx, |editor, cx| {
        let snapshot = editor.display_snapshot(cx);
        editor
            .selections
            .newest::<MultiBufferOffset>(&snapshot)
            .start
    });
    assert_eq!(cursor.0, both.find("Theirs.").unwrap());

    undo(&editor, cx);
    assert_eq!(page(&editor, cx), mine);
}

#[gpui::test]
async fn saving_by_hand_keeps_both(cx: &mut TestAppContext) {
    save_by_hand(SETTLED, cx).await;
}

#[gpui::test]
async fn saving_by_hand_before_the_notice_keeps_both(cx: &mut TestAppContext) {
    save_by_hand(Duration::ZERO, cx).await;
}

async fn save_by_hand(after: Duration, cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write(&editor, "Second.", "Mine.", cx);
    write_elsewhere(&fs, &NOTE.replace("Second.", "Theirs."), cx).await;
    wait(after, cx);
    for _ in 0..2 {
        cx.dispatch_action(Save { save_intent: None });
        assert!(!cx.has_pending_prompt());
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }
    wait(SETTLED, cx);
    let both = NOTE.replace("Second.", "Mine.\n\nTheirs.");
    assert_eq!(page(&editor, cx), both);
    assert_eq!(file(&fs).await, both);
    assert!(!is_told(&workspace, &editor, cx));

    // And saves as ever afterwards.
    write(&editor, "Fourth.", "More.", cx);
    cx.dispatch_action(Save { save_intent: None });
    assert_eq!(file(&fs).await, page(&editor, cx));
}

#[gpui::test]
async fn changes_in_different_blocks_are_joined(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write(&editor, "First.", "Mine.", cx);
    write_elsewhere(&fs, &NOTE.replace("Fourth.", "Theirs.\n\nMore."), cx).await;
    for _ in 0..60 {
        wait(Duration::from_millis(50), cx);
        assert!(!is_told(&workspace, &editor, cx));
    }
    let both = NOTE
        .replace("First.", "Mine.")
        .replace("Fourth.", "Theirs.\n\nMore.");
    assert_eq!(page(&editor, cx), both);
    assert_eq!(file(&fs).await, both);
    assert!(is_said_to_be_mended(&workspace, &editor, cx));

    undo(&editor, cx);
    assert_eq!(page(&editor, cx), NOTE.replace("First.", "Mine."));
    undo(&editor, cx);
    assert_eq!(page(&editor, cx), NOTE);
}

/// The student does not stop writing for it.
#[gpui::test]
async fn joins_while_the_student_goes_on_writing(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write(&editor, "First.", "Mine", cx);
    write_elsewhere(&fs, &NOTE.replace("Fourth.", "Theirs."), cx).await;
    for _ in 0..80 {
        editor.update_in(cx, |editor, window, cx| editor.insert("x", window, cx));
        wait(Duration::from_millis(70), cx);
        assert!(!is_told(&workspace, &editor, cx));
    }
    wait(SETTLED, cx);
    let both = NOTE
        .replace("First.", &format!("Mine{}", "x".repeat(80)))
        .replace("Fourth.", "Theirs.");
    assert_eq!(page(&editor, cx), both);
    assert_eq!(file(&fs).await, both);
}

#[gpui::test]
async fn a_formula_changed_in_both_is_asked_about(cx: &mut TestAppContext) {
    let note = "Before.\n\n$$\nx = 1\n\ny = 2\n\nz = 3\n$$\n\nAfter.\n";
    let (fs, workspace, editor, mut cx) = open_note(note, cx).await;
    let cx = &mut cx;
    write(&editor, "x = 1", "x = 10", cx);
    let elsewhere = note.replace("z = 3", "z = 30");
    write_elsewhere(&fs, &elsewhere, cx).await;
    wait(SETTLED, cx);
    assert!(is_told(&workspace, &editor, cx));
    assert_eq!(page(&editor, cx), note.replace("x = 1", "x = 10"));
    assert_eq!(file(&fs).await, elsewhere);
}

#[gpui::test]
async fn the_same_change_in_both_is_no_trouble(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write(&editor, "Second.", "The same.", cx);
    write_elsewhere(&fs, &NOTE.replace("Second.", "The same."), cx).await;
    wait(SETTLED, cx);
    assert!(!is_told(&workspace, &editor, cx));
    assert!(workspace.read_with(cx, |workspace, _| workspace.notification_ids().is_empty()));
    write(&editor, "Fourth.", "More.", cx);
    wait(SETTLED, cx);
    assert_eq!(file(&fs).await, page(&editor, cx));
}

/// Another program may write a file in several goes.
#[gpui::test]
async fn half_a_file_is_not_joined(cx: &mut TestAppContext) {
    let (fs, _workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write(&editor, "# Beam", "# Beams", cx);
    let elsewhere = NOTE.replace("Fourth.", "Theirs.");
    let half = &elsewhere[..elsewhere.find("Third.").unwrap()];
    write_elsewhere(&fs, half, cx).await;
    wait(Duration::from_millis(900), cx);
    write_elsewhere(&fs, &elsewhere, cx).await;
    wait(SETTLED, cx);
    let both = elsewhere.replace("# Beam", "# Beams");
    assert_eq!(page(&editor, cx), both);
    assert_eq!(file(&fs).await, both);
}

/// The file system reports a change some time after it happened, and autosave may come due
/// in between.
#[gpui::test]
async fn autosave_notices_a_change_not_yet_reported(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    autosave_before_the_change_is_reported(&fs, &workspace, &editor, &mut cx).await;
}

#[gpui::test]
async fn autosave_notices_an_unreported_change_with_an_earlier_time(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    set_earlier_time(&fs);
    autosave_before_the_change_is_reported(&fs, &workspace, &editor, &mut cx).await;
}

async fn autosave_before_the_change_is_reported(
    fs: &FakeFs,
    workspace: &Entity<Workspace>,
    editor: &Entity<Editor>,
    cx: &mut VisualTestContext,
) {
    fs.pause_events();
    write(editor, "Second.", "Mine.", cx);
    let elsewhere = NOTE.replace("Second.", "Theirs.");
    write_elsewhere(fs, &elsewhere, cx).await;
    wait(AUTOSAVE_DELAY, cx);
    assert_eq!(file(fs).await, elsewhere);
    wait(SETTLED, cx);
    assert!(is_told(workspace, editor, cx));
}

/// Types a letter twice a second, so that no pause is as long as autosave waits.
fn type_without_a_pause(letters: usize, cx: &mut VisualTestContext) {
    for _ in 0..letters {
        cx.simulate_input("x");
        wait(Duration::from_millis(500), cx);
    }
}

#[gpui::test]
async fn a_note_is_written_while_typing_goes_on(cx: &mut TestAppContext) {
    let (fs, _workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    type_without_a_pause(9, cx);
    assert_eq!(file(&fs).await, NOTE);
    type_without_a_pause(1, cx);
    let written = file(&fs).await;
    assert!(written.contains("xxxxxxxxx"), "{written:?}");

    // What is typed after that has five seconds of its own.
    type_without_a_pause(9, cx);
    assert!(!file(&fs).await.contains("xxxxxxxxxxxxxxxxxxx"));
    type_without_a_pause(2, cx);
    assert!(file(&fs).await.contains("xxxxxxxxxxxxxxxxxxx"));
    assert!(page(&editor, cx).contains("xxxxxxxxxxxxxxxxxxxxx"));
}

#[gpui::test]
async fn a_quarto_note_is_written_while_typing_goes_on(cx: &mut TestAppContext) {
    let fs = notes(cx, NOTE).await;
    let path = path!("/notes/report.qmd");
    fs.insert_file(path, NOTE.into()).await;
    let (_workspace, _editor, mut cx) =
        open_window(fs.clone(), path!("/notes").as_ref(), "report.qmd", cx).await;
    let cx = &mut cx;
    type_without_a_pause(11, cx);
    let written = fs.load(path.as_ref()).await.unwrap();
    assert!(written.contains("xxxxxxxxx"), "{written:?}");
}

#[gpui::test]
async fn another_file_waits_for_a_pause_as_before(cx: &mut TestAppContext) {
    let fs = notes(cx, NOTE).await;
    let (_workspace, _editor, mut cx) =
        open_window(fs.clone(), path!("/notes").as_ref(), "data.txt", cx).await;
    let cx = &mut cx;
    type_without_a_pause(14, cx);
    let data = fs.load(path!("/notes/data.txt").as_ref()).await.unwrap();
    assert_eq!(data, NOTE);
}

#[gpui::test]
async fn typing_on_writes_nothing_while_saving_waits(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write(&editor, "Second.", "Mine.", cx);
    let elsewhere = NOTE.replace("Second.", "Theirs.");
    write_elsewhere(&fs, &elsewhere, cx).await;
    wait(SETTLED, cx);
    assert!(is_told(&workspace, &editor, cx));
    type_without_a_pause(14, cx);
    assert_eq!(file(&fs).await, elsewhere);
}

/// As if what is written next had been written long ago.
fn set_earlier_time(fs: &FakeFs) {
    fs.set_next_mtime(SystemTime::UNIX_EPOCH + Duration::from_secs(1));
}

/// A file that travels keeps the time at which it was written on the other computer. That
/// can be before the note was last saved here.
#[gpui::test]
async fn a_change_with_an_earlier_time_is_not_overwritten(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write(&editor, "First.", "Saved.", cx);
    wait(SETTLED, cx);
    let saved = file(&fs).await;
    assert_eq!(saved, page(&editor, cx));

    write(&editor, "Second.", "Mine.", cx);
    let elsewhere = saved.replace("Second.", "Theirs.");
    set_earlier_time(&fs);
    write_elsewhere(&fs, &elsewhere, cx).await;
    wait(SETTLED, cx);
    assert_eq!(file(&fs).await, elsewhere);
    assert!(is_told(&workspace, &editor, cx));

    answer(&editor, keep_both, cx);
    let both = saved.replace("Second.", "Mine.\n\nTheirs.");
    assert_eq!(file(&fs).await, both);
    assert_eq!(page(&editor, cx), both);
    assert!(!is_told(&workspace, &editor, cx));
}

/// What the student met: after quitting and starting again nothing said that the note was
/// still not being saved.
#[gpui::test]
async fn paused_saving_is_told_after_a_restart(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    write(&editor, "Second.", "Mine.", &mut cx);
    let elsewhere = NOTE.replace("Second.", "Theirs.");
    write_elsewhere(&fs, &elsewhere, &cx).await;
    wait(SETTLED, &cx);
    assert!(is_told(&workspace, &editor, &cx));

    let (workspace, editor, mut cx) = restart(
        workspace,
        editor,
        fs.clone(),
        &mut cx,
        async |_: &FakeFs, _: &VisualTestContext| {},
    )
    .await;
    let cx = &mut cx;
    wait(SETTLED, cx);
    assert!(is_told(&workspace, &editor, cx));
    write(&editor, "Fourth.", "More.", cx);
    wait(SETTLED, cx);
    assert!(is_told(&workspace, &editor, cx));
    assert_eq!(file(&fs).await, elsewhere);

    answer(&editor, keep_both, cx);
    let both = file(&fs).await;
    assert_eq!(both, page(&editor, cx));
    for block in ["Mine.", "Theirs.", "More.", "Fourth."] {
        assert_eq!(both.matches(block).count(), 1, "{block} in {both}");
    }
    assert!(!is_told(&workspace, &editor, cx));
    write(&editor, "More.", "Even more.", cx);
    wait(SETTLED, cx);
    assert_eq!(file(&fs).await, page(&editor, cx));
}

/// The place where a note was left holds while the notice stands above it, and while the
/// other version is put on the page higher up.
#[gpui::test]
async fn a_note_stays_at_its_place_when_both_versions_are_kept(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(db::AppDatabase::test_new()));
    let note = (0..80)
        .map(|index| format!("Sentence {index} of the note.\n\n"))
        .collect::<String>();
    let (fs, workspace, editor, mut cx) = open_note(&note, cx).await;
    write(&editor, "Sentence 3 ", "My sentence ", &mut cx);
    let theirs = "Their sentence.\n\nOne more.\n\nAnd another.";
    let elsewhere = note.replace("Sentence 3 of the note.", theirs);
    write_elsewhere(&fs, &elsewhere, &cx).await;
    editor.update_in(&mut cx, |editor, window, cx| {
        editor.set_scroll_position(gpui::point(0., 60.), window, cx)
    });
    wait(SETTLED, &cx);
    assert!(is_told(&workspace, &editor, &cx));
    assert_eq!(first_line(&editor, &mut cx), "Sentence 30 of the note.");

    let (workspace, editor, mut cx) = restart(
        workspace,
        editor,
        fs.clone(),
        &mut cx,
        async |_: &FakeFs, _: &VisualTestContext| {},
    )
    .await;
    wait(SETTLED, &cx);
    assert!(is_told(&workspace, &editor, &cx));
    assert_eq!(first_line(&editor, &mut cx), "Sentence 30 of the note.");

    answer(&editor, keep_both_in_place, &mut cx);
    let both = page(&editor, &cx);
    assert!(both.contains("My sentence of the note.") && both.contains(theirs));
    assert_eq!(file(&fs).await, both);
    assert_eq!(first_line(&editor, &mut cx), "Sentence 30 of the note.");
}

/// Nobody can tell any more what the two versions started from, so not even changes in
/// different blocks are joined by themselves: one of them could be a deletion.
#[gpui::test]
async fn nothing_is_joined_by_itself_after_a_restart(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    write(&editor, "First.", "Mine.", &mut cx);
    let mine = page(&editor, &cx);
    let elsewhere = NOTE.replace("Fourth.", "Theirs.");
    let (workspace, editor, cx) = restart(
        workspace,
        editor,
        fs.clone(),
        &mut cx,
        async |fs: &FakeFs, cx: &VisualTestContext| write_elsewhere(fs, &elsewhere, cx).await,
    )
    .await;
    wait(SETTLED, &cx);
    assert!(is_told(&workspace, &editor, &cx));
    assert_eq!(page(&editor, &cx), mine);
    assert_eq!(file(&fs).await, elsewhere);
}

#[gpui::test]
async fn what_was_typed_right_before_quitting_reaches_the_file(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    write(&editor, "Second.", "Mine.", &mut cx);
    let mine = page(&editor, &cx);
    let (workspace, editor, cx) = restart(
        workspace,
        editor,
        fs.clone(),
        &mut cx,
        async |_: &FakeFs, _: &VisualTestContext| {},
    )
    .await;
    assert_eq!(file(&fs).await, NOTE);
    wait(AUTOSAVE_DELAY + AUTOSAVE_GRACE, &cx);
    assert_eq!(page(&editor, &cx), mine);
    assert_eq!(file(&fs).await, mine);
    assert!(!is_told(&workspace, &editor, &cx));
}

#[gpui::test]
async fn writing_in_a_deleted_note_is_told(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    delete_elsewhere(&fs, &cx).await;
    wait(SETTLED, &cx);
    assert!(
        !is_told(&workspace, &editor, &cx),
        "nothing on the page is lost by reading it"
    );
    write(&editor, "Second.", "Mine.", &mut cx);
    wait(SETTLED, &cx);
    assert!(is_told(&workspace, &editor, &cx));
    assert!(!fs.is_file(Path::new(path!("/notes/note.md"))).await);

    let (workspace, editor, mut cx) = restart(
        workspace,
        editor,
        fs.clone(),
        &mut cx,
        async |_: &FakeFs, _: &VisualTestContext| {},
    )
    .await;
    let cx = &mut cx;
    wait(SETTLED, cx);
    assert!(is_told(&workspace, &editor, cx));
    assert!(page(&editor, cx).contains("Mine."));

    answer(&editor, Keeper::keep_this, cx);
    assert_eq!(file(&fs).await, page(&editor, cx));
    assert!(!is_told(&workspace, &editor, cx));
    write(&editor, "Fourth.", "More.", cx);
    wait(SETTLED, cx);
    assert_eq!(file(&fs).await, page(&editor, cx));
}

/// Some programs save by deleting a file and writing it again.
#[gpui::test]
async fn a_note_deleted_for_a_moment_is_not_told(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write(&editor, "First.", "Mine.", cx);
    delete_elsewhere(&fs, cx).await;
    for _ in 0..6 {
        assert!(!is_told(&workspace, &editor, cx));
        wait(Duration::from_millis(50), cx);
    }
    write_elsewhere(&fs, &NOTE.replace("Fourth.", "Theirs."), cx).await;
    for _ in 0..60 {
        wait(Duration::from_millis(50), cx);
        assert!(!is_told(&workspace, &editor, cx));
    }
    let both = NOTE
        .replace("First.", "Mine.")
        .replace("Fourth.", "Theirs.");
    assert_eq!(page(&editor, cx), both);
    assert_eq!(file(&fs).await, both);
}

#[gpui::test]
async fn a_second_window_is_told_too(cx: &mut TestAppContext) {
    let (fs, _first_workspace, first, mut first_cx) = open_note(NOTE, cx).await;
    let (workspace, second, mut second_cx) =
        open_window(fs.clone(), path!("/notes").as_ref(), "note.md", cx).await;
    write(&second, "Second.", "Mine.", &mut second_cx);
    write(&first, "Second.", "Theirs.", &mut first_cx);
    first_cx.dispatch_action(Save { save_intent: None });
    wait(SETTLED, &second_cx);
    assert!(is_told(&workspace, &second, &second_cx));
    assert_eq!(file(&fs).await, NOTE.replace("Second.", "Theirs."));

    answer(&second, keep_both, &mut second_cx);
    wait(SETTLED, &second_cx);
    let both = NOTE.replace("Second.", "Mine.\n\nTheirs.");
    assert_eq!(file(&fs).await, both);
    assert_eq!(page(&second, &second_cx), both);
    assert_eq!(page(&first, &first_cx), both, "the first window follows");
}

#[gpui::test]
async fn a_note_opened_again_is_told_again(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write(&editor, "Second.", "Mine.", cx);
    write_elsewhere(&fs, &NOTE.replace("Second.", "Theirs."), cx).await;
    wait(SETTLED, cx);
    assert!(is_told(&workspace, &editor, cx));

    let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());
    pane.update_in(cx, |pane, window, cx| {
        pane.remove_item(editor.entity_id(), false, false, window, cx)
    });
    cx.run_until_parked();
    assert!(!is_told(&workspace, &editor, cx));

    pane.update_in(cx, |pane, window, cx| {
        pane.add_item(Box::new(editor.clone()), true, true, None, window, cx)
    });
    wait(SETTLED, cx);
    assert!(is_told(&workspace, &editor, cx));
}

#[gpui::test]
async fn a_note_also_open_for_reading_is_told(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    let reading = workspace.update_in(cx, |workspace, window, cx| {
        let buffer = note_buffer(&editor, cx).unwrap();
        let project = workspace.project().clone();
        let reading = cx.new(|cx| {
            let mut editor = Editor::for_buffer(buffer, Some(project), window, cx);
            editor.set_read_only(true);
            editor
        });
        workspace.split_item(
            workspace::SplitDirection::Right,
            Box::new(reading.clone()),
            window,
            cx,
        );
        reading
    });
    cx.run_until_parked();
    write(&editor, "Second.", "Mine.", cx);
    write_elsewhere(&fs, &NOTE.replace("Second.", "Theirs."), cx).await;
    wait(SETTLED, cx);
    assert!(is_told(&workspace, &editor, cx));
    assert_eq!(key(&editor, cx), key(&reading, cx));

    answer(&editor, keep_both, cx);
    assert!(!is_told(&workspace, &editor, cx));
    assert_eq!(file(&fs).await, page(&reading, cx));
}

struct Reading;

impl editor::Addon for Reading {
    fn is_page(&self) -> bool {
        true
    }

    fn to_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[gpui::test]
async fn a_note_in_reading_mode_is_told_and_saved(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write(&editor, "Second.", "Mine.", cx);
    write_elsewhere(&fs, &NOTE.replace("Second.", "Theirs."), cx).await;
    editor.update(cx, |editor, cx| {
        editor.register_addon(Reading);
        editor.page_changed(cx);
    });
    wait(SETTLED, cx);
    assert!(is_told(&workspace, &editor, cx));

    answer(&editor, keep_both, cx);
    let both = NOTE.replace("Second.", "Mine.\n\nTheirs.");
    assert_eq!(file(&fs).await, both);
    assert_eq!(page(&editor, cx), both);
    assert!(!is_told(&workspace, &editor, cx));
    let undo = cx.read(|cx| undo_name(&editor, cx));
    assert_eq!(undo, "Out of reading mode, Undo");
}

#[gpui::test]
async fn sweeping_the_messages_away_leaves_the_notice(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write(&editor, "Second.", "Mine.", cx);
    write_elsewhere(&fs, &NOTE.replace("Second.", "Theirs."), cx).await;
    wait(SETTLED, cx);
    workspace.update(cx, |workspace, cx| workspace.clear_all_notifications(cx));
    assert!(is_told(&workspace, &editor, cx));
    write(&editor, "Fourth.", "More.", cx);
    wait(SETTLED, cx);
    assert!(is_told(&workspace, &editor, cx));
}

#[gpui::test]
async fn other_files_are_never_joined(cx: &mut TestAppContext) {
    let fs = notes(cx, NOTE).await;
    let (workspace, editor, mut cx) =
        open_window(fs.clone(), path!("/notes").as_ref(), "data.txt", cx).await;
    let cx = &mut cx;
    let data = Path::new(path!("/notes/data.txt"));
    write(&editor, "First.", "Mine.", cx);
    let elsewhere = NOTE.replace("Fourth.", "Theirs.");
    fs.write(data, elsewhere.as_bytes()).await.unwrap();
    wait(SETTLED, cx);
    assert!(is_told(&workspace, &editor, cx));
    assert_eq!(fs.load(data).await.unwrap(), elsewhere);

    cx.dispatch_action(Save { save_intent: None });
    assert!(cx.has_pending_prompt(), "asks as before");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();

    answer(&editor, Keeper::keep_this, cx);
    assert_eq!(fs.load(data).await.unwrap(), page(&editor, cx));
    assert!(!is_told(&workspace, &editor, cx));
}

/// Another program has written the note, and saving over that keeps its version before it fails.
#[gpui::test]
async fn what_a_failed_save_kept_is_told_of(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write(&editor, "Second.", "Mine.", cx);
    fs.set_cannot_change_places(true);
    fs.set_read_only_path(path!("/notes/note.md").as_ref());
    fs.pause_events();
    let theirs = NOTE.replace("Fourth.", "Theirs.");
    fs.insert_file(path!("/notes/note.md"), theirs.clone().into())
        .await;
    let buffer = cx.read(|cx| note_buffer(&editor, cx).unwrap());
    let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
    let save = project.update(cx, |project, cx| project.save_buffer(buffer, cx));
    assert!(save.await.is_err());
    wait(SETTLED, cx);
    assert!(is_kept(fs.as_ref(), "Theirs.", cx).await);
    assert_eq!(file(&fs).await, theirs);
    assert!(page(&editor, cx).contains("Mine."));
}

/// Autosave that fails only writes a line into the log.
#[cfg(unix)]
#[gpui::test]
async fn a_note_that_cannot_be_saved_is_told(cx: &mut TestAppContext) {
    use std::{fs, os::unix::fs::PermissionsExt as _};

    init_test(cx);
    cx.executor().allow_parking();
    let folder = TempTree::new(json!({ "note.md": NOTE }));
    let path = folder.path().join("note.md");
    let _kept = keep_elsewhere(cx);
    let real_fs = RealFs::new(None, cx.executor());
    let (workspace, editor, mut cx) = open_window(real_fs, folder.path(), "note.md", cx).await;
    let cx = &mut cx;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();
    write(&editor, "Second.", "Mine.", cx);
    for _ in 0..200 {
        wait(Duration::from_millis(100), cx);
        if is_told(&workspace, &editor, cx) {
            break;
        }
        cx.background_executor
            .spawn(async { std::thread::sleep(Duration::from_millis(5)) })
            .await;
    }
    assert!(is_told(&workspace, &editor, cx));
    assert_eq!(fs::read_to_string(&path).unwrap(), NOTE);

    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    answer(&editor, Keeper::try_again, cx);
    for _ in 0..200 {
        wait(Duration::from_millis(100), cx);
        if !is_told(&workspace, &editor, cx) && fs::read_to_string(&path).unwrap() != NOTE {
            break;
        }
        cx.background_executor
            .spawn(async { std::thread::sleep(Duration::from_millis(5)) })
            .await;
    }
    assert_eq!(fs::read_to_string(&path).unwrap(), page(&editor, cx));
    assert!(!is_told(&workspace, &editor, cx));
}

#[test]
fn says_when() {
    let at = |day, hour, minute| {
        Local
            .with_ymd_and_hms(2026, 12, day, hour, minute, 0)
            .unwrap()
    };
    let now = at(23, 0, 5);
    assert_eq!(when(at(23, 0, 1), now), "today at 00:01");
    assert_eq!(when(at(22, 23, 59), now), "yesterday at 23:59");
    assert_eq!(when(at(3, 9, 0), now), "on 3 December");
}

/// Saving by hand looks at the file as autosave does.
#[gpui::test]
async fn saving_by_hand_notices_a_change_not_yet_reported(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    fs.pause_events();
    write(&editor, "Second.", "Mine.", cx);
    write_elsewhere(&fs, &NOTE.replace("Second.", "Theirs."), cx).await;
    cx.dispatch_action(Save { save_intent: None });
    wait(SETTLED, cx);
    assert!(!cx.has_pending_prompt());
    let both = NOTE.replace("Second.", "Mine.\n\nTheirs.");
    assert_eq!(file(&fs).await, both);
    assert_eq!(page(&editor, cx), both);
    assert!(!is_told(&workspace, &editor, cx));

    // A page nobody has typed in follows the file.
    let elsewhere = both.replace("Fourth.", "Even more.");
    set_earlier_time(&fs);
    write_elsewhere(&fs, &elsewhere, cx).await;
    cx.dispatch_action(Save { save_intent: None });
    wait(SETTLED, cx);
    assert_eq!(file(&fs).await, elsewhere);
    assert_eq!(page(&editor, cx), elsewhere);
}

#[gpui::test]
async fn closing_a_tab_notices_a_change_not_yet_reported(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    close_before_the_change_is_reported(&fs, &workspace, &editor, &mut cx).await;
}

#[gpui::test]
async fn closing_a_tab_notices_an_unreported_change_with_an_earlier_time(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    set_earlier_time(&fs);
    close_before_the_change_is_reported(&fs, &workspace, &editor, &mut cx).await;
}

async fn close_before_the_change_is_reported(
    fs: &FakeFs,
    workspace: &Entity<Workspace>,
    editor: &Entity<Editor>,
    cx: &mut VisualTestContext,
) {
    fs.pause_events();
    write(editor, "Second.", "Mine.", cx);
    let elsewhere = NOTE.replace("Second.", "Theirs.");
    write_elsewhere(fs, &elsewhere, cx).await;
    let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());
    let close = pane.update_in(cx, |pane, window, cx| {
        pane.close_active_item(&workspace::CloseActiveItem::default(), window, cx)
    });
    // Before autosave is due.
    for _ in 0..8 {
        wait(Duration::from_millis(100), cx);
    }
    assert_eq!(file(fs).await, elsewhere);
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    close.await.unwrap();
    assert!(page(editor, cx).contains("Mine."));
}

/// An agent that read the note before the student went on writing in it writes its copy back.
#[gpui::test]
async fn an_old_copy_does_not_take_out_what_was_written_here(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write(&editor, "First.", "First.\n\nWritten here.", cx);
    wait(SETTLED, cx);
    let saved = page(&editor, cx);
    assert_eq!(file(&fs).await, saved);

    write(&editor, "Fourth.", "Mine.", cx);
    let old_copy = NOTE.replace("# Beam", "# Beams");
    write_elsewhere(&fs, &old_copy, cx).await;
    wait(SETTLED, cx);
    assert!(is_told(&workspace, &editor, cx));
    assert_eq!(file(&fs).await, old_copy);
    answer(&editor, keep_both, cx);
    let both = saved
        .replace("# Beam", "# Beams")
        .replace("Fourth.", "Mine.");
    assert_eq!(page(&editor, cx), both);
    assert_eq!(file(&fs).await, both);

    // With nothing unsaved the page follows the file, but not without saying so.
    wait(Duration::from_secs(10), cx);
    write_elsewhere(&fs, &both.replace("Third.", "Third.\n\nTheirs."), cx).await;
    wait(SETTLED, cx);
    assert_eq!(kept_lines(cx), []);
    write_elsewhere(&fs, &old_copy, cx).await;
    wait(SETTLED, cx);
    assert_eq!(page(&editor, cx), old_copy);
    assert!(is_kept(fs.as_ref(), "Written here.", cx).await);
    undo(&editor, cx);
    assert!(page(&editor, cx).contains("Written here."));
}

#[gpui::test]
async fn a_file_that_ends_early_is_asked_about(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write(&editor, "First.", "Mine.", cx);
    write_elsewhere(&fs, &NOTE[..NOTE.find("ird.").unwrap()], cx).await;
    wait(SETTLED, cx);
    assert!(is_told(&workspace, &editor, cx));
    assert_eq!(page(&editor, cx), NOTE.replace("First.", "Mine."));
    answer(&editor, keep_both, cx);
    assert!(file(&fs).await.contains("Third.\n\nFourth."));
}

async fn open_new_note(
    cx: &mut TestAppContext,
) -> (
    Arc<FakeFs>,
    Entity<Workspace>,
    Entity<Editor>,
    VisualTestContext,
) {
    let fs = notes(cx, NOTE).await;
    let (workspace, editor, mut cx) =
        open_window(fs.clone(), path!("/notes").as_ref(), "new.md", cx).await;
    editor.update_in(&mut cx, |editor, window, cx| {
        editor.insert("Mine.\n", window, cx)
    });
    cx.run_until_parked();
    (fs, workspace, editor, cx)
}

#[gpui::test]
async fn a_note_without_a_file_gets_one(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_new_note(cx).await;
    let cx = &mut cx;
    let path = Path::new(path!("/notes/new.md"));
    assert!(!fs.is_file(path).await);
    wait(AUTOSAVE_DELAY + AUTOSAVE_GRACE, cx);
    assert_eq!(fs.load(path).await.unwrap(), "Mine.\n");
    editor.update_in(cx, |editor, window, cx| {
        editor.insert("More.\n", window, cx)
    });
    wait(AUTOSAVE_DELAY, cx);
    assert_eq!(fs.load(path).await.unwrap(), "Mine.\nMore.\n");
    assert!(!is_told(&workspace, &editor, cx));
}

#[gpui::test]
async fn a_file_made_while_closed_is_not_overwritten(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_new_note(cx).await;
    let path = Path::new(path!("/notes/new.md"));
    let (workspace, editor, cx) = restart(
        workspace,
        editor,
        fs.clone(),
        &mut cx,
        async |fs: &FakeFs, _: &VisualTestContext| {
            fs.write(path, b"Theirs.\n").await.unwrap();
        },
    )
    .await;
    wait(Duration::from_secs(10), &cx);
    assert_eq!(page(&editor, &cx), "Mine.\n");
    assert_eq!(fs.load(path).await.unwrap(), "Theirs.\n");
    assert!(is_told(&workspace, &editor, &cx));
}

/// The file can change once more while the two versions are being put together.
#[gpui::test]
async fn only_the_version_that_was_read_is_written_over(cx: &mut TestAppContext) {
    let (fs, _workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write(&editor, "Second.", "Mine.", cx);
    write_elsewhere(&fs, &NOTE.replace("Second.", "Theirs."), cx).await;
    fs.pause_events();
    let of_now = cx.update(|window, cx| {
        let editor = editor.clone();
        window.spawn(cx, async move |cx| {
            let versions = Versions::of(&editor, None, cx).await.unwrap();
            let was_latest = versions.are_latest(cx).await;
            (versions, was_latest)
        })
    });
    let (versions, was_latest) = of_now.await;
    assert!(was_latest);
    write_elsewhere(&fs, &NOTE.replace("Second.", "Later."), cx).await;
    let is_latest = cx
        .update(|window, cx| window.spawn(cx, async move |cx| versions.are_latest(cx).await))
        .await;
    assert!(!is_latest);
}

#[gpui::test]
async fn undoing_the_other_version_later_is_told(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write(&editor, "First.", "Mine.", cx);
    write_elsewhere(&fs, &NOTE.replace("Fourth.", "Theirs."), cx).await;
    wait(SETTLED, cx);
    let both = page(&editor, cx);
    assert!(both.contains("Theirs."));
    wait(Duration::from_secs(10), cx);
    write(&editor, "Second.", "More.", cx);
    undo(&editor, cx);
    assert_eq!(page(&editor, cx), both);
    assert!(!is_said_to_be_mended(&workspace, &editor, cx));
    undo(&editor, cx);
    assert!(!page(&editor, cx).contains("Theirs."));
    wait(SETTLED, cx);
    assert!(is_kept(fs.as_ref(), "Theirs.", cx).await);
}

#[gpui::test]
async fn accents_survive_another_encoding(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write(&editor, "Second.", "Mine.", cx);
    let path = Path::new(path!("/notes/note.md"));
    let theirs = "La poutre est chargée et le problème reste entier après la mise à l'épreuve.\n";
    let bytes = theirs
        .chars()
        .map(|character| character as u8)
        .collect::<Vec<_>>();
    fs.write(path, &bytes).await.unwrap();
    wait(SETTLED, cx);
    assert!(is_told(&workspace, &editor, cx));
    answer(&editor, Keeper::take_the_other, cx);
    assert_eq!(page(&editor, cx), theirs);
}

fn close_tab(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Task<anyhow::Result<()>> {
    let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());
    let close = pane.update_in(cx, |pane, window, cx| {
        pane.close_active_item(&workspace::CloseActiveItem::default(), window, cx)
    });
    cx.run_until_parked();
    close
}

fn has_tabs(workspace: &Entity<Workspace>, cx: &VisualTestContext) -> bool {
    workspace.read_with(cx, |workspace, cx| workspace.active_item(cx).is_some())
}

#[gpui::test]
async fn closing_a_tab_can_keep_both(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write(&editor, "Second.", "Mine.", cx);
    write_elsewhere(&fs, &NOTE.replace("Second.", "Theirs."), cx).await;
    wait(SETTLED, cx);
    let close = close_tab(&workspace, cx);
    cx.simulate_prompt_answer("Keep both");
    wait(SETTLED, cx);
    close.await.unwrap();
    let both = NOTE.replace("Second.", "Mine.\n\nTheirs.");
    assert_eq!(file(&fs).await, both);
    assert!(!has_tabs(&workspace, cx));
}

/// Closed at once, before what needs no answer was joined by itself.
#[gpui::test]
async fn closing_a_tab_at_once_joins_changes_in_different_blocks(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write(&editor, "Third.", "Mine.", cx);
    write_elsewhere(&fs, &NOTE.replace("First.", "Theirs."), cx).await;
    let close = close_tab(&workspace, cx);
    cx.simulate_prompt_answer("Keep both");
    wait(SETTLED, cx);
    close.await.unwrap();
    let both = NOTE.replace("First.", "Theirs.").replace("Third.", "Mine.");
    assert_eq!(file(&fs).await, both);
    assert!(!has_tabs(&workspace, cx));
}

/// The question can stand there while the two versions are joined behind it.
#[gpui::test]
async fn an_answer_that_comes_late_changes_nothing(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write(&editor, "Third.", "Mine.", cx);
    write_elsewhere(&fs, &NOTE.replace("First.", "Theirs."), cx).await;
    let close = close_tab(&workspace, cx);
    wait(SETTLED, cx);
    let both = NOTE.replace("First.", "Theirs.").replace("Third.", "Mine.");
    assert_eq!(file(&fs).await, both);
    cx.simulate_prompt_answer("Keep both");
    wait(SETTLED, cx);
    close.await.unwrap();
    assert_eq!(file(&fs).await, both);
    assert!(!has_tabs(&workspace, cx));
}

/// A note that could not be written when it was closed comes back read-only.
#[cfg(unix)]
#[gpui::test]
async fn a_note_that_cannot_be_saved_is_told_after_a_restart(cx: &mut TestAppContext) {
    use std::{fs, os::unix::fs::PermissionsExt as _};

    async fn wait_until(cx: &VisualTestContext, is_so: impl Fn() -> bool) {
        for _ in 0..200 {
            wait(Duration::from_millis(100), cx);
            if is_so() {
                break;
            }
            cx.background_executor
                .spawn(async { std::thread::sleep(Duration::from_millis(5)) })
                .await;
        }
    }

    init_test(cx);
    cx.executor().allow_parking();
    let folder = TempTree::new(json!({ "note.md": NOTE }));
    let path = folder.path().join("note.md");
    let _kept = keep_elsewhere(cx);
    let real_fs = RealFs::new(None, cx.executor());
    let (workspace, editor, mut cx) =
        open_window(real_fs.clone(), folder.path(), "note.md", cx).await;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();
    write(&editor, "Second.", "Mine.", &mut cx);
    let (workspace, editor, mut cx) = restart_in(
        folder.path(),
        workspace,
        editor,
        real_fs,
        &mut cx,
        async |_: &VisualTestContext| {},
    )
    .await;
    let cx = &mut cx;
    wait_until(cx, || is_told(&workspace, &editor, cx)).await;
    assert!(is_told(&workspace, &editor, cx));
    assert_eq!(fs::read_to_string(&path).unwrap(), NOTE);

    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    answer(&editor, Keeper::try_again, cx);
    wait_until(cx, || {
        !is_told(&workspace, &editor, cx) && fs::read_to_string(&path).unwrap() != NOTE
    })
    .await;
    assert_eq!(fs::read_to_string(&path).unwrap(), page(&editor, cx));
    assert!(page(&editor, cx).contains("Mine."));
    assert!(!is_told(&workspace, &editor, cx));
}

const STRIP: &str = "suzuri-not-being-saved";

fn draw(cx: &mut VisualTestContext) {
    for _ in 0..2 {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }
}

/// What is being written stays in view, whatever has to be said about it.
#[gpui::test]
async fn the_notice_covers_nothing(cx: &mut TestAppContext) {
    let note = (0..60)
        .map(|index| format!("Sentence {index} of the note.\n\n"))
        .collect::<String>();
    let (fs, workspace, editor, mut cx) = open_note(&note, cx).await;
    let cx = &mut cx;
    cx.simulate_resize(gpui::size(gpui::px(760.), gpui::px(900.)));
    write(&editor, "Sentence 59", "My sentence", cx);
    editor.update_in(cx, |editor, window, cx| {
        editor.move_to_end(&Default::default(), window, cx)
    });
    draw(cx);
    assert!(cx.debug_bounds(STRIP).is_none());
    let height_before = editor.read_with(cx, |editor, _| editor.last_bounds().unwrap().size.height);

    let elsewhere = note.replace("Sentence 59", "Their sentence");
    write_elsewhere(&fs, &elsewhere, cx).await;
    wait(SETTLED, cx);
    draw(cx);
    assert!(is_told(&workspace, &editor, cx));
    let strip = cx.debug_bounds(STRIP).expect("it is said");
    let (page, cursor) = editor.read_with(cx, |editor, cx| {
        let cursor = editor.pixel_position_of_cursor(cx).unwrap();
        (*editor.last_bounds().unwrap(), cursor)
    });
    assert!(page.bottom() <= strip.top(), "{page:?} {strip:?}");
    assert!(
        cursor.y < strip.top() - gpui::px(5.),
        "{cursor:?} {strip:?}"
    );
    let taken = height_before - page.size.height;
    assert!(taken < gpui::px(50.), "it is one line, not {taken}");
    assert!(
        workspace.read_with(cx, |workspace, _| workspace.notification_ids().is_empty()),
        "nothing lies over the page"
    );

    answer(&editor, keep_both, cx);
    draw(cx);
    assert!(cx.debug_bounds(STRIP).is_none());
}

/// However many notes are in trouble, there is one line, about the note in front.
#[gpui::test]
async fn one_notice_is_for_the_note_in_front(cx: &mut TestAppContext) {
    let fs = notes(cx, NOTE).await;
    let other_path = Path::new(path!("/notes/other.md"));
    fs.write(other_path, NOTE.as_bytes()).await.unwrap();
    let (workspace, note, mut cx) =
        open_window(fs.clone(), path!("/notes").as_ref(), "note.md", cx).await;
    let cx = &mut cx;
    let worktree_id = cx.read(|cx| {
        let project = workspace.read(cx).project().read(cx);
        project.worktrees(cx).next().unwrap().read(cx).id()
    });
    let other = workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.open_path((worktree_id, rel_path("other.md")), None, true, window, cx)
        })
        .await
        .unwrap()
        .downcast::<Editor>()
        .unwrap();
    write(&note, "Second.", "Mine.", cx);
    write(&other, "Second.", "Mine.", cx);
    let elsewhere = NOTE.replace("Second.", "Theirs.");
    write_elsewhere(&fs, &elsewhere, cx).await;
    fs.write(other_path, elsewhere.as_bytes()).await.unwrap();
    wait(SETTLED, cx);
    draw(cx);
    let one = cx.debug_bounds(STRIP).expect("it is said");
    assert!(one.size.height < gpui::px(50.), "{one:?}");

    // The answer is for the note that is seen.
    let keep_both = cx.debug_bounds("suzuri-answer-Keep both").unwrap();
    cx.simulate_click(keep_both.center(), Default::default());
    wait(SETTLED, cx);
    let both = NOTE.replace("Second.", "Mine.\n\nTheirs.");
    assert_eq!(fs.load(other_path).await.unwrap(), both);
    assert_eq!(file(&fs).await, elsewhere);

    // The other one is not forgotten. The line leads there.
    draw(cx);
    let show = cx.debug_bounds("suzuri-answer-Show it").unwrap();
    cx.simulate_click(show.center(), Default::default());
    draw(cx);
    let active = workspace.read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx));
    assert_eq!(active.as_ref(), Some(&note));
    let keep_both = cx.debug_bounds("suzuri-answer-Keep both").unwrap();
    cx.simulate_click(keep_both.center(), Default::default());
    wait(SETTLED, cx);
    assert_eq!(file(&fs).await, both);
    draw(cx);
    assert!(cx.debug_bounds(STRIP).is_none());
}

async fn prepare_to_close(
    intent: CloseIntent,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) {
    workspace.update(cx, |workspace, _| {
        if workspace.database_id().is_none() {
            workspace.set_random_database_id();
        }
    });
    // The database knows the window, as it does of one that has been open for a moment.
    workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.flush_serialization(window, cx)
        })
        .await;
    let is_ready = workspace.update_in(cx, |workspace, window, cx| {
        workspace.prepare_to_close(intent, window, cx)
    });
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    assert!(is_ready.await.unwrap());
}

/// So that nobody finds an old file who opens it elsewhere the next minute.
#[gpui::test]
async fn quitting_writes_the_file(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write(&editor, "Second.", "Mine.", cx);
    prepare_to_close(CloseIntent::Quit, &workspace, cx).await;
    assert_eq!(file(&fs).await, NOTE.replace("Second.", "Mine."));

    write(&editor, "Fourth.", "More.", cx);
    prepare_to_close(CloseIntent::CloseWindow, &workspace, cx).await;
    assert_eq!(file(&fs).await, page(&editor, cx));
}

#[gpui::test]
async fn quitting_does_not_overwrite_another_version(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    fs.pause_events();
    write(&editor, "Second.", "Mine.", &mut cx);
    let mine = page(&editor, &cx);
    let elsewhere = NOTE.replace("Second.", "Theirs.");
    write_elsewhere(&fs, &elsewhere, &cx).await;
    prepare_to_close(CloseIntent::Quit, &workspace, &mut cx).await;
    assert_eq!(file(&fs).await, elsewhere);

    let (workspace, editor, cx) = restart(
        workspace,
        editor,
        fs.clone(),
        &mut cx,
        async |_: &FakeFs, _: &VisualTestContext| {},
    )
    .await;
    wait(SETTLED, &cx);
    assert!(is_told(&workspace, &editor, &cx));
    assert_eq!(page(&editor, &cx), mine);
    assert_eq!(file(&fs).await, elsewhere);
}

/// The palette has a list of them, and choosing one opens it beside the note, to be read only.
#[gpui::test]
async fn a_kept_version_opens_beside_the_note(cx: &mut TestAppContext) {
    let (fs, workspace, _editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    let list = |workspace: &Workspace, cx: &App| workspace.active_modal::<all_kept::AllKept>(cx);
    cx.dispatch_action(kept::ShowAll);
    assert!(workspace.read_with(cx, list).is_none(), "nothing is kept");

    write_elsewhere(&fs, &NOTE.replace("Fourth.\n", ""), cx).await;
    wait(SETTLED, cx);
    assert_eq!(kept_lines(cx).len(), 1);
    cx.dispatch_action(kept::ShowAll);
    cx.run_until_parked();
    assert!(workspace.read_with(cx, list).is_some());
    cx.dispatch_action(menu::Confirm);
    cx.run_until_parked();
    assert!(workspace.read_with(cx, list).is_none());
    assert_eq!(kept_lines(cx), [], "it is told now");

    let (panes, opened) = workspace.read_with(cx, |workspace, cx| {
        let opened = workspace.active_item(cx).unwrap().downcast::<Editor>();
        (workspace.panes().len(), opened.unwrap())
    });
    assert_eq!(panes, 2);
    assert_eq!(page(&opened, cx), NOTE);
    assert!(opened.read_with(cx, |editor, cx| editor.read_only(cx)));
    let name = opened.read_with(cx, |editor, cx| editor.title(cx).into_owned());
    assert!(name.starts_with("note, "), "{name}");

    // From there an older one is as near.
    cx.dispatch_action(kept::ShowAll);
    cx.run_until_parked();
    assert!(workspace.read_with(cx, list).is_some());
}

/// One key opens what the line is about.
#[gpui::test]
async fn one_key_opens_what_was_kept_last(cx: &mut TestAppContext) {
    for (system, key) in [
        ("windows", "ctrl-k ctrl-v"),
        ("linux", "ctrl-k ctrl-v"),
        ("macos", "cmd-alt-v"),
    ] {
        let mut app = cx.new_app();
        let (fs, workspace, editor, mut cx) = open_note(NOTE, &mut app).await;
        let cx = &mut cx;
        for text in [NOTE.replace("Fourth.\n", ""), "# Beam\n".to_string()] {
            write_elsewhere(&fs, &text, cx).await;
            wait(SETTLED, cx);
        }
        assert_eq!(kept_lines(cx).len(), 1, "the first has all of the second");
        cx.update(|window, cx| {
            let path = format!("keymaps/default-{system}.json");
            let keys = settings::KeymapFile::load_asset_allow_partial_failure(&path, cx).unwrap();
            cx.clear_key_bindings();
            cx.bind_keys(keys);
            window.draw(cx).clear(cx);
            let shown = window.bindings_for_action(&kept::OpenLast);
            let expected = gpui::KeyBinding::new(key, kept::OpenLast, None);
            assert_eq!(shown.len(), 1, "{system}");
            assert_eq!(shown[0].keystrokes(), expected.keystrokes(), "{system}");
        });
        let before = page(&editor, cx);
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
        assert_eq!(kept_lines(cx), []);
        let opened = workspace.read_with(cx, |workspace, cx| workspace.active_item(cx).unwrap());
        let opened = opened.downcast::<Editor>().unwrap();
        assert_eq!(page(&opened, cx), NOTE);
        assert_eq!(
            page(&editor, cx),
            before,
            "{system}: the key typed into the note"
        );
        app.quit();
    }
}

/// An older version is drawn as the note is drawn, at what is not in the note any more, and nothing
/// can be written in it: not by the keys that take out what is drawn either.
async fn older_version_after_a_change(is_read: bool, cx: &mut TestAppContext) {
    let filler = |from: usize| {
        (from..from + 40)
            .map(|row| format!("Paragraph {row}.\n\n"))
            .collect::<String>()
    };
    let formula = "$$\nq = 1200\n$$\n";
    let note = format!("# Kiln\n\n{}{formula}\n{}", filler(0), filler(40));
    let mut desk = arrivals::Desk::new(&note, cx).await;
    if is_read {
        desk.cx
            .dispatch_action(markdown_live_preview::reading::ToggleReadingMode);
        desk.frames(1000);
    }
    let changed = note.replace(formula, "The brick holds.\n");
    write_elsewhere(&desk.fs, &changed, &desk.cx).await;
    wait(SETTLED, &desk.cx);
    desk.cx.dispatch_action(kept::OpenLast);
    desk.frames(1000);

    let opened = desk.workspace.read_with(&desk.cx, |workspace, cx| {
        workspace.active_item(cx).unwrap().downcast::<Editor>()
    });
    let opened = opened.unwrap();
    assert_eq!(page(&opened, &desk.cx), note);
    // Which note and when: in the tab, over its column, in the tooltip and on the window.
    let name = opened.read_with(&desk.cx, |editor, cx| {
        let buffer = editor.buffer().read(cx).as_singleton().unwrap();
        let file = buffer.read(cx).file().unwrap().file_name(cx);
        let kept = &file["note, ".len()..][.."2026-12-25 10.20".len()];
        let kept = chrono::NaiveDateTime::parse_from_str(kept, "%Y-%m-%d %H.%M").unwrap();
        format!("note, {}", kept.format("%-d %b %H:%M"))
    });
    opened.read_with(&desk.cx, |editor, cx| {
        let header = editor
            .breadcrumbs(cx)
            .map(|(parts, _)| parts[0].text.clone());
        let tooltip = editor.tab_tooltip_text(cx);
        let said = [
            editor.title(cx).to_string(),
            editor.tab_content_text(0, cx).into(),
        ];
        assert_eq!(said, [name.clone(), name.clone()], "read: {is_read}");
        assert_eq!(
            [tooltip, header],
            [Some(name.clone().into()), Some(name.clone().into())]
        );
    });
    assert_eq!(desk.cx.window_title(), Some(format!("notes — {name}")));
    // No folder under it, and a second column of it says the same.
    let second = desk.cx.update(|window, cx| {
        opened.update(cx, |editor, cx| {
            assert_eq!(editor.tab_description(1, cx), None);
            cx.new(|cx| editor.clone(window, cx))
        })
    });
    second.read_with(&desk.cx, |editor, cx| {
        assert_eq!(editor.tab_content_text(0, cx), name);
    });
    // Also where a title of the reader's own comes out empty.
    desk.cx.update(|_, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.workspace.window_title_format = Some("${nothing}".into());
            })
        })
    });
    desk.cx.run_until_parked();
    assert_eq!(desk.cx.window_title(), Some(format!("notes — {name}")));
    let formulas = desk.cx.update(|_, cx| {
        let formulas = markdown_live_preview::formulas_on_page(&opened, cx);
        formulas.len()
    });
    assert_eq!(formulas, 1, "drawn, and on screen; read: {is_read}");
    assert!(opened.read_with(&desk.cx, |editor, cx| editor.read_only(cx)));

    // Just behind the formula, where one key would take all of it out.
    opened.update_in(&mut desk.cx, |editor, window, cx| {
        let end = editor.text(cx).find(formula).unwrap() + formula.len() - 1;
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([MultiBufferOffset(end)..MultiBufferOffset(end)])
        });
    });
    desk.cx.dispatch_action(editor::actions::Backspace);
    desk.cx.run_until_parked();
    assert_eq!(page(&opened, &desk.cx), note, "read: {is_read}");
}

#[gpui::test]
async fn an_older_version_is_shown_as_the_note_is(cx: &mut TestAppContext) {
    older_version_after_a_change(false, cx).await;
}

#[gpui::test]
async fn in_a_window_that_reads_an_older_version_is_read(cx: &mut TestAppContext) {
    older_version_after_a_change(true, cx).await;
}
