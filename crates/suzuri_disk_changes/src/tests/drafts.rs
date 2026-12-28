//! Tabs that were left with something unsaved, and what is known of the file they were written for.
//! A row of the database can also be from an older version of the program, which knew less, and this
//! one can come after such a version once more.

use super::*;
use workspace::{SplitDirection, WorkspaceDb};

const PATH: &str = path!("/notes/note.md");
const WINTER: &str = "Fourth, in winter.";

/// Works on the rows as another version of the program does.
async fn in_rows(what: &str, cx: &TestAppContext) {
    let db = cx.read(|cx| WorkspaceDb::global(cx));
    let what = what.to_string();
    let done = db.write(move |connection| connection.exec(&what)?());
    done.await.unwrap();
}

async fn time_of_note(fs: &FakeFs) -> SystemTime {
    let metadata = fs.metadata(PATH.as_ref()).await.unwrap().unwrap();
    metadata.mtime.timestamp_for_user()
}

/// As a sync does it that keeps the times.
async fn write_with_the_same_time(fs: &FakeFs, text: &str, cx: &VisualTestContext) {
    let time = time_of_note(fs).await;
    fs.set_next_mtime(time - Duration::from_nanos(100));
    write_elsewhere(fs, text, cx).await;
    assert_eq!(time_of_note(fs).await, time);
}

fn in_winter() -> String {
    NOTE.replace("Fourth.", WINTER)
}

/// The draft is there, is saved by itself, and nothing is asked.
async fn comes_back_undisturbed(
    text: &str,
    fs: &FakeFs,
    workspace: &Entity<Workspace>,
    editor: &Entity<Editor>,
    cx: &VisualTestContext,
) {
    for _ in 0..2 {
        assert_eq!(page(editor, cx), text);
        assert!(!is_told(workspace, editor, cx));
        assert!(!cx.has_pending_prompt());
        wait(SETTLED, cx);
    }
    assert_eq!(file(fs).await, text);
}

#[gpui::test]
async fn a_draft_of_the_version_before_asks_nothing(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    write(&editor, "First.", "Mine.", &mut cx);
    let (workspace, editor, cx) = restart(
        workspace,
        editor,
        fs.clone(),
        &mut cx,
        async |_: &FakeFs, cx: &VisualTestContext| {
            in_rows("UPDATE editors SET base_digest = NULL", cx).await;
        },
    )
    .await;
    let mine = NOTE.replace("First.", "Mine.");
    comes_back_undisturbed(&mine, &fs, &workspace, &editor, &cx).await;
    assert!(is_kept(fs.as_ref(), NOTE, &cx).await);
}

/// This version left a draft. The older one saved it, left another one in the same row, and did not
/// touch what it does not know.
#[gpui::test]
async fn a_draft_from_after_going_back_asks_nothing(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    write(&editor, "First.", "Mine.", &mut cx);
    let mine = in_winter().replace("First.", "Mine.");
    let (workspace, editor, cx) = restart(
        workspace,
        editor,
        fs.clone(),
        &mut cx,
        async |fs: &FakeFs, cx: &VisualTestContext| {
            write_elsewhere(fs, &in_winter(), cx).await;
            let time = time_of_note(fs).await;
            let time = time.duration_since(SystemTime::UNIX_EPOCH).unwrap();
            let (seconds, nanos) = (time.as_secs(), time.subsec_nanos());
            in_rows(
                &format!(
                    "UPDATE editors SET contents = '{mine}', mtime_seconds = {seconds}, \
                     mtime_nanos = {nanos}"
                ),
                cx,
            )
            .await;
        },
    )
    .await;
    comes_back_undisturbed(&mine, &fs, &workspace, &editor, &cx).await;
}

/// The version before wrote a draft down under the note's own name, and nothing of where its link led.
const AS_THE_VERSION_BEFORE: &str =
    "UPDATE editors SET file_read = NULL, buffer_path = CAST(path AS TEXT)";

/// Makes `note.md` a link to another file with this text.
async fn link_note_to(name: &str, text: &str, fs: &FakeFs) {
    let target = Path::new(path!("/notes")).join(name);
    fs.insert_file(&target, text.as_bytes().to_vec()).await;
    fs.remove_file(PATH.as_ref(), Default::default())
        .await
        .unwrap();
    fs.insert_symlink(PATH, target).await;
}

