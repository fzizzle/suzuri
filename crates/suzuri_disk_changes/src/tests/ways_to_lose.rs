//! The ways in which a text can get lost when a note is written in on two computers, tried with a
//! real page. `two_pens.rs` says what lost means.
//!
//! A test whose name begins with `today_` shows something that is lost now. It says what happens
//! and not what should: when the program is mended, it fails, and has to be turned round. At this
//! moment there is none.

use super::rules::program::{Random, number_from};
use super::*;
use std::sync::atomic::AtomicUsize;
use workspace::{ItemId, WorkspaceId};

const PATH: &str = path!("/notes/note.md");

fn is_told_in_any_way(
    workspace: &Entity<Workspace>,
    editor: &Entity<Editor>,
    cx: &VisualTestContext,
) -> bool {
    is_told(workspace, editor, cx)
        || is_said_to_be_mended(workspace, editor, cx)
        || !kept_lines(cx).is_empty()
}

/// By now what was said about a note is gone from the screen.
fn forget_what_was_said(cx: &VisualTestContext) {
    wait(Duration::from_secs(30), cx);
}

fn redo(editor: &Entity<Editor>, cx: &mut VisualTestContext) {
    editor.update_in(cx, |editor, window, cx| {
        editor.redo(&Default::default(), window, cx)
    });
    cx.run_until_parked();
}

/// The student takes back a last word, and the page takes back what came from the other computer
/// after it. It says so.
#[gpui::test]
async fn undo_of_what_the_other_pen_wrote_is_told(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write(&editor, "First.", "Mine.", cx);
    wait(SETTLED, cx);
    let mine = page(&editor, cx);
    let first = mine.replace("Third.", "Third.\n\nTheirs.");
    let second = first.replace("Fourth.", "Fourth.\n\nTheirs too.");
    for theirs in [&first, &second] {
        write_elsewhere(&fs, theirs, cx).await;
        wait(SETTLED, cx);
        assert_eq!(&page(&editor, cx), theirs);
        assert!(!is_told_in_any_way(&workspace, &editor, cx));
    }

    for left in [&first, &mine] {
        undo(&editor, cx);
        assert_eq!(&page(&editor, cx), left);
        wait(Duration::from_millis(1100), cx);
        assert_eq!(kept_lines(cx).len(), 1);
        forget_what_was_said(cx);
        assert!(!is_told_in_any_way(&workspace, &editor, cx));
    }
    redo(&editor, cx);
    assert_eq!(page(&editor, cx), first);
    assert!(!is_told_in_any_way(&workspace, &editor, cx));

    // One's own word needs no message.
    write(&editor, "Second.", "More.", cx);
    undo(&editor, cx);
    assert_eq!(page(&editor, cx), first);
    assert!(!is_told_in_any_way(&workspace, &editor, cx));
}

/// Redo has it only until the next letter, so it is kept.
#[gpui::test]
async fn what_undo_takes_out_of_a_join_is_kept(cx: &mut TestAppContext) {
    let (fs, _workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write(&editor, "First.", "Mine.", cx);
    write_elsewhere(&fs, &NOTE.replace("Fourth.", "Theirs."), cx).await;
    wait(SETTLED, cx);
    assert!(page(&editor, cx).contains("Theirs."));
    forget_what_was_said(cx);

    undo(&editor, cx);
    write(&editor, "Second.", "More.", cx);
    redo(&editor, cx);
    wait(SETTLED, cx);
    assert!(!page(&editor, cx).contains("Theirs."));
    assert!(is_kept(fs.as_ref(), "Theirs.", cx).await);
    assert_eq!(kept_lines(cx)[0].why(), Some(Why::Undone));
}

/// A sync program brings back the note of last week. The page follows, and what was written since is
/// kept, also after the program has ended.
#[gpui::test]
async fn what_an_older_version_replaces_is_kept(cx: &mut TestAppContext) {
    let newer = NOTE.replace("Third.", "Third.\n\nWritten yesterday.");
    let (fs, workspace, editor, mut cx) = open_note(&newer, cx).await;
    set_earlier_time(&fs);
    write_elsewhere(&fs, NOTE, &cx).await;
    wait(SETTLED, &cx);
    assert_eq!(page(&editor, &cx), NOTE);
    assert!(is_kept(fs.as_ref(), &newer, &cx).await);

    let (_workspace, _editor, cx) = restart(
        workspace,
        editor,
        fs.clone(),
        &mut cx,
        async |_: &FakeFs, _: &VisualTestContext| {},
    )
    .await;
    assert_eq!(versions(&cx).await, [newer]);
}

/// The same with something unsaved: the older version counts as one in which the paragraph was
/// deleted.
#[gpui::test]
async fn what_an_older_version_takes_out_of_a_join_is_kept(cx: &mut TestAppContext) {
    let newer = NOTE.replace("Third.", "Third.\n\nWritten yesterday.\n\nThis too.");
    let (fs, workspace, editor, mut cx) = open_note(&newer, cx).await;
    let cx = &mut cx;
    write(&editor, "First.", "Mine.", cx);
    write_elsewhere(&fs, NOTE, cx).await;
    wait(SETTLED, cx);
    assert!(!is_told(&workspace, &editor, cx), "it is not asked about");
    assert_eq!(page(&editor, cx), NOTE.replace("First.", "Mine."));
    assert_eq!(file(&fs).await, page(&editor, cx));
    assert!(is_kept(fs.as_ref(), &newer.replace("First.", "Mine."), cx).await);
}

/// The sync program stopped in the middle, or the disk of the other computer was full. The page
/// shows half the note, and the next letter makes that the note. The whole one is kept.
#[gpui::test]
async fn the_note_is_kept_when_half_a_file_replaces_it(cx: &mut TestAppContext) {
    let (fs, _workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    let half = &NOTE[..NOTE.find("ird.").unwrap()];
    write_elsewhere(&fs, half, cx).await;
    wait(SETTLED, cx);
    assert_eq!(page(&editor, cx), half);
    write(&editor, "First.", "Mine.", cx);
    wait(SETTLED, cx);
    assert_eq!(file(&fs).await, half.replace("First.", "Mine."));
    assert!(is_kept(fs.as_ref(), NOTE, cx).await);
}

/// With a full disk nothing can be kept. So nothing is taken in either, and it is told, until it
/// works again.
#[gpui::test]
async fn what_cannot_be_kept_stays_on_the_page(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    let theirs = NOTE.replace("Fourth.", "Theirs.");
    write_elsewhere(&fs, &theirs, cx).await;
    wait(SETTLED, cx);
    assert_eq!(page(&editor, cx), theirs);
    assert!(!is_told(&workspace, &editor, cx));

    // Nothing unsaved.
    let shorter = NOTE.replace("Fourth.\n", "");
    write_elsewhere_and_fill(&fs, &shorter, cx).await;
    assert_eq!(page(&editor, cx), theirs);
    assert!(is_told(&workspace, &editor, cx));
    answer(&editor, Keeper::take_in_again, cx);
    wait(SETTLED, cx);
    assert_eq!(page(&editor, cx), theirs);
    assert!(is_told(&workspace, &editor, cx));
    fs.set_full(false);
    answer(&editor, Keeper::take_in_again, cx);
    wait(SETTLED, cx);
    assert_eq!(page(&editor, cx), shorter);
    assert!(!is_told(&workspace, &editor, cx));
    assert!(is_kept(fs.as_ref(), "Theirs.", cx).await);

    // Something unsaved that can be joined.
    write_elsewhere(&fs, &shorter.replace("First.", "Brought."), cx).await;
    wait(SETTLED, cx);
    let written = page(&editor, cx);
    write(&editor, "Third.", "Mine.", cx);
    let shortest = written.replace("Brought.\n\n", "");
    write_elsewhere_and_fill(&fs, &shortest, cx).await;
    let mine = written.replace("Third.", "Mine.");
    assert_eq!(page(&editor, cx), mine);
    assert!(is_told(&workspace, &editor, cx));
    assert_eq!(file(&fs).await, shortest);
    fs.set_full(false);
    answer(&editor, Keeper::try_again, cx);
    wait(SETTLED, cx);
    assert!(!page(&editor, cx).contains("Brought."));
    // It was not written here, so nothing is said about it.
    assert!(versions(cx).await[0].contains("Brought."));
    assert!(!is_kept(fs.as_ref(), "Brought.", cx).await);
    assert_eq!(file(&fs).await, page(&editor, cx));

    // The answer that takes the other version.
    write(&editor, "Mine.", "Mine again.", cx);
    write_elsewhere(&fs, &shortest, cx).await;
    wait(SETTLED, cx);
    assert!(is_told(&workspace, &editor, cx));
    let mine = page(&editor, cx);
    fs.set_full(true);
    answer(&editor, Keeper::take_the_other, cx);
    assert_eq!(page(&editor, cx), mine);
    assert!(is_told(&workspace, &editor, cx));
    assert_eq!(file(&fs).await, shortest);
}

async fn write_elsewhere_and_fill(fs: &FakeFs, text: &str, cx: &VisualTestContext) {
    fs.pause_events();
    write_elsewhere(fs, text, cx).await;
    fs.set_full(true);
    fs.unpause_events_and_flush();
    wait(SETTLED, cx);
}

/// What is kept of the note, the newest first.
async fn versions(cx: &VisualTestContext) -> Vec<String> {
    let (store, fs) = cx.read(|cx| KeptVersions::store(cx).unwrap());
    let mut texts = Vec::new();
    for kept in store.versions(fs.as_ref(), Path::new(PATH)).await.unwrap() {
        texts.push(fs.load(&kept.path).await.unwrap());
    }
    texts
}

/// Some programs empty a file before they fill it. Nothing is lost when it is filled in the end.
#[gpui::test]
async fn a_file_that_is_empty_for_a_moment_comes_back(cx: &mut TestAppContext) {
    let (fs, _workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    let theirs = NOTE.replace("Fourth.", "Theirs.");
    for unsaved in [false, true] {
        if unsaved {
            write(&editor, "First.", "Mine.", cx);
        }
        write_elsewhere(&fs, "", cx).await;
        wait(Duration::from_millis(300), cx);
        write_elsewhere(&fs, &theirs, cx).await;
        wait(SETTLED, cx);
        assert!(page(&editor, cx).contains("Theirs."));
        assert_eq!(page(&editor, cx).contains("Mine."), unsaved);
        assert_eq!(file(&fs).await, page(&editor, cx));
    }
}

/// The reader can close the last page without putting the file back. Its text is kept.
#[gpui::test]
async fn a_note_that_was_deleted_elsewhere_is_kept(cx: &mut TestAppContext) {
    delete_elsewhere_and_close(false, cx).await;
}

#[gpui::test]
async fn a_deleted_note_is_kept_when_its_tab_closes_at_once(cx: &mut TestAppContext) {
    delete_elsewhere_and_close(true, cx).await;
}

async fn delete_elsewhere_and_close(closes_at_once: bool, cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write(&editor, "First.", "Mine.", cx);
    wait(SETTLED, cx);
    let text = page(&editor, cx);
    delete_elsewhere(&fs, cx).await;
    if !closes_at_once {
        wait(SETTLED, cx);
        assert!(is_kept(fs.as_ref(), &text, cx).await);
        assert_eq!(kept_lines(cx)[0].why(), Some(Why::Deleted));
    }
    let closed = close_tab(&workspace, cx);
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Close");
    closed.await.unwrap();
    assert!(!has_tabs(&workspace, cx));
    wait(SETTLED, cx);
    assert!(!fs.is_file(Path::new(PATH)).await);
    assert!(is_kept(fs.as_ref(), &text, cx).await);
}

/// Whoever deletes a note in Suzuri knows that, and has it in the trash.
#[gpui::test]
async fn a_note_that_is_deleted_here_is_not_told(cx: &mut TestAppContext) {
    let (_fs, workspace, _editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
    let deleted = project.update(cx, |project, cx| {
        let worktree = project.worktrees(cx).next().unwrap().read(cx).id();
        project.delete_file((worktree, rel_path("note.md")).into(), cx)
    });
    deleted.unwrap().await.unwrap();
    wait(SETTLED, cx);
    assert_eq!(kept_lines(cx), []);
    assert_eq!(versions(cx).await, [""; 0]);
}

/// While the program is closed, the note is changed. What it had when it was seen last is known.
#[gpui::test]
async fn what_goes_from_a_note_while_it_is_closed_is_kept(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    write(&editor, "Second.", "Mine.", &mut cx);
    wait(SETTLED, &cx);
    let mine = page(&editor, &cx);
    let (workspace, editor, mut cx) = restart(
        workspace,
        editor,
        fs.clone(),
        &mut cx,
        async |fs: &FakeFs, cx: &VisualTestContext| {
            write_elsewhere(fs, &NOTE.replace("Second.", "Theirs."), cx).await;
        },
    )
    .await;
    wait(SETTLED, &cx);
    assert!(page(&editor, &cx).contains("Theirs."));
    assert!(is_kept(fs.as_ref(), &mine, &cx).await);
    forget_what_was_said(&cx);

    // It is told once.
    let (_workspace, _editor, cx) = restart(
        workspace,
        editor,
        fs.clone(),
        &mut cx,
        async |_: &FakeFs, _: &VisualTestContext| {},
    )
    .await;
    wait(SETTLED, &cx);
    assert_eq!(kept_lines(&cx), []);
}

/// An agent that rewrites its own note is no news, open or closed. All of it is kept, and what was
/// written here is told of when it goes.
#[gpui::test]
async fn an_agent_may_rewrite_its_own_note(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let of_agent = |words: &str| {
        let paragraphs = ["One", "Two", "Three"].map(|name| format!("{name} {words}.\n"));
        format!("# Beam\n\n{}", paragraphs.join("\n"))
    };
    // Nobody knows who wrote the note that was there before.
    write_elsewhere(&fs, &of_agent("is new"), &cx).await;
    wait(SETTLED, &cx);
    assert!(is_kept(fs.as_ref(), "First.", &cx).await);
    forget_what_was_said(&cx);

    for words in ["is better", "is good"] {
        write_elsewhere(&fs, &of_agent(words), &cx).await;
        wait(SETTLED, &cx);
        assert_eq!(page(&editor, &cx), of_agent(words));
        assert_eq!(kept_lines(&cx), []);
    }
    let (workspace, editor, mut cx) = restart(
        workspace,
        editor,
        fs.clone(),
        &mut cx,
        async |fs: &FakeFs, cx: &VisualTestContext| {
            write_elsewhere(fs, &of_agent("is final"), cx).await;
        },
    )
    .await;
    wait(SETTLED, &cx);
    assert_eq!(page(&editor, &cx), of_agent("is final"));
    assert_eq!(kept_lines(&cx), []);
    let all = versions(&cx).await.concat();
    for words in ["is new", "is better", "is good"] {
        assert!(all.contains(words), "{words} is kept");
    }

    // One sentence of the student's own, which the agent adds to and then takes out.
    write(&editor, "Two is final.", "Two is mine.", &mut cx);
    wait(SETTLED, &cx);
    let longer = page(&editor, &cx).replace("mine.", "mine. And theirs.");
    write_elsewhere(&fs, &longer, &cx).await;
    wait(SETTLED, &cx);
    assert_eq!(kept_lines(&cx), []);
    let (_workspace, _editor, cx) = restart(
        workspace,
        editor,
        fs.clone(),
        &mut cx,
        async |fs: &FakeFs, cx: &VisualTestContext| {
            write_elsewhere(fs, &of_agent("is over"), cx).await;
        },
    )
    .await;
    wait(SETTLED, &cx);
    assert!(is_kept(fs.as_ref(), "Two is mine.", &cx).await);
}

/// Half a file is told of, whoever wrote it, as the rest can be missing for good.
#[gpui::test]
async fn half_of_a_note_from_elsewhere_is_told(cx: &mut TestAppContext) {
    let (fs, _workspace, _editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    let theirs = NOTE.replace("rst", "rst here").replace("rd", "rd here");
    write_elsewhere(&fs, &theirs, cx).await;
    wait(SETTLED, cx);
    let theirs = "# Agent\n\nOne.\n\nTwo.\n\nThree.\n\nFour.\n";
    write_elsewhere(&fs, theirs, cx).await;
    wait(SETTLED, cx);
    forget_what_was_said(cx);
    assert_eq!(kept_lines(cx), []);
    for half in [&theirs[..24], ""] {
        write_elsewhere(&fs, half, cx).await;
        wait(SETTLED, cx);
        assert!(is_kept(fs.as_ref(), theirs, cx).await, "{half:?}");
        write_elsewhere(&fs, theirs, cx).await;
        wait(SETTLED, cx);
        forget_what_was_said(cx);
    }
}

/// While changes go on coming, the line is there once, for as long as it takes to read it.
#[gpui::test]
async fn one_line_is_enough_while_changes_go_on(cx: &mut TestAppContext) {
    let (fs, _workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    let second = Duration::from_secs(1);
    let mut seen = Vec::new();
    let paragraphs = ["First.", "Second.", "Third."];
    for time in 0..75 {
        // Every five seconds something goes that can be the student's own.
        if time % 5 == 0 {
            let mut text = NOTE.replace("Fourth.", &format!("Number {time}."));
            for gone in paragraphs.iter().take(time / 5) {
                text = text.replace(gone, "Theirs.");
            }
            write_elsewhere(&fs, &text, cx).await;
        }
        wait(second, cx);
        draw(cx);
        if cx.debug_bounds("suzuri-kept").is_some() {
            seen.push(time);
        }
    }
    let (first, last) = (seen[0], seen[seen.len() - 1]);
    assert_eq!(seen, (first..=last).collect::<Vec<_>>(), "one line");
    assert!((18..=22).contains(&seen.len()), "{seen:?}");

    // Something else happens while the line is there, and it can be read for as long.
    wait(second * 90, cx);
    write(&editor, "Number 70.", "Mine.", cx);
    wait(SETTLED, cx);
    let mine = page(&editor, cx);
    write_elsewhere(&fs, &mine.replace("Mine.", "Not mine."), cx).await;
    wait(second * 3, cx);
    draw(cx);
    assert_eq!(kept_lines(cx).len(), 1);
    wait(second * 15, cx);
    fs.write(
        Path::new(path!(
            "/notes/note.sync-conflict-20261225-101010-ABCDEFG.md"
        )),
        b"Second file.\n",
    )
    .await
    .unwrap();
    cx.run_until_parked();
    wait(second * 3, cx);
    draw(cx);
    assert_eq!(kept_lines(cx).len(), 2);
    wait(second * 15, cx);
    draw(cx);
    assert_eq!(kept_lines(cx).len(), 2);
    wait(second * 6, cx);
    assert_eq!(kept_lines(cx), []);
}

/// The versions of a note are found under its new name too.
#[gpui::test]
async fn what_is_kept_goes_along_with_a_renamed_note(cx: &mut TestAppContext) {
    let new_path = Path::new(path!("/notes/new.md"));
    what_is_kept_goes_along(Path::new(PATH), new_path, new_path, cx).await;
}

#[gpui::test]
async fn what_is_kept_goes_along_with_a_renamed_folder(cx: &mut TestAppContext) {
    let [old, new] = [path!("/notes"), path!("/papers")].map(Path::new);
    what_is_kept_goes_along(old, new, &new.join("note.md"), cx).await;
}

async fn what_is_kept_goes_along(old: &Path, new: &Path, note: &Path, cx: &mut TestAppContext) {
    let (fs, _workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write_elsewhere(&fs, &NOTE.replace("Fourth.\n", ""), cx).await;
    wait(SETTLED, cx);
    fs.rename(old, new, Default::default()).await.unwrap();
    wait(SETTLED, cx);
    assert_eq!(kept_lines(cx).len(), 1);
    assert_eq!(kept_lines(cx)[0].note, note);
    assert!(is_kept(fs.as_ref(), "Fourth.", cx).await);
    assert!(!page(&editor, cx).contains("Fourth."));
}

/// The note is renamed or moved on the other computer, or by the student in a file manager.
#[gpui::test]
async fn what_is_written_in_a_renamed_note_is_saved_in_it(cx: &mut TestAppContext) {
    let (fs, _workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write(&editor, "First.", "Mine.", cx);
    let new_path = Path::new(path!("/notes/new.md"));
    fs.rename(Path::new(PATH), new_path, Default::default())
        .await
        .unwrap();
    wait(SETTLED, cx);
    write(&editor, "Second.", "More.", cx);
    wait(SETTLED, cx);
    assert_eq!(fs.load(new_path).await.unwrap(), page(&editor, cx));
    assert!(!fs.is_file(Path::new(PATH)).await);
}

/// What Syncthing does when both sides changed a note, and what programs do that keep the old
/// version of a file: they rename the file that is there and put a new one in its place. The page
/// stays with the note.
#[gpui::test]
async fn a_page_stays_when_its_file_is_put_aside(cx: &mut TestAppContext) {
    put_aside(false, cx).await;
}

/// The new file can come a moment later.
#[gpui::test]
async fn a_page_comes_back_when_a_new_file_takes_the_place(cx: &mut TestAppContext) {
    put_aside(true, cx).await;
}

async fn put_aside(is_seen_in_between: bool, cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write(&editor, "First.", "Mine.", cx);
    wait(SETTLED, cx);
    let mine = page(&editor, cx);
    let aside = Path::new(path!("/notes/note.old.md"));
    let theirs = NOTE.replace("Fourth.", "Theirs.");
    if !is_seen_in_between {
        fs.pause_events();
    }
    fs.rename(Path::new(PATH), aside, Default::default())
        .await
        .unwrap();
    if is_seen_in_between {
        wait(Duration::from_millis(300), cx);
    }
    fs.write(Path::new(PATH), theirs.as_bytes()).await.unwrap();
    fs.unpause_events_and_flush();
    wait(SETTLED, cx);
    assert_eq!(page(&editor, cx), theirs);
    assert!(is_kept(fs.as_ref(), "Mine.", cx).await);
    write(&editor, "Second.", "More.", cx);
    wait(SETTLED, cx);
    assert_eq!(file(&fs).await, page(&editor, cx));
    assert_eq!(fs.load(aside).await.unwrap(), mine);
    assert!(!is_told(&workspace, &editor, cx));
}

/// The same with a real disk, whose changes are reported by the system.
#[cfg(unix)]
#[gpui::test]
async fn a_page_stays_when_its_real_file_is_put_aside(cx: &mut TestAppContext) {
    use std::fs;

    init_test(cx);
    cx.executor().allow_parking();
    let folder = TempTree::new(json!({ "note.md": NOTE }));
    let note = folder.path().join("note.md");
    let aside = folder.path().join("note.old.md");
    keep_in(&folder, cx);
    let real_fs = RealFs::new(None, cx.executor());
    let (_workspace, editor, mut cx) = open_window(real_fs, folder.path(), "note.md", cx).await;
    let cx = &mut cx;
    let theirs = NOTE.replace("Fourth.", "Theirs.");
    let new = folder.path().join(".note.tmp");
    fs::write(&new, &theirs).unwrap();
    fs::rename(&note, &aside).unwrap();
    fs::rename(&new, &note).unwrap();
    until(cx, "the page to take their words", || {
        page(&editor, cx) == theirs
    })
    .await;
    assert_eq!(page(&editor, cx), theirs);
    write(&editor, "Second.", "Mine.", cx);
    until(cx, "my words in the file", || {
        fs::read_to_string(&note).unwrap().contains("Mine.")
    })
    .await;
    assert_eq!(fs::read_to_string(&note).unwrap(), page(&editor, cx));
    assert_eq!(fs::read_to_string(&aside).unwrap(), NOTE);
}

/// While the question about one version stands, the sync program brings another, which was made
/// without the first.
#[gpui::test]
async fn of_three_versions_the_second_is_kept(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write(&editor, "Second.", "Mine.", cx);
    write_elsewhere(&fs, &NOTE.replace("Second.", "Theirs."), cx).await;
    wait(SETTLED, cx);
    assert!(is_told(&workspace, &editor, cx));
    let of_a_third = NOTE.replace("Second.", "Of a third.");
    write_elsewhere(&fs, &of_a_third, cx).await;
    wait(SETTLED, cx);
    assert!(is_told(&workspace, &editor, cx));
    assert!(is_kept(fs.as_ref(), "Theirs.", cx).await);
    assert_eq!(kept_lines(cx)[0].why(), Some(Why::Replaced));
    assert!(!is_kept(fs.as_ref(), "Of a third.", cx).await);

    answer(&editor, keep_both, cx);
    let page = page(&editor, cx);
    assert!(page.contains("Mine.") && page.contains("Of a third."));
    assert_eq!(file(&fs).await, page);
}

/// The version that was not chosen is there after a restart.
#[gpui::test]
async fn the_version_not_chosen_is_kept(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    write(&editor, "Second.", "Mine.", &mut cx);
    let mine = page(&editor, &cx);
    let theirs = NOTE.replace("Second.", "Theirs.");
    write_elsewhere(&fs, &theirs, &cx).await;
    wait(SETTLED, &cx);
    answer(&editor, Keeper::take_the_other, &mut cx);
    let (_workspace, editor, cx) = restart(
        workspace,
        editor,
        fs.clone(),
        &mut cx,
        async |_: &FakeFs, _: &VisualTestContext| {},
    )
    .await;
    wait(SETTLED, &cx);
    assert_eq!(page(&editor, &cx), theirs);
    assert_eq!(versions(&cx).await, [mine]);
}

/// Some sync programs and disks know whole seconds only, and some copy the time of a file.
#[gpui::test]
async fn another_version_with_the_same_time_is_kept(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write(&editor, "First.", "Mine.", cx);
    let time = editor.read_with(cx, |editor, cx| {
        let buffer = editor.buffer().read(cx).as_singleton().unwrap();
        buffer.read(cx).saved_mtime().unwrap().timestamp_for_user()
    });
    // The next time is a little later than the one that is set.
    fs.set_next_mtime(time - Duration::from_nanos(100));
    let theirs = NOTE.replace("Fourth.", "Theirs, and longer.");
    write_elsewhere(&fs, &theirs, cx).await;
    wait(SETTLED, cx);
    assert!(!page(&editor, cx).contains("Theirs"));
    assert_eq!(file(&fs).await, page(&editor, cx));
    assert!(!is_told(&workspace, &editor, cx));
    assert!(is_kept(fs.as_ref(), "Theirs, and longer.", cx).await);
}

/// A paragraph in fewer words can say something else.
#[gpui::test]
async fn half_of_a_paragraph_does_not_go_unsaid(cx: &mut TestAppContext) {
    let (fs, _workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    let mine = "The plate cools in still air but not in water.";
    write(&editor, "Second.", mine, cx);
    wait(SETTLED, cx);
    let theirs = page(&editor, cx).replace(mine, "The plate cools in still air.");
    write_elsewhere(&fs, &theirs, cx).await;
    wait(SETTLED, cx);
    assert_eq!(page(&editor, cx), theirs);
    assert!(is_kept(fs.as_ref(), mine, cx).await);
}

/// A sync program made a second file of the note. That is told once, also after a restart.
#[gpui::test]
async fn a_second_file_of_the_note_is_told_once(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let second = Path::new(path!(
        "/notes/note.sync-conflict-20261225-101010-ABCDEFG.md"
    ));
    let theirs = NOTE.replace("First.", "Theirs.");
    fs.write(second, theirs.as_bytes()).await.unwrap();
    wait(SETTLED, &cx);
    assert!(is_kept(fs.as_ref(), &theirs, &cx).await);
    assert_eq!(kept_lines(&cx)[0].why(), Some(Why::SecondFile));
    forget_what_was_said(&cx);
    assert_eq!(kept_lines(&cx), []);

    let while_closed = async |_: &FakeFs, _: &VisualTestContext| {};
    let (_workspace, _editor, cx) =
        restart(workspace, editor, fs.clone(), &mut cx, while_closed).await;
    wait(SETTLED, &cx);
    assert_eq!(kept_lines(&cx), []);
    assert_eq!(fs.load(second).await.unwrap(), theirs, "it is left alone");
}

/// It was made while the program was closed.
#[gpui::test]
async fn a_second_file_that_was_there_before_is_told(cx: &mut TestAppContext) {
    let fs = notes(cx, NOTE).await;
    let theirs = NOTE.replace("First.", "Theirs.");
    for (name, text) in [
        (
            "note (conflicted copy 2026-12-25 101010).md",
            theirs.as_str(),
        ),
        ("data.sync-conflict-20261225-101010-ABCDEFG.txt", &theirs),
        ("note.sync-conflict-20261225-101010-ABCDEFG.md", "First.\n"),
    ] {
        let path = Path::new(path!("/notes")).join(name);
        fs.write(&path, text.as_bytes()).await.unwrap();
    }
    let (_workspace, _editor, cx) =
        open_window(fs.clone(), path!("/notes").as_ref(), "note.md", cx).await;
    wait(SETTLED, &cx);
    assert_eq!(kept_lines(&cx).len(), 1);
    assert!(is_kept(fs.as_ref(), &theirs, &cx).await);
}

/// The other version arrives at the very moment at which the page is saved. It is put on the page, or
/// kept.
#[gpui::test]
async fn a_version_that_arrives_while_saving_is_not_lost(cx: &mut TestAppContext) {
    const ROUNDS: usize = 24;

    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    let mut kept = 0;
    let mut mine = "Second.".to_string();
    for round in 0..ROUNDS {
        // Numbers would be asked about.
        let letter = char::from(b'a' + round as u8);
        let theirs = format!("Theirs {letter}.");
        let text = NOTE.replace("Second.", &mine).replace("Fourth.", &theirs);
        let arrives = cx.background_executor.spawn({
            let fs = fs.clone();
            let executor = cx.background_executor.clone();
            async move {
                executor.timer(AUTOSAVE_DELAY).await;
                for _ in 0..round {
                    executor.simulate_random_delay().await;
                }
                fs.write(Path::new(PATH), text.as_bytes()).await.unwrap();
            }
        });
        let word = format!("Mine {letter}.");
        write(&editor, &mine, &word, cx);
        mine = word;
        wait(AUTOSAVE_DELAY, cx);
        arrives.await;
        wait(SETTLED, cx);
        assert!(!is_told(&workspace, &editor, cx));
        let is_kept = is_kept(fs.as_ref(), &theirs, cx).await;
        assert!(is_kept || page(&editor, cx).contains(&theirs), "{round}");
        kept += is_kept as usize;
        // The next round begins with the note as it was, but for the word.
        write_elsewhere(&fs, &NOTE.replace("Second.", &mine), cx).await;
        wait(SETTLED, cx);
        if is_told(&workspace, &editor, cx) {
            answer(&editor, Keeper::take_the_other, cx);
        }
    }
    println!("two pens: of {ROUNDS} versions that arrived while saving, {kept} were kept");
    assert!(kept > 0);
}

/// The file gets its new text in one go. Whoever has it open at that moment, as a sync program does,
/// goes on reading the old one to its end.
#[cfg(unix)]
#[gpui::test]
async fn a_file_is_never_half_written(cx: &mut TestAppContext) {
    use std::{fs, io::Read as _};

    init_test(cx);
    cx.executor().allow_parking();
    let folder = TempTree::new(json!({ "note.md": NOTE }));
    let note = folder.path().join("note.md");
    let mut open = fs::File::open(&note).unwrap();
    keep_in(&folder, cx);
    let real_fs = RealFs::new(None, cx.executor());
    let (workspace, editor, mut cx) = open_window(real_fs, folder.path(), "note.md", cx).await;
    let cx = &mut cx;
    write(&editor, "First.", "Mine.", cx);
    until(cx, "my words in the file", || {
        fs::read_to_string(&note).unwrap().contains("Mine.")
    })
    .await;
    assert_eq!(fs::read_to_string(&note).unwrap(), page(&editor, cx));
    let mut text = String::new();
    open.read_to_string(&mut text).unwrap();
    assert_eq!(text, NOTE);
    assert!(!is_told_in_any_way(&workspace, &editor, cx));
}

/// A disk that is busy takes long over saving, and the page has gone on by then. In the second half
/// another version comes at the last moment, and is kept before the note counts as saved.
#[gpui::test]
async fn a_slow_disk_is_not_taken_for_another_program(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    fs.set_flushing_takes(Duration::from_secs(8));
    let mut mine = "First.".to_string();
    for theirs in [None, Some("Theirs.")] {
        let (word, more) = (format!("{mine} And."), format!("{mine} And more."));
        write(&editor, &mine, &word, cx);
        wait(AUTOSAVE_DELAY + Duration::from_millis(7950), cx);
        if let Some(theirs) = theirs {
            let text = NOTE.replace("First.", &mine).replace("Fourth.", theirs);
            fs.write(Path::new(PATH), text.as_bytes()).await.unwrap();
        }
        write(&editor, &word, &more, cx);
        mine = more;
        for second in 0..60 {
            wait(Duration::from_secs(1), cx);
            let is_told = is_told(&workspace, &editor, cx);
            assert!(!is_told, "{theirs:?} after {second} seconds");
        }
        let text = NOTE.replace("First.", &mine);
        assert_eq!(page(&editor, cx), text);
        assert_eq!(fs.load(PATH.as_ref()).await.unwrap(), text);
    }
    assert_eq!(versions(cx).await.len(), 1);
}

/// Real files do not wait for the clock of the test.
pub(super) async fn pass_time(cx: &VisualTestContext) {
    cx.background_executor
        .spawn(async { std::thread::sleep(Duration::from_millis(5)) })
        .await;
}

/// What is kept of real files is to be on a real disk too.
pub(super) fn keep_in(folder: &TempTree, cx: &mut TestAppContext) {
    let folder = folder.path().join(".kept");
    let fs = RealFs::new(None, cx.executor());
    cx.update(|cx| KeptVersions::init(folder, fs, cx));
}

/// Needs a small disk of its own, and fills it:
///
/// ```sh
/// unshare -rm sh -c 'mount -t tmpfs -o size=1m small DIR && TMPDIR=DIR TEST_PROGRAM --ignored a_full_disk'
/// ```
#[cfg(unix)]
#[gpui::test]
#[ignore = "fills the disk that the temporary files are on"]
async fn a_full_disk_leaves_the_old_note_and_is_told(cx: &mut TestAppContext) {
    use std::{fs, io::Write as _};

    init_test(cx);
    cx.executor().allow_parking();
    let note = format!("{NOTE}\n{}", "A sentence of the note.\n\n".repeat(2000));
    let folder = TempTree::new(json!({ "note.md": note }));
    let path = folder.path().join("note.md");
    keep_in(&folder, cx);
    let real_fs = RealFs::new(None, cx.executor());
    let (_workspace, editor, mut cx) = open_window(real_fs, folder.path(), "note.md", cx).await;
    let cx = &mut cx;
    let mut rest = fs::File::create(folder.path().join("rest")).unwrap();
    while rest.write_all(&[0; 1024]).is_ok() {}
    write(&editor, "Second.", &"Mine. ".repeat(3000), cx);
    let keeper = cx.read(|cx| cx.global::<Keepers>().0.last().unwrap().upgrade().unwrap());
    until(cx, "a word that it could not be saved", || {
        keeper.read_with(cx, |keeper, cx| {
            keeper.notes[&note_key(&editor, cx)].notice.is_some()
        })
    })
    .await;
    // Whatever the program does after a failed save has its time before the disk is looked at.
    for _ in 0..200 {
        wait(Duration::from_millis(100), cx);
        pass_time(cx).await;
    }
    let left = fs::read_to_string(&path).unwrap();
    let said = keeper.read_with(cx, |keeper, cx| {
        let note = &keeper.notes[&note_key(&editor, cx)];
        note.notice.as_ref().map(|notice| notice.message("note"))
    });
    assert_eq!(left, note, "the old text, to its end");
    assert!(page(&editor, cx).contains("Mine."));
    assert_eq!(
        said.as_deref(),
        Some("Could not be saved: No space left on device.")
    );
    let names = fs::read_dir(folder.path()).unwrap();
    assert!(names.count() <= 3, "nothing is left beside the note");
}

/// A program that has started again, and a tab that was open with something unsaved.
struct Started {
    project: Entity<Project>,
    workspace: Entity<Workspace>,
    tab: (WorkspaceId, ItemId),
    cx: VisualTestContext,
}

/// Closes a note with something unsaved, and the program with it. The file cannot be read at the next
/// start.
async fn start_with_a_broken_file(cx: &mut TestAppContext) -> (Arc<FakeFs>, String, Started) {
    cx.update(|cx| cx.set_global(db::AppDatabase::test_new()));
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    write(&editor, "First.", "Mine.", &mut cx);
    let mine = page(&editor, &cx);
    workspace.update(&mut cx, |workspace, _| workspace.set_random_database_id());
    workspace
        .update_in(&mut cx, |workspace, window, cx| {
            workspace.flush_serialization(window, cx)
        })
        .await;
    let item_id = editor.entity_id().as_u64();
    let workspace_id = workspace.read_with(&cx, |workspace, _| workspace.database_id().unwrap());
    let serialized = workspace.update(&mut cx, |workspace, cx| {
        editor.update(cx, |editor, cx| {
            editor.serialize(workspace, item_id, true, cx).unwrap()
        })
    });
    serialized.await.unwrap();
    cx.update(|window, _| window.remove_window());
    drop((workspace, editor));
    fs.write(Path::new(PATH), &[0; 200]).await.unwrap();

    let folder = Path::new(path!("/notes"));
    let project = Project::test(fs.clone(), [folder], &mut cx.cx).await;
    let window = cx
        .cx
        .add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let cx = VisualTestContext::from_window(window.into(), &cx.cx);
    let workspace = window
        .read_with(&cx, |workspace, _| workspace.workspace().clone())
        .unwrap();
    let started = Started {
        project,
        workspace,
        tab: (workspace_id, item_id),
        cx,
    };
    (fs, mine, started)
}

impl Started {
    async fn restore(&mut self) -> Result<Entity<Editor>> {
        let (project, workspace) = (self.project.clone(), self.workspace.downgrade());
        let (of, item) = self.tab;
        let restored = self
            .cx
            .update(|window, cx| Editor::deserialize(project, workspace, of, item, window, cx));
        restored.await
    }

    /// As it is done at the end of every start, with the tabs that came back.
    async fn clean_up(&mut self) {
        let of = self.tab.0;
        let cleaned = self
            .cx
            .update(|window, cx| Editor::cleanup(of, vec![], window, cx));
        cleaned.await.unwrap();
    }
}

/// A file that cannot be read when the program starts, as after a power cut that left nothing but
/// zeros in it, or one blamed for two crashes. The tab is left out, and its unsaved text is kept.
#[gpui::test]
async fn unsaved_text_outlives_a_file_that_cannot_be_read(cx: &mut TestAppContext) {
    let (fs, mine, mut started) = start_with_a_broken_file(cx).await;
    assert!(started.restore().await.is_err());
    started.clean_up().await;
    wait(SETTLED, &started.cx);
    assert!(is_kept(fs.as_ref(), &mine, &started.cx).await);
    assert_eq!(kept_lines(&started.cx)[0].why(), Some(Why::NotOpened));
}

/// Nothing can be kept either. The unsaved text stays where it is, for the next start.
#[gpui::test]
async fn unsaved_text_that_cannot_be_kept_waits(cx: &mut TestAppContext) {
    let (fs, mine, mut started) = start_with_a_broken_file(cx).await;
    fs.set_full(true);
    assert!(started.restore().await.is_err());
    started.clean_up().await;
    fs.set_full(false);
    fs.write(Path::new(PATH), NOTE.as_bytes()).await.unwrap();
    started.cx.run_until_parked();
    let editor = started.restore().await.unwrap();
    assert_eq!(page(&editor, &started.cx), mine);
}

/// The cursor stands on an empty line, and the other pen's new paragraph lands exactly there.
#[gpui::test]
async fn a_paragraph_that_lands_at_the_cursor_stays_whole(cx: &mut TestAppContext) {
    let note = format!("{NOTE}\n");
    let (fs, _workspace, editor, mut cx) = open_note(&note, cx).await;
    let cx = &mut cx;
    for unsaved in [false, true] {
        write_elsewhere(&fs, &note, cx).await;
        wait(SETTLED, cx);
        if unsaved {
            write(&editor, "First.", "Mine.", cx);
        }
        editor.update_in(cx, |editor, window, cx| {
            let end = MultiBufferOffset(editor.text(cx).len());
            editor.change_selections(Default::default(), window, cx, |selections| {
                selections.select_ranges([end..end])
            });
        });
        write_elsewhere(&fs, &format!("{note}Theirs, in one line.\n"), cx).await;
        wait(SETTLED, cx);
        editor.update_in(cx, |editor, window, cx| {
            editor.insert("And mine", window, cx)
        });
        wait(SETTLED, cx);
        let page = page(&editor, cx);
        let mut lines = page.lines();
        assert!(lines.any(|line| line == "Theirs, in one line."), "{page}");
        assert!(lines.any(|line| line == "And mine"), "{page}");
    }
}

/// The note is open in two windows, and something is unsaved in both.
#[gpui::test]
async fn two_windows_with_unsaved_text_lose_nothing(cx: &mut TestAppContext) {
    let (fs, _first_workspace, first, mut first_cx) = open_note(NOTE, cx).await;
    let (_second_workspace, second, mut second_cx) =
        open_window(fs.clone(), path!("/notes").as_ref(), "note.md", cx).await;
    write(&first, "First.", "Mine.", &mut first_cx);
    wait(Duration::from_millis(300), &second_cx);
    write(&second, "Fourth.", "Mine too.", &mut second_cx);
    for _ in 0..4 {
        wait(SETTLED, &second_cx);
    }
    let both = NOTE
        .replace("First.", "Mine.")
        .replace("Fourth.", "Mine too.");
    assert_eq!(file(&fs).await, both);
    assert_eq!(page(&first, &first_cx), both);
    assert_eq!(page(&second, &second_cx), both);
}

/// Line ends of another system are no change.
#[gpui::test]
async fn other_line_ends_are_no_change(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    write(&editor, "First.", "Mine.", cx);
    let theirs = NOTE.replace("Fourth.", "Theirs.").replace('\n', "\r\n");
    write_elsewhere(&fs, &theirs, cx).await;
    wait(SETTLED, cx);
    let both = NOTE
        .replace("First.", "Mine.")
        .replace("Fourth.", "Theirs.");
    assert_eq!(page(&editor, cx), both);
    assert_eq!(file(&fs).await.replace("\r\n", "\n"), both);
    assert!(!is_told(&workspace, &editor, cx));
}

/// Letters with accents can be written as one sign or as two. To the program they are different
/// words, so it asks more often than it has to, and loses nothing.
#[gpui::test]
async fn accents_written_in_two_ways_are_kept_twice(cx: &mut TestAppContext) {
    let note = NOTE.replace("Second.", "The \u{e9}tat.");
    let (fs, workspace, editor, mut cx) = open_note(&note, cx).await;
    let cx = &mut cx;
    write(&editor, "The \u{e9}tat.", "The \u{e9}tat of it.", cx);
    let theirs = NOTE.replace("Second.", "The e\u{301}tat.");
    write_elsewhere(&fs, &theirs, cx).await;
    wait(SETTLED, cx);
    assert!(is_told(&workspace, &editor, cx));
    answer(&editor, keep_both, cx);
    let page = page(&editor, cx);
    assert!(page.contains("The \u{e9}tat of it.") && page.contains("The e\u{301}tat."));
}

/// A formula above was changed here, and a new one below rests on it there. Joined they
/// are a derivation that nobody wrote, so it is asked about.
#[gpui::test]
async fn a_new_formula_is_not_joined_to_a_changed_one(cx: &mut TestAppContext) {
    let note = "# Friction\n\n$$\n\\mu = 0.2\n$$\n\nThe block slides.\n\nThe end.\n\nMore.\n";
    let (fs, workspace, editor, mut cx) = open_note(note, cx).await;
    let cx = &mut cx;
    write(&editor, "0.2", "0.3", cx);
    let theirs = note.replace("The end.", "$$\nF = \\mu N = 0.2 N\n$$\n\nThe end.");
    write_elsewhere(&fs, &theirs, cx).await;
    wait(SETTLED, cx);
    assert!(is_told(&workspace, &editor, cx));
    assert_eq!(page(&editor, cx), note.replace("0.2", "0.3"));
    assert_eq!(file(&fs).await, theirs);
}

/// Counts what is tried, so that a window that never opened cannot pass for one that lost nothing.
static TRIED: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, Debug)]
enum Step {
    Write {
        pen: usize,
        at: usize,
        is_new: bool,
    },
    Wait(u64),
    /// The sync program copies the file of this pen to the other, whole and at once, and keeps a
    /// second file of what it writes over that it has not sent before.
    Send {
        from: usize,
    },
    KeepBoth(usize),
    Undo(usize),
    /// It copies half of the file and stops.
    SendHalf {
        from: usize,
    },
    /// It brings back a version that was there before.
    BringOld {
        to: usize,
        which: usize,
    },
}

fn steps(seed: u64) -> Vec<Step> {
    let mut random = Random(seed);
    (0..18)
        .map(|_| {
            let pen = random.below(2);
            match random.below(14) {
                0..=3 => Step::Write {
                    pen,
                    at: random.below(6),
                    is_new: random.below(2) == 0,
                },
                4..=6 => Step::Wait([90, 300, 1000, 3000][random.below(4)]),
                7..=8 => Step::Send { from: pen },
                9 => Step::KeepBoth(pen),
                10..=11 => Step::Undo(pen),
                12 => Step::SendHalf { from: pen },
                _ => Step::BringOld {
                    to: pen,
                    which: random.below(100),
                },
            }
        })
        .collect()
}

/// Each has a folder of its own, and all is kept in one place.
struct Computer {
    note: PathBuf,
    workspace: Entity<Workspace>,
    editor: Entity<Editor>,
    cx: VisualTestContext,
}

impl Computer {
    async fn new(folder: &str, fs: &Arc<FakeFs>, cx: &mut TestAppContext) -> Self {
        let folder = Path::new(folder);
        fs.insert_tree(folder, json!({ "note.md": NOTE })).await;
        let (workspace, editor, cx) = open_window(fs.clone(), folder, "note.md", cx).await;
        Self {
            note: folder.join("note.md"),
            workspace,
            editor,
            cx,
        }
    }

    fn write(&mut self, word: &str, at: usize, is_new: bool) {
        let blocks = join::new_blocks("", &page(&self.editor, &self.cx));
        let old = blocks[at % blocks.len()].clone();
        let new = if is_new {
            format!("{old}\n\n{word}")
        } else {
            format!("{old} {word}")
        };
        write(&self.editor, &old, &new, &mut self.cx);
    }

    fn keep_both(&mut self) {
        let key = key(&self.editor, &self.cx);
        let workspace = self.workspace.downgrade();
        let keeper = self.cx.read(|cx| {
            let keepers = cx.global::<Keepers>().0.iter();
            keepers
                .filter_map(|keeper| keeper.upgrade())
                .find(|keeper| keeper.read(cx).workspace == workspace)
                .unwrap()
        });
        if keeper.read_with(&self.cx, |keeper, _| keeper.is_told(key)) {
            keeper.update_in(&mut self.cx, |keeper, window, cx| {
                keeper.keep_both(key, false, window, cx)
            });
            self.cx.run_until_parked();
        }
    }
}

struct Synced {
    fs: Arc<FakeFs>,
    computers: [Computer; 2],
    /// The text that the sync program knows of on both sides.
    agreed: String,
    history: Vec<String>,
    second_files: usize,
    /// The versions that a line was about.
    told: HashSet<PathBuf>,
}

impl Synced {
    /// Or it is going to be.
    fn is_told(&self, kept: &Path) -> bool {
        let name = kept.file_name().unwrap().to_string_lossy();
        let mark = kept.with_file_name(format!(".untold {name}"));
        self.told.contains(kept) || self.fs.read_file_sync(mark).is_ok()
    }

    async fn text_of(&self, computer: usize) -> String {
        self.fs.load(&self.computers[computer].note).await.unwrap()
    }

    /// What is written over is put into a second file if nobody else has it.
    async fn put(&mut self, to: usize, text: &str) {
        let other = self.text_of(to).await;
        if text == other {
            return;
        }
        let note = self.computers[to].note.clone();
        if other != self.agreed {
            let number = self.second_files;
            self.second_files += 1;
            let name = format!("note.sync-conflict-20261225-{number:06}-ABCDEFG.md");
            let second = note.with_file_name(name);
            self.fs.write(&second, other.as_bytes()).await.unwrap();
        }
        self.fs.write(&note, text.as_bytes()).await.unwrap();
        self.computers[to].cx.run_until_parked();
    }

    async fn send(&mut self, from: usize) {
        let text = self.text_of(from).await;
        if text != self.agreed {
            self.put(1 - from, &text).await;
            self.history.push(text.clone());
            self.agreed = text;
        }
    }

    /// What is on the pages, in the notes and in the second files, and what was kept and told.
    fn within_reach(&mut self) -> Vec<String> {
        for computer in &self.computers {
            let lines = kept_lines(&computer.cx).into_iter();
            self.told.extend(lines.map(|kept| kept.path));
        }
        let files = self.fs.files().into_iter().filter(|path| {
            let is_hidden = path.to_string_lossy().contains("/.");
            let is_known = !path.starts_with(path!("/kept")) || self.is_told(path);
            !is_hidden && suzuri_kept::is_note(path) && is_known
        });
        let files = files.map(|path| self.fs.read_file_sync(path).unwrap());
        let files = files.map(|text| String::from_utf8(text).unwrap());
        let pages = self.computers.iter();
        files
            .chain(pages.map(|computer| page(&computer.editor, &computer.cx)))
            .collect()
    }
}

/// What a word was lost in, if any was.
async fn two_computers(steps: &[Step], cx: &mut TestAppContext) -> Option<String> {
    let fs = FakeFs::new(cx.executor());
    fs.set_next_mtime(SystemTime::UNIX_EPOCH + Duration::from_secs(1000));
    cx.update(|cx| KeptVersions::init(path!("/kept").into(), fs.clone(), cx));
    let mut synced = Synced {
        computers: [
            Computer::new(path!("/one"), &fs, cx).await,
            Computer::new(path!("/two"), &fs, cx).await,
        ],
        fs,
        agreed: NOTE.to_string(),
        history: vec![NOTE.to_string()],
        second_files: 0,
        told: HashSet::default(),
    };
    let mut words = Vec::new();
    let rest = [
        Step::Wait(3000),
        Step::KeepBoth(0),
        Step::KeepBoth(1),
        Step::Send { from: 0 },
        Step::Wait(3000),
        Step::KeepBoth(1),
        Step::Send { from: 1 },
    ];
    let mut failure = None;
    for step in steps.iter().chain(rest.iter().cycle().take(21)) {
        match *step {
            Step::Write { pen, at, is_new } => {
                let word = format!("w{}x", words.len());
                synced.computers[pen].write(&word, at, is_new);
                words.push((word, pen));
            }
            Step::Wait(time) => wait(Duration::from_millis(time), &synced.computers[0].cx),
            Step::Send { from } => synced.send(from).await,
            Step::KeepBoth(pen) => synced.computers[pen].keep_both(),
            Step::Undo(pen) => {
                let computer = &mut synced.computers[pen];
                let before = page(&computer.editor, &computer.cx);
                undo(&computer.editor, &mut computer.cx);
                let after = page(&computer.editor, &computer.cx);
                // Whoever takes back a word of their own knows that.
                words.retain(|(word, by)| {
                    *by != pen || !before.contains(word) || after.contains(word)
                });
            }
            Step::SendHalf { from } => {
                let text = synced.text_of(from).await;
                let half = &text[..text.floor_char_boundary(text.len() / 2)];
                synced.put(1 - from, half).await;
            }
            Step::BringOld { to, which } => {
                let old = synced.history[which % synced.history.len()].clone();
                synced.put(to, &old).await;
            }
        }
        let texts = synced.within_reach();
        let is_lost = |word: &str| !texts.iter().any(|text| text.contains(word));
        if let Some((word, _)) = words.iter().find(|(word, _)| is_lost(word)) {
            failure = Some(format!("{word} is lost at {step:?}"));
            break;
        }
        TRIED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    for computer in &mut synced.computers {
        computer.cx.update(|window, _| window.remove_window());
    }
    failure
}

/// Two real pages on two disks, and a sync program that writes whole files or halves of them, brings
/// back old versions, and keeps what it writes over in a second file if nobody else has it. Undo is
/// pressed at any moment. `REAL_PENS_RUNS` and `REAL_PENS_SEED` make a longer run.
#[gpui::test]
async fn two_real_pages_lose_nothing(cx: &mut TestAppContext) {
    let first = number_from("REAL_PENS_SEED", 1);
    let runs = number_from("REAL_PENS_RUNS", 4);
    init_test(cx);
    for seed in first..first + runs {
        let mut steps = steps(seed);
        if two_computers(&steps, cx).await.is_some() {
            let mut at = 0;
            while at < steps.len() {
                let mut fewer = steps.clone();
                fewer.remove(at);
                if two_computers(&fewer, cx).await.is_some() {
                    steps = fewer;
                } else {
                    at += 1;
                }
            }
            let failure = two_computers(&steps, cx).await;
            panic!("two real pages: seed {seed} fails: {steps:#?}\n{failure:?}");
        }
    }
    let tried = TRIED.load(std::sync::atomic::Ordering::Relaxed);
    println!("two real pages: {runs} runs from seed {first}, {tried} steps");
    assert!(tried as u64 > runs * 30);
}

/// The sync program keeps the time of the file it replaces.
async fn replace_at_same_time(
    fs: &FakeFs,
    editor: &Entity<Editor>,
    text: &str,
    cx: &VisualTestContext,
) {
    let time = editor.read_with(cx, |editor, cx| {
        let buffer = editor.buffer().read(cx).as_singleton().unwrap();
        buffer.read(cx).saved_mtime().unwrap().timestamp_for_user()
    });
    fs.set_next_mtime(time - Duration::from_nanos(100));
    write_elsewhere(fs, text, cx).await;
    wait(SETTLED, cx);
}

async fn assert_survives(fs: &FakeFs, editor: &Entity<Editor>, line: &str, cx: &VisualTestContext) {
    let disk = file(fs).await;
    let page = page(editor, cx);
    let kept = versions(cx).await;
    assert!(
        [&page, &disk]
            .into_iter()
            .chain(&kept)
            .any(|text| text.lines().any(|row| row == line)),
        "missing {line:?} from page {page:?}, file {disk:?} and kept versions {kept:?}"
    );
}

#[gpui::test]
async fn notes_safe_alone_with_the_same_time(cx: &mut TestAppContext) {
    let fs = notes(cx, NOTE).await;
    let (_workspace, editor, mut cx) = open_window(fs.clone(), PATH.as_ref(), "", cx).await;
    write(&editor, "First.", "Mine.", &mut cx);
    let theirs = NOTE.replace("Fourth.", "Winter.");
    replace_at_same_time(&fs, &editor, &theirs, &cx).await;
    assert_survives(&fs, &editor, "Winter.", &cx).await;
}

#[gpui::test]
async fn notes_safe_a_shorter_number(cx: &mut TestAppContext) {
    let original = NOTE.replace("Fourth.", "Turns = 10");
    let (fs, _workspace, editor, mut cx) = open_note(&original, cx).await;
    write(&editor, "First.", "Mine.", &mut cx);
    let theirs = original.replace("Turns = 10", "Turns = 1");
    replace_at_same_time(&fs, &editor, &theirs, &cx).await;
    assert_survives(&fs, &editor, "Turns = 1", &cx).await;
}

#[gpui::test]
async fn notes_safe_a_change_during_the_backup(cx: &mut TestAppContext) {
    let (fs, _workspace, editor, mut cx) = open_note(NOTE, cx).await;
    fs.set_cannot_change_places(true);
    fs.set_flushing_takes(Duration::from_secs(2));
    write(&editor, "First.", "Mine.", &mut cx);
    wait(AUTOSAVE_DELAY + Duration::from_secs(1), &cx);
    assert_eq!(file(&fs).await, NOTE);
    fs.pause_events();
    write_elsewhere(&fs, &NOTE.replace("Fourth.", "Winter."), &cx).await;
    for _ in 0..10 {
        wait(Duration::from_secs(1), &cx);
    }
    fs.unpause_events_and_flush();
    wait(SETTLED, &cx);
    assert_survives(&fs, &editor, "Winter.", &cx).await;
    assert!(file(&fs).await.contains("Mine."));
    assert!(
        versions(&cx)
            .await
            .iter()
            .any(|text| text.contains("Winter."))
    );
}

/// A button of the notice, by what stands on it.
fn offered(
    name: &str,
    editor: &Entity<Editor>,
    cx: &VisualTestContext,
) -> fn(&mut Keeper, EntityId, &mut Window, &mut Context<Keeper>) {
    let key = key(editor, cx);
    let keeper = cx.read(|cx| cx.global::<Keepers>().0.last().unwrap().upgrade().unwrap());
    let answers = keeper.read_with(cx, |keeper, cx| {
        keeper.notes[&key]
            .notice
            .as_ref()
            .unwrap()
            .answers(link_changed(editor, cx))
    });
    let names = answers.iter().map(|(name, _)| *name).collect::<Vec<_>>();
    let answer = answers.into_iter().find(|(answer, _)| *answer == name);
    answer
        .unwrap_or_else(|| panic!("only {names:?} is offered"))
        .1
}

#[gpui::test]
async fn notes_safe_a_formula_in_an_older_encoding(cx: &mut TestAppContext) {
    let fs = notes(cx, NOTE).await;
    let original = "La poutre est chargée et le problème reste entier après la mise à l'épreuve.\n";
    let bytes = original
        .chars()
        .map(|letter| letter as u8)
        .collect::<Vec<_>>();
    fs.write(PATH.as_ref(), &bytes).await.unwrap();
    let (workspace, editor, mut window) =
        open_window(fs.clone(), path!("/notes").as_ref(), "note.md", cx).await;
    assert_eq!(page(&editor, &window), original);
    write(&editor, "poutre", "poutre $θ = π$", &mut window);
    wait(SETTLED, &window);
    // Letters that the old encoding does not have cannot be put into the file as it is.
    assert!(is_told(&workspace, &editor, &window));
    assert_eq!(fs.load_bytes(PATH.as_ref()).await.unwrap(), bytes);
    answer(
        &editor,
        offered("Save as UTF-8", &editor, &window),
        &mut window,
    );
    wait(SETTLED, &window);
    assert!(!is_told(&workspace, &editor, &window));
    assert!(!editor.read_with(&window, |editor, cx| editor.is_dirty(cx)));
    let (_workspace, reopened, cx) = open_window(fs, path!("/notes").as_ref(), "note.md", cx).await;
    assert_eq!(
        page(&reopened, &cx),
        original.replace("poutre", "poutre $θ = π$")
    );
}

#[gpui::test]
async fn notes_safe_the_long_markdown_ending(cx: &mut TestAppContext) {
    let fs = notes(cx, NOTE).await;
    let path = Path::new(path!("/notes/other.markdown"));
    fs.write(path, NOTE.as_bytes()).await.unwrap();
    let (_workspace, editor, mut cx) =
        open_window(fs.clone(), path!("/notes").as_ref(), "other.markdown", cx).await;
    type_without_a_pause(16, &mut cx);
    assert!(page(&editor, &cx).contains("xxxxxxxxxxxxxxxx"));
    assert_ne!(fs.load(path).await.unwrap(), NOTE);
}

#[gpui::test]
async fn notes_safe_same_time_while_closed(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    write(&editor, "First.", "Mine.", &mut cx);
    let time = fs.metadata(PATH.as_ref()).await.unwrap().unwrap().mtime;
    let (_workspace, editor, cx) = restart(
        workspace,
        editor,
        fs.clone(),
        &mut cx,
        async |fs: &FakeFs, cx: &VisualTestContext| {
            fs.set_next_mtime(time.timestamp_for_user() - Duration::from_nanos(100));
            write_elsewhere(fs, &NOTE.replace("Fourth.", "Winter."), cx).await;
            assert_eq!(
                fs.metadata(PATH.as_ref()).await.unwrap().unwrap().mtime,
                time
            );
        },
    )
    .await;
    wait(SETTLED, &cx);
    assert!(page(&editor, &cx).contains("Mine."));
    assert!(
        versions(&cx)
            .await
            .iter()
            .any(|text| text.contains("Winter."))
    );
}

#[gpui::test]
async fn notes_safe_typing_during_close(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    write(&editor, "First.", "Mine.", &mut cx);
    fs.set_flushing_takes(Duration::from_millis(800));
    let close = close_tab(&workspace, &mut cx);
    wait(Duration::from_millis(600), &cx);
    assert!(has_tabs(&workspace, &cx));
    cx.simulate_input("Last words.");
    cx.run_until_parked();
    assert!(page(&editor, &cx).contains("Last words."));
    drop(editor);
    wait(Duration::from_millis(300), &cx);
    fs.set_flushing_takes(Duration::ZERO);
    wait(SETTLED, &cx);
    close.await.unwrap();
    let text = file(&fs).await;
    let kept = versions(&cx).await;
    assert!(
        has_tabs(&workspace, &cx)
            || text.contains("Last words.")
            || kept.iter().any(|text| text.contains("Last words.")),
        "closed with {text:?} on disk and {kept:?} kept"
    );
}

/// The student was told what is lost, and wants it so. What was typed while the disk was slow
/// changes nothing about that, or the tab could never be closed while the disk is full.
#[gpui::test]
async fn closing_without_saving_closes_the_tab(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    write(&editor, "First.", "Mine.", &mut cx);
    fs.set_flushing_takes(Duration::from_millis(800));
    let close = close_tab(&workspace, &mut cx);
    wait(Duration::from_millis(400), &cx);
    cx.simulate_input("Last words.");
    cx.run_until_parked();
    assert!(page(&editor, &cx).contains("Last words."));
    fs.set_cannot_change_places(true);
    fs.set_full(true);
    wait(Duration::from_millis(600), &cx);
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Close Without Saving");
    wait(SETTLED, &cx);
    close.await.unwrap();
    assert!(!has_tabs(&workspace, &cx));
    assert_eq!(file(&fs).await, NOTE);
}

#[gpui::test]
async fn last_look_explicit_utf8_save_with_autosave_off(cx: &mut TestAppContext) {
    let fs = notes(cx, NOTE).await;
    let original = "La poutre est chargée et le problème reste entier après la mise à l'épreuve.\n";
    let bytes = original
        .chars()
        .map(|letter| letter as u8)
        .collect::<Vec<_>>();
    fs.write(PATH.as_ref(), &bytes).await.unwrap();
    let (workspace, editor, mut window) =
        open_window(fs.clone(), path!("/notes").as_ref(), "note.md", cx).await;
    assert_eq!(page(&editor, &window), original);
    window.update(|_, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.workspace.autosave = Some(AutosaveSetting::Off);
            })
        })
    });
    write(&editor, "poutre", "poutre $θ = π$", &mut window);
    window.dispatch_action(Save { save_intent: None });
    wait(SETTLED, &window);
    // Letters that the old encoding does not have cannot be put into the file as it is.
    assert!(is_told(&workspace, &editor, &window));
    assert_eq!(fs.load_bytes(PATH.as_ref()).await.unwrap(), bytes);
    answer(
        &editor,
        offered("Save as UTF-8", &editor, &window),
        &mut window,
    );
    wait(SETTLED, &window);
    assert!(!is_told(&workspace, &editor, &window));
    assert!(!editor.read_with(&window, |editor, cx| editor.is_dirty(cx)));
    let (_workspace, reopened, cx) = open_window(fs, path!("/notes").as_ref(), "note.md", cx).await;
    assert_eq!(
        page(&reopened, &cx),
        original.replace("poutre", "poutre $θ = π$")
    );
}

#[gpui::test]
async fn a_clean_deleted_note_returns_after_a_restart_without_recreating_its_file(
    cx: &mut TestAppContext,
) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    delete_elsewhere(&fs, &cx).await;
    wait(SETTLED, &cx);
    assert!(is_kept(fs.as_ref(), NOTE, &cx).await);
    forget_what_was_said(&cx);
    let (workspace, editor, mut cx) =
        restart(workspace, editor, fs.clone(), &mut cx, async |_, _| {}).await;
    wait(SETTLED, &cx);
    assert_eq!(page(&editor, &cx), NOTE);
    assert!(!fs.is_file(Path::new(PATH)).await);
    let (_workspace, editor, cx) =
        restart(workspace, editor, fs.clone(), &mut cx, async |_, _| {}).await;
    wait(SETTLED, &cx);
    assert_eq!(page(&editor, &cx), NOTE);
    assert!(!fs.is_file(Path::new(PATH)).await);
    write_elsewhere(&fs, "Returned.\n", &cx).await;
    wait(SETTLED, &cx);
    assert_eq!(page(&editor, &cx), "Returned.\n");
    assert_eq!(file(&fs).await, "Returned.\n");
    assert!(versions(&cx).await.iter().any(|text| text == NOTE));
}

#[gpui::test]
async fn a_clean_deleted_note_put_back_while_closed_keeps_both_texts(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    delete_elsewhere(&fs, &cx).await;
    let (_workspace, editor, cx) =
        restart(workspace, editor, fs.clone(), &mut cx, async |fs, cx| {
            write_elsewhere(fs, "New file.\n", cx).await
        })
        .await;
    wait(SETTLED, &cx);
    assert_eq!(page(&editor, &cx), "New file.\n");
    assert_eq!(file(&fs).await, "New file.\n");
    assert!(versions(&cx).await.iter().any(|text| text == NOTE));
}

#[gpui::test]
async fn a_deletion_is_said_even_with_an_earlier_version(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    write_elsewhere(&fs, "Shorter.\n", &cx).await;
    wait(SETTLED, &cx);
    draw(&mut cx);
    assert!(cx.debug_bounds("suzuri-kept").is_some());
    delete_elsewhere(&fs, &cx).await;
    wait(SETTLED, &cx);
    draw(&mut cx);
    assert!(kept_lines(&cx).len() >= 2);
    assert!(cx.debug_bounds("deleted-elsewhere").is_some());
    let close = close_tab(&workspace, &mut cx);
    assert!(cx.has_pending_prompt(), "ask before closing the only page");
    cx.simulate_prompt_answer("Cancel");
    close.await.unwrap();
    assert!(has_tabs(&workspace, &cx));
    assert_eq!(page(&editor, &cx), "Shorter.\n");
    assert!(!fs.is_file(Path::new(PATH)).await);
    let close = close_tab(&workspace, &mut cx);
    cx.simulate_prompt_answer("Keep it");
    close.await.unwrap();
    assert_eq!(file(&fs).await, "Shorter.\n");
    assert!(!has_tabs(&workspace, &cx));
}

#[gpui::test]
async fn a_deleted_note_in_two_columns_asks_only_on_the_last_one(cx: &mut TestAppContext) {
    let (fs, workspace, _editor, mut cx) = open_note(NOTE, cx).await;
    workspace
        .update_in(&mut cx, |workspace, window, cx| {
            let pane = workspace.active_pane().clone();
            workspace.split_and_clone(pane, workspace::SplitDirection::Right, window, cx)
        })
        .await
        .unwrap();
    delete_elsewhere(&fs, &cx).await;
    wait(SETTLED, &cx);
    let close = close_tab(&workspace, &mut cx);
    assert!(!cx.has_pending_prompt());
    close.await.unwrap();
    cx.run_until_parked();
    let close = close_tab(&workspace, &mut cx);
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    close.await.unwrap();
    assert!(has_tabs(&workspace, &cx));
}

#[gpui::test]
async fn a_deleted_note_edited_during_the_question_stays_open(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    delete_elsewhere(&fs, &cx).await;
    let close = close_tab(&workspace, &mut cx);
    assert!(cx.has_pending_prompt());
    write(&editor, "First.", "Last words.", &mut cx);
    cx.simulate_prompt_answer("Close");
    close.await.unwrap();
    assert!(has_tabs(&workspace, &cx));
    assert!(page(&editor, &cx).contains("Last words."));
}

#[gpui::test]
async fn a_deleted_note_put_back_during_the_question_is_left_alone(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    delete_elsewhere(&fs, &cx).await;
    wait(SETTLED, &cx);
    let close = close_tab(&workspace, &mut cx);
    assert!(cx.has_pending_prompt());
    write_elsewhere(&fs, "Returned.\n", &cx).await;
    wait(SETTLED, &cx);
    cx.simulate_prompt_answer("Keep it");
    close.await.unwrap();
    assert!(has_tabs(&workspace, &cx));
    assert_eq!(page(&editor, &cx), "Returned.\n");
    assert_eq!(file(&fs).await, "Returned.\n");
    assert!(versions(&cx).await.iter().any(|text| text == NOTE));
}

#[gpui::test]
async fn a_kept_notice_for_another_note_can_be_dismissed(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    write_elsewhere(&fs, "Shorter.\n", &cx).await;
    wait(SETTLED, &cx);
    let worktree_id = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .project()
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .id()
    });
    workspace
        .update_in(&mut cx, |workspace, window, cx| {
            workspace.open_path((worktree_id, rel_path("data.txt")), None, true, window, cx)
        })
        .await
        .unwrap();
    draw(&mut cx);
    assert!(cx.debug_bounds("suzuri-kept").is_some());
    let dismiss = cx
        .debug_bounds("dismiss-kept")
        .expect("a way to put the line away");
    cx.simulate_click(dismiss.center(), gpui::Modifiers::none());
    draw(&mut cx);
    assert!(cx.debug_bounds("suzuri-kept").is_none());
    assert!(is_kept(fs.as_ref(), NOTE, &cx).await);
    workspace.update_in(&mut cx, |workspace, window, cx| {
        assert!(workspace.activate_item(&editor, true, true, window, cx));
    });
    draw(&mut cx);
    assert!(cx.debug_bounds("suzuri-kept").is_some());
}