#[gpui::test]
async fn a_draft_of_the_version_before_in_a_linked_note_asks_nothing(cx: &mut TestAppContext) {
    let fs = notes(cx, NOTE).await;
    link_note_to("real.md", NOTE, &fs).await;
    let (workspace, editor, mut cx) =
        open_window(fs.clone(), path!("/notes").as_ref(), "note.md", cx).await;
    write(&editor, "First.", "Mine.", &mut cx);
    let (workspace, editor, cx) = restart(
        workspace,
        editor,
        fs.clone(),
        &mut cx,
        async |_: &FakeFs, cx: &VisualTestContext| in_rows(AS_THE_VERSION_BEFORE, cx).await,
    )
    .await;
    let mine = NOTE.replace("First.", "Mine.");
    comes_back_undisturbed(&mine, &fs, &workspace, &editor, &cx).await;
}

#[gpui::test]
async fn a_draft_of_the_version_before_asks_where_the_link_leads_elsewhere(
    cx: &mut TestAppContext,
) {
    let fs = notes(cx, NOTE).await;
    link_note_to("real.md", NOTE, &fs).await;
    let (workspace, editor, mut cx) =
        open_window(fs.clone(), path!("/notes").as_ref(), "note.md", cx).await;
    write(&editor, "First.", "Mine.", &mut cx);
    let (workspace, editor, cx) = restart(
        workspace,
        editor,
        fs.clone(),
        &mut cx,
        async |fs: &FakeFs, cx: &VisualTestContext| {
            in_rows(AS_THE_VERSION_BEFORE, cx).await;
            link_note_to("other.md", &in_winter(), fs).await;
        },
    )
    .await;
    wait(SETTLED, &cx);
    assert!(is_told(&workspace, &editor, &cx));
    assert!(page(&editor, &cx).contains("Mine."));
    assert_eq!(file(&fs).await, in_winter());
}

/// A tab of the version before can take the row of a note behind a link, and leaves what it does
/// not know.
#[gpui::test]
async fn a_link_that_another_note_left_in_the_row_is_not_taken(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    write(&editor, "First.", "Mine.", &mut cx);
    let (workspace, editor, cx) = restart(
        workspace,
        editor,
        fs.clone(),
        &mut cx,
        async |_: &FakeFs, cx: &VisualTestContext| {
            let other = path!("/notes/other.md");
            let left = format!("UPDATE editors SET file_read = CAST('{other}' AS BLOB)");
            in_rows(&left, cx).await;
        },
    )
    .await;
    let mine = NOTE.replace("First.", "Mine.");
    comes_back_undisturbed(&mine, &fs, &workspace, &editor, &cx).await;
}

/// A sync can write the same text again.
#[gpui::test]
async fn a_draft_asks_nothing_when_its_file_only_got_another_time(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    write(&editor, "First.", "Mine.", &mut cx);
    let (workspace, editor, cx) = restart(
        workspace,
        editor,
        fs.clone(),
        &mut cx,
        async |fs: &FakeFs, cx: &VisualTestContext| write_elsewhere(fs, NOTE, cx).await,
    )
    .await;
    let mine = NOTE.replace("First.", "Mine.");
    comes_back_undisturbed(&mine, &fs, &workspace, &editor, &cx).await;
    assert_eq!(kept_lines(&cx), []);
}

/// The clock cannot distinguish an old draft from an edit made elsewhere.
#[gpui::test]
async fn what_came_with_the_same_time_is_kept_beside_an_older_draft(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    write(&editor, "First.", "Mine.", &mut cx);
    let (_workspace, editor, cx) = restart(
        workspace,
        editor,
        fs.clone(),
        &mut cx,
        async |fs: &FakeFs, cx: &VisualTestContext| {
            in_rows("UPDATE editors SET base_digest = NULL", cx).await;
            write_with_the_same_time(fs, &in_winter(), cx).await;
        },
    )
    .await;
    wait(SETTLED, &cx);
    assert!(page(&editor, &cx).contains("Mine."));
    let (store, fs) = cx.read(|cx| KeptVersions::store(cx)).unwrap();
    let versions = store.versions(fs.as_ref(), PATH.as_ref()).await.unwrap();
    let mut texts = Vec::new();
    for kept in versions {
        texts.push(fs.load(&kept.path).await.unwrap());
    }
    assert!(texts.contains(&in_winter()), "{texts:?}");
    assert!(is_kept(fs.as_ref(), WINTER, &cx).await);
}