#[gpui::test]
async fn a_returned_note_is_no_longer_reported_as_deleted(cx: &mut TestAppContext) {
    let (fs, _workspace, editor, mut cx) = open_note(NOTE, cx).await;
    delete_elsewhere(&fs, &cx).await;
    wait(SETTLED, &cx);
    draw(&mut cx);
    assert_eq!(kept_lines(&cx)[0].why(), Some(Why::Deleted));
    assert!(cx.debug_bounds("deleted-elsewhere").is_some());
    write_elsewhere(&fs, "Returned.\n", &cx).await;
    wait(SETTLED, &cx);
    draw(&mut cx);
    assert_eq!(page(&editor, &cx), "Returned.\n");
    assert!(cx.debug_bounds("deleted-elsewhere").is_none());
    assert!(cx.debug_bounds("suzuri-kept").is_some());
    assert!(versions(&cx).await.iter().any(|text| text == NOTE));
}

#[gpui::test]
async fn missing_page_without_draft_restore(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    cx.update(|_, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings
                    .session
                    .get_or_insert_default()
                    .restore_unsaved_buffers = Some(false);
            })
        })
    });
    delete_elsewhere(&fs, &cx).await;
    let (workspace, editor, mut cx) =
        restart(workspace, editor, fs.clone(), &mut cx, async |_, _| {}).await;
    assert_eq!(
        page(&editor, &cx),
        NOTE,
        "this page was saved, not an unsaved draft"
    );
    assert!(!fs.is_file(Path::new(PATH)).await);
    let (_workspace, editor, cx) =
        restart(workspace, editor, fs.clone(), &mut cx, async |_, _| {}).await;
    assert_eq!(page(&editor, &cx), NOTE);
    assert!(!fs.is_file(Path::new(PATH)).await);
}

#[gpui::test]
async fn missing_page_edited_after_restart_waits_for_permission(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    delete_elsewhere(&fs, &cx).await;
    let (workspace, editor, mut cx) =
        restart(workspace, editor, fs.clone(), &mut cx, async |_, _| {}).await;
    write(&editor, "First.", "Last words.", &mut cx);
    wait(SETTLED, &cx);
    assert!(!fs.is_file(Path::new(PATH)).await);
    assert!(is_told(&workspace, &editor, &cx));
    let (workspace, editor, mut cx) =
        restart(workspace, editor, fs.clone(), &mut cx, async |_, _| {}).await;
    wait(SETTLED, &cx);
    assert!(page(&editor, &cx).contains("Last words."));
    assert!(!fs.is_file(Path::new(PATH)).await);
    let close = close_tab(&workspace, &mut cx);
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    close.await.unwrap();
    assert!(has_tabs(&workspace, &cx));
}

#[gpui::test]
async fn missing_page_kept_when_empty_file_returns(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let time = editor.read_with(&cx, |editor, cx| {
        editor
            .buffer()
            .read(cx)
            .as_singleton()
            .unwrap()
            .read(cx)
            .saved_mtime()
            .unwrap()
            .timestamp_for_user()
    });
    delete_elsewhere(&fs, &cx).await;
    let (workspace, editor, mut cx) =
        restart(workspace, editor, fs.clone(), &mut cx, async |fs, cx| {
            fs.set_next_mtime(time - Duration::from_nanos(100));
            write_elsewhere(fs, "", cx).await
        })
        .await;
    wait(SETTLED, &cx);
    assert_eq!(file(&fs).await, "");
    assert!(versions(&cx).await.iter().any(|text| text == NOTE));
    let (_workspace, _editor, cx) =
        restart(workspace, editor, fs.clone(), &mut cx, async |_, _| {}).await;
    assert!(versions(&cx).await.iter().any(|text| text == NOTE));
}