/// The times say nothing about it at the second start either.
#[gpui::test]
async fn a_question_stands_over_two_starts(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    write(&editor, "Fourth.", "Mine.", &mut cx);
    let (workspace, editor, mut cx) = restart(
        workspace,
        editor,
        fs.clone(),
        &mut cx,
        async |fs: &FakeFs, cx: &VisualTestContext| {
            write_with_the_same_time(fs, &in_winter(), cx).await;
        },
    )
    .await;
    wait(SETTLED, &cx);
    assert!(is_told(&workspace, &editor, &cx));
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
    assert!(page(&editor, &cx).contains("Mine."));
    assert_eq!(file(&fs).await, in_winter());
}

/// Both tabs come back, and one is not taken for a change that came in between for the other.
#[gpui::test]
async fn a_draft_in_two_columns_comes_back_in_both(cx: &mut TestAppContext) {
    for is_older in [false, true] {
        let program = starts::Program::new(cx).await;
        let (workspace, mut window) = program.open(&[path!("/notes")], cx).await;
        let note = starts::open_file(&workspace, PATH, &mut window).await;
        write(&note, "First.", "Mine.", &mut window);
        let split = workspace.update_in(&mut window, |workspace, window, cx| {
            let pane = workspace.active_pane().clone();
            workspace.split_and_clone(pane, SplitDirection::Right, window, cx)
        });
        split.await.unwrap();
        let saved = starts::quit(&workspace, &mut window).await;
        if is_older {
            in_rows("UPDATE editors SET base_digest = NULL", &window).await;
        } else {
            write_with_the_same_time(&program.fs, &in_winter(), &window).await;
        }
        program.start(starts::Start::Folder, &saved, cx).await;
        let texts = starts::editors(cx)
            .iter()
            .map(|editor| editor.read_with(cx, |editor, cx| editor.text(cx)))
            .collect::<Vec<_>>();
        let mine = NOTE.replace("First.", "Mine.");
        assert_eq!(texts, [mine.clone(), mine], "{is_older}");
        for window in cx.windows() {
            window
                .update(cx, |_, window, _| window.remove_window())
                .unwrap();
        }
        cx.run_until_parked();
    }
}

/// The disk is full, so neither the note nor its draft can be written. Quitting did nothing then,
/// and said nothing.
#[gpui::test]
async fn quitting_says_what_would_be_lost(cx: &mut TestAppContext) {
    for (answer, may_quit) in [("Cancel", false), ("Close Without Saving", true)] {
        let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
        let cx = &mut cx;
        workspace.update(cx, |workspace, _| workspace.set_random_database_id());
        workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.flush_serialization(window, cx)
            })
            .await;
        in_rows(
            "CREATE TRIGGER disk_is_full BEFORE INSERT ON editors
            BEGIN SELECT RAISE(FAIL, 'database or disk is full'); END",
            cx,
        )
        .await;
        fs.set_full(true);
        write(&editor, "First.", "Mine.", cx);
        let is_ready = workspace.update_in(cx, |workspace, window, cx| {
            workspace.prepare_to_close(CloseIntent::Quit, window, cx)
        });
        cx.run_until_parked();
        assert!(cx.has_pending_prompt(), "nothing is said");
        let (said, _) = cx.pending_prompt().unwrap();
        assert!(said.contains("could not be saved"), "{said}");
        cx.simulate_prompt_answer(answer);
        assert_eq!(is_ready.await.unwrap(), may_quit, "{answer}");
        assert!(page(&editor, cx).contains("Mine."));
        cx.update(|window, _| window.remove_window());
        cx.run_until_parked();
    }
}

#[gpui::test]
async fn last_look_an_older_draft_can_have_all_the_paragraphs_in_a_different_order(
    cx: &mut TestAppContext,
) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    write(&editor, "First.", "Mine.", &mut cx);
    let disk = NOTE
        .replace("Fourth.", "Mine.")
        .replace("First.", "Fourth.");
    let (_workspace, editor, cx) = restart(
        workspace,
        editor,
        fs.clone(),
        &mut cx,
        async |fs: &FakeFs, cx: &VisualTestContext| {
            in_rows("UPDATE editors SET base_digest = NULL", cx).await;
            write_with_the_same_time(fs, &disk, cx).await;
        },
    )
    .await;
    wait(SETTLED, &cx);
    assert_eq!(page(&editor, &cx), NOTE.replace("First.", "Mine."));
    assert!(is_kept(fs.as_ref(), &disk, &cx).await);
}