#[gpui::test]
async fn missing_page_stays_open_when_disk_is_full(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    delete_elsewhere(&fs, &cx).await;
    fs.set_full(true);
    wait(SETTLED, &cx);
    assert!(versions(&cx).await.is_empty());
    let close = close_tab(&workspace, &mut cx);
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Keep it");
    cx.run_until_parked();
    if cx.has_pending_prompt() {
        cx.simulate_prompt_answer("Cancel");
    }
    let _ = close.await;
    assert!(has_tabs(&workspace, &cx));
    assert_eq!(page(&editor, &cx), NOTE);
}

#[gpui::test]
async fn missing_page_close_all_and_others_can_be_cancelled(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let second = workspace
        .update_in(&mut cx, |workspace, window, cx| {
            let worktree = workspace
                .project()
                .read(cx)
                .worktrees(cx)
                .next()
                .unwrap()
                .read(cx)
                .id();
            workspace.open_path((worktree, rel_path("data.txt")), None, true, window, cx)
        })
        .await
        .unwrap();
    delete_elsewhere(&fs, &cx).await;
    for all in [false, true] {
        let pane = workspace.read_with(&cx, |workspace, _| workspace.active_pane().clone());
        let close = pane.update_in(&mut cx, |pane, window, cx| {
            if all {
                pane.close_all_items(&Default::default(), window, cx)
            } else {
                pane.close_other_items(&Default::default(), Some(second.item_id()), window, cx)
            }
        });
        cx.run_until_parked();
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer("Cancel");
        close.await.unwrap();
        assert!(workspace.read_with(&cx, |workspace, cx| {
            workspace
                .items(cx)
                .any(|item| item.item_id() == editor.entity_id())
        }));
    }
}

#[gpui::test]
async fn missing_page_window_close_and_quit(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    delete_elsewhere(&fs, &cx).await;
    prepare_to_close(CloseIntent::CloseWindow, &workspace, &mut cx).await;
    let (workspace, editor, mut cx) =
        restart(workspace, editor, fs.clone(), &mut cx, async |_, _| {}).await;
    assert_eq!(page(&editor, &cx), NOTE);
    prepare_to_close(CloseIntent::Quit, &workspace, &mut cx).await;
    let (_workspace, editor, cx) =
        restart(workspace, editor, fs.clone(), &mut cx, async |_, _| {}).await;
    assert_eq!(page(&editor, &cx), NOTE);
    assert!(!fs.is_file(Path::new(PATH)).await);
}

#[gpui::test]
async fn missing_page_deleted_here_closes_quietly(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let project = workspace.read_with(&cx, |workspace, _| workspace.project().clone());
    project
        .update(&mut cx, |project, cx| {
            let worktree = project.worktrees(cx).next().unwrap().read(cx).id();
            project.delete_file((worktree, rel_path("note.md")).into(), cx)
        })
        .unwrap()
        .await
        .unwrap();
    wait(SETTLED, &cx);
    if !has_tabs(&workspace, &cx) {
        return;
    }
    let (workspace, _editor, mut cx) =
        restart(workspace, editor, fs.clone(), &mut cx, async |_, _| {}).await;
    let close = close_tab(&workspace, &mut cx);
    assert!(
        !cx.has_pending_prompt(),
        "the student deleted the file here"
    );
    close.await.unwrap();
    assert!(!fs.is_file(Path::new(PATH)).await);
}

#[gpui::test]
async fn missing_page_non_notes_and_new_pages_close_quietly(cx: &mut TestAppContext) {
    let fs = notes(cx, NOTE).await;
    for name in ["data.txt", "fresh.md"] {
        let (workspace, _editor, mut cx) =
            open_window(fs.clone(), path!("/notes").as_ref(), name, cx).await;
        if name == "data.txt" {
            fs.remove_file(Path::new(path!("/notes/data.txt")), Default::default())
                .await
                .unwrap();
        }
        wait(SETTLED, &cx);
        let close = close_tab(&workspace, &mut cx);
        assert!(!cx.has_pending_prompt(), "{name}");
        close.await.unwrap();
    }
}

#[gpui::test]
async fn missing_page_waits_when_the_folder_goes_away(cx: &mut TestAppContext) {
    let fs = notes(cx, NOTE).await;
    fs.insert_tree(
        path!("/notes/week"),
        json!({"note.md":NOTE,"note.study":"{}"}),
    )
    .await;
    let (workspace, editor, mut cx) =
        open_window(fs.clone(), path!("/notes").as_ref(), "week/note.md", cx).await;
    fs.remove_dir(
        Path::new(path!("/notes/week")),
        fs::RemoveOptions {
            recursive: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    wait(SETTLED, &cx);
    assert_eq!(page(&editor, &cx), NOTE);
    let (workspace, editor, mut cx) =
        restart(workspace, editor, fs.clone(), &mut cx, async |_, _| {}).await;
    assert_eq!(page(&editor, &cx), NOTE);
    assert!(!fs.is_dir(Path::new(path!("/notes/week"))).await);
    fs.insert_tree(
        path!("/notes/week"),
        json!({"note.md":"Another page.","note.study":"{}"}),
    )
    .await;
    wait(SETTLED, &cx);
    assert_eq!(page(&editor, &cx), "Another page.");
    let close = close_tab(&workspace, &mut cx);
    assert!(!cx.has_pending_prompt());
    close.await.unwrap();
}

#[gpui::test]
async fn missing_page_same_time_return_while_open(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    for text in [NOTE, "Another version.\n"] {
        let time = editor.read_with(&cx, |editor, cx| {
            editor
                .buffer()
                .read(cx)
                .as_singleton()
                .unwrap()
                .read(cx)
                .saved_mtime()
                .unwrap()
                .timestamp_for_user()
        });
        delete_elsewhere(&fs, &cx).await;
        wait(SETTLED, &cx);
        fs.set_next_mtime(time - Duration::from_nanos(100));
        write_elsewhere(&fs, text, &cx).await;
        wait(SETTLED, &cx);
        assert_eq!(page(&editor, &cx), text);
        assert_eq!(file(&fs).await, text);
    }
    let close = close_tab(&workspace, &mut cx);
    assert!(!cx.has_pending_prompt());
    close.await.unwrap();
}

#[gpui::test]
async fn missing_page_two_windows_retain_different_words(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut first) = open_note(NOTE, cx).await;
    let (other, second, mut next) =
        open_window(fs.clone(), path!("/notes").as_ref(), "note.md", cx).await;
    delete_elsewhere(&fs, &first).await;
    write(&editor, "First.", "Here.", &mut first);
    write(&second, "First.", "There.", &mut next);
    wait(SETTLED, &first);
    for (workspace, editor, cx, words) in [
        (workspace, editor, &mut first, "Here."),
        (other, second, &mut next, "There."),
    ] {
        let close = close_tab(&workspace, cx);
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer("Cancel");
        close.await.unwrap();
        assert!(has_tabs(&workspace, cx));
        assert!(page(&editor, cx).contains(words));
    }
    assert!(!fs.is_file(Path::new(PATH)).await);
}

#[gpui::test]
async fn missing_page_folder_rename_follows_the_student(cx: &mut TestAppContext) {
    let fs = notes(cx, NOTE).await;
    fs.insert_tree(
        path!("/notes/week"),
        json!({"note.md":NOTE,"note.study":"{}"}),
    )
    .await;
    let (workspace, editor, mut cx) =
        open_window(fs.clone(), path!("/notes").as_ref(), "week/note.md", cx).await;
    fs.rename(
        Path::new(path!("/notes/week")),
        Path::new(path!("/notes/next")),
        Default::default(),
    )
    .await
    .unwrap();
    wait(SETTLED, &cx);
    assert_eq!(page(&editor, &cx), NOTE);
    write(&editor, "First.", "After the move.", &mut cx);
    wait(SETTLED, &cx);
    assert!(!fs.is_dir(Path::new(path!("/notes/week"))).await);
    assert!(
        fs.load(Path::new(path!("/notes/next/note.md")))
            .await
            .unwrap()
            .contains("After the move.")
    );
    assert!(fs.is_file(Path::new(path!("/notes/next/note.study"))).await);
    let close = close_tab(&workspace, &mut cx);
    assert!(!cx.has_pending_prompt());
    close.await.unwrap();
}

/// The window can still show the old name after another window has seen two notes swap.
#[gpui::test]
async fn a_late_page_cannot_save_over_the_other_note_after_a_replacement(cx: &mut TestAppContext) {
    let fs = notes(cx, NOTE).await;
    let a = Path::new(PATH);
    let b = Path::new(path!("/notes/other.md"));
    let c = Path::new(path!("/notes/aside.md"));
    let other = "The road is wet.\n";
    fs.insert_file(b, other.as_bytes().to_vec()).await;
    cx.update(|cx| KeptVersions::init(path!("/kept").into(), fs.clone(), cx));
    let store = cx.update(|cx| KeptVersions::store(cx).unwrap().0);
    for (name, text) in [(a, NOTE), (b, other)] {
        store.remember(fs.as_ref(), name, text).await.unwrap();
    }
    fs.remove_file(a, Default::default()).await.unwrap();
    fs.insert_file(a, NOTE.as_bytes().to_vec()).await;
    let (workspace, editor, mut cx) =
        open_window(fs.clone(), a.parent().unwrap(), "note.md", cx).await;
    write(&editor, "First.", "Mine.", &mut cx);

    fs.pause_events();
    for (from, to) in [(a, c), (b, a), (c, b)] {
        fs.rename(from, to, Default::default()).await.unwrap();
    }
    let mut moves = Vec::new();
    for (from, to) in [(a, b), (b, a)] {
        let inode = fs.metadata(to).await.unwrap().unwrap().inode;
        moves.push((None, from.into(), to.into(), Some(inode)));
    }
    cx.update(|_, cx| KeptVersions::moved(moves, cx));
    cx.run_until_parked();
    let buffer = cx.read(|cx| note_buffer(&editor, cx).unwrap());
    let project = workspace.read_with(&cx, |workspace, _| workspace.project().clone());
    let save = project
        .update(&mut cx, |p, cx| p.save_buffer(buffer, cx))
        .await;
    assert_eq!(file(&fs).await, other);
    assert_eq!(fs.load(b).await.unwrap(), NOTE);
    assert!(page(&editor, &cx).contains("Mine."));
    assert!(save.unwrap_err().to_string().contains("another note"));
}

/// Start both operations in the same turn, in either order.
#[gpui::test]
async fn saving_as_the_project_renames_the_folder(cx: &mut TestAppContext) {
    let fs = notes(cx, NOTE).await;
    for row in ["move", "writing", "taken", "close"] {
        let taken = row == "taken";
        let root = Path::new(path!("/notes")).join(row);
        fs.insert_tree(&root, json!({"week": {"note.md":NOTE}}))
            .await;
        if taken {
            fs.insert_tree(root.join("next"), json!({"note.md":"Another."}))
                .await;
        }
        let (workspace, editor, mut cx) = open_window(fs.clone(), &root, "week/note.md", cx).await;
        wait(SETTLED, &cx);
        write(&editor, "First.", "Mine.", &mut cx);
        let buffer = cx.read(|cx| note_buffer(&editor, cx).unwrap());
        let project = workspace.read_with(&cx, |workspace, _| workspace.project().clone());
        let (renamed, save) = project.update(&mut cx, |p, cx| {
            let path = p.find_project_path(root.join("week"), cx).unwrap();
            let id = p.entry_for_path(&path, cx).unwrap().id;
            let new = (path.worktree_id, rel_path("next")).into();
            if row == "writing" {
                let save = p.save_buffer(buffer, cx);
                (p.rename_entry(id, new, cx), save)
            } else {
                (p.rename_entry(id, new, cx), p.save_buffer(buffer, cx))
            }
        });
        if row == "close" {
            let closed = close_tab(&workspace, &mut cx);
            if cx.has_pending_prompt() {
                cx.simulate_prompt_answer("Save");
            }
            closed.await.unwrap();
            assert!(!has_tabs(&workspace, &cx));
        }
        assert_eq!(renamed.await.is_err(), taken);
        save.await.unwrap();
        let old = root.join("week/note.md");
        let new = root.join("next/note.md");
        if taken {
            assert_eq!(fs.load(&new).await.unwrap(), "Another.");
        } else {
            assert!(!fs.is_file(&old).await);
        }
        let text = fs.load(if taken { &old } else { &new }).await.unwrap();
        assert_eq!(text, NOTE.replace("First.", "Mine."));
        cx.update(|window, _| window.remove_window());
    }
}
