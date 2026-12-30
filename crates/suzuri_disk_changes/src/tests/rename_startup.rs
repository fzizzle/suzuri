use super::*;
use crate::{
    rename_links,
    rename_record::{CHECK_IO, Record},
};
use std::fs::{self as disk, read_to_string};
use suzuri_note_text::{Move, Write};

async fn record_for(root: &Path, fs: &RealFs) -> Record {
    let moved = Move {
        from: root.join("Old.md"),
        to: root.join("New.md"),
    };
    let write = Write {
        path: root.join("Reader.md"),
        before: "[[Old]]".into(),
        after: "[[New]]".into(),
    };
    Record::new(fs, &moved, root.into(), &[write])
        .await
        .unwrap()
}

#[cfg(unix)]
#[gpui::test]
async fn the_rename_journal_is_private_even_with_a_stale_file(cx: &mut TestAppContext) {
    use std::{
        fs,
        os::unix::fs::{PermissionsExt as _, symlink},
    };

    cx.executor().allow_parking();
    let real_fs = RealFs::new(None, cx.executor());
    let folder = TempTree::new(json!({"Old.md": "note", "Reader.md": "[[Old]]"}));
    let record = record_for(folder.path(), &real_fs).await;
    for stale in ["absent", "file", "link"] {
        let journal = TempTree::new(json!({"Other.md": "untouched"}));
        let at = journal.path().join("unfinished.json");
        let temp = at.with_extension("new");
        let other = journal.path().join("Other.md");
        if stale == "file" {
            fs::write(&temp, "stale").unwrap();
            fs::set_permissions(&temp, fs::Permissions::from_mode(0o644)).unwrap();
        } else if stale == "link" {
            symlink(&other, &temp).unwrap();
        }
        record.keep(&at).unwrap();
        assert_eq!(fs::read_to_string(other).unwrap(), "untouched", "{stale}");
        let stored = fs::symlink_metadata(&at).unwrap();
        assert!(stored.is_file(), "{stale}");
        assert_eq!(stored.permissions().mode() & 0o077, 0, "{stale}");
    }
}

#[gpui::test]
fn an_empty_start_needs_no_workspace(cx: &mut TestAppContext) {
    let kept = TempTree::new(json!({}));
    CHECK_IO.set(Some(cx.executor()));
    let turns = cx.update(|cx| {
        rename_links::init(kept.path().join("unfinished.json"), cx);
        rename_links::turns(cx)
    });
    cx.run_until_parked();
    CHECK_IO.set(None);
    assert!(turns.try_lock().is_some());
}

#[gpui::test]
async fn startup_finishes_before_the_next_rename_can_keep_its_record(cx: &mut TestAppContext) {
    init_test(cx);
    cx.executor().allow_parking();
    let fs = RealFs::new(None, cx.executor());
    let folder = TempTree::new(json!({"Old.md": "note", "Reader.md": "[[Old]]"}));
    let root = folder.path();
    let kept = keep_elsewhere(cx);
    let at = kept.path().join("unfinished.json");
    record_for(root, &fs).await.keep(&at).unwrap();
    std::fs::rename(root.join("Old.md"), root.join("New.md")).unwrap();

    CHECK_IO.set(Some(cx.executor()));
    let turns = cx.update(|cx| {
        rename_links::init(at.clone(), cx);
        rename_links::turns(cx)
    });
    let mut next = turns.lock_owned();
    assert!(
        futures::poll!(&mut next).is_pending(),
        "the next rename can replace the record"
    );

    cx.run_until_parked();
    assert!(matches!(
        std::fs::File::open(&at).unwrap().try_lock(),
        Err(std::fs::TryLockError::WouldBlock)
    ));
    let project = Project::test(fs, [root], cx).await;
    cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let _turn = next.await;
    CHECK_IO.set(None);
    assert!(!at.exists());
    assert_eq!(
        std::fs::read_to_string(root.join("Reader.md")).unwrap(),
        "[[New]]"
    );
}

const BOARD: &str = r#"{"nodes":[{"id":"card","type":"file","x":0,"y":0,"width":200,"height":120,"file":"A.md"}],"edges":[]}"#;

async fn plan_move(
    root: &Path,
    to: &str,
    cx: &mut TestAppContext,
) -> (TempTree, project::AfterRename) {
    init_test(cx);
    cx.executor().allow_parking();
    let kept = keep_elsewhere(cx);
    let at = kept.path().join("unfinished.json");
    cx.update(|cx| rename_links::init(at.clone(), cx));
    let project = Project::test(RealFs::new(None, cx.executor()), [root], cx).await;
    let after = cx
        .update(|cx| rename_links::rename(project, root.join("A.md"), root.join(to), cx))
        .await
        .unwrap();
    assert!(at.is_file());
    (kept, after)
}

async fn restart(root: &Path, at: PathBuf, cx: &mut TestAppContext) {
    init_test(cx);
    cx.executor().allow_parking();
    let _kept = keep_elsewhere(cx);
    let turns = cx.update(|cx| {
        rename_links::init(at.clone(), cx);
        rename_links::turns(cx)
    });
    let project = Project::test(RealFs::new(None, cx.executor()), [root], cx).await;
    cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let _turn = turns.lock_owned().await;
    assert!(!at.exists());
}

#[gpui::test]
async fn restart_after_a_case_only_move_follows_the_original(
    cx: &mut TestAppContext,
    fresh: &mut TestAppContext,
) {
    let folder = TempTree::new(json!({"A.md": "first", "Map.canvas": BOARD}));
    let root = folder.path();
    let (kept, after) = plan_move(root, "a.md", cx).await;
    disk::rename(root.join("A.md"), root.join("a.md")).unwrap();
    drop(after);
    assert_eq!(read_to_string(root.join("Map.canvas")).unwrap(), BOARD);
    restart(root, kept.path().join("unfinished.json"), fresh).await;
    assert_eq!(read_to_string(root.join("a.md")).unwrap(), "first");
    assert_eq!(
        read_to_string(root.join("Map.canvas")).unwrap(),
        BOARD.replace("A.md", "a.md")
    );
}

#[gpui::test]
async fn restart_after_a_late_collision_leaves_the_card_alone(
    cx: &mut TestAppContext,
    fresh: &mut TestAppContext,
) {
    let folder = TempTree::new(json!({"A.md": "first", "Map.canvas": BOARD}));
    let root = folder.path();
    let from = root.join("A.md");
    let to = root.join("a.md");
    if to.exists() {
        return; // This disk cannot hold both spellings.
    }
    let (kept, after) = plan_move(root, "a.md", cx).await;
    disk::write(&to, "second").unwrap();
    let fs = RealFs::new(None, cx.executor());
    assert!(fs.rename(&from, &to, Default::default()).await.is_err());
    drop(after);
    restart(root, kept.path().join("unfinished.json"), fresh).await;
    assert_eq!(read_to_string(from).unwrap(), "first");
    assert_eq!(read_to_string(to).unwrap(), "second");
    assert_eq!(read_to_string(root.join("Map.canvas")).unwrap(), BOARD);
}

#[cfg(unix)]
#[gpui::test]
async fn restart_rejects_the_same_substitute_as_the_live_move(
    cx: &mut TestAppContext,
    fresh: &mut TestAppContext,
) {
    let folder = TempTree::new(json!({"A.md": "first", "Map.canvas": BOARD}));
    let root = folder.path();
    let (kept, after) = plan_move(root, "a.md", cx).await;
    disk::rename(root.join("A.md"), root.join("a.md")).unwrap();
    disk::rename(root.join("a.md"), root.join("Aside.md")).unwrap();
    std::os::unix::fs::symlink("Aside.md", root.join("a.md")).unwrap();

    // Preserve the record from just before the callback so both paths see the same move.
    let interrupted = kept.path().join("interrupted.json");
    disk::copy(kept.path().join("unfinished.json"), &interrupted).unwrap();
    cx.update(|cx| after(true, None, cx)).await;
    assert_eq!(read_to_string(root.join("Map.canvas")).unwrap(), BOARD);

    restart(root, interrupted, fresh).await;
    assert_eq!(read_to_string(root.join("Aside.md")).unwrap(), "first");
    assert_eq!(read_to_string(root.join("Map.canvas")).unwrap(), BOARD);
}

fn linked_notes() -> TempTree {
    TempTree::new(json!({
        "A.md": "first",
        "Map.canvas": BOARD,
        "pages": {"Reader.md": "[[A]]\n"}
    }))
}

#[gpui::test]
async fn restart_keeps_an_edited_card_and_finishes_the_other_link(
    cx: &mut TestAppContext,
    fresh: &mut TestAppContext,
) {
    let folder = linked_notes();
    let root = folder.path();
    let (kept, after) = plan_move(root, "New.md", cx).await;
    disk::rename(root.join("A.md"), root.join("New.md")).unwrap();
    drop(after);
    let edited = BOARD.replace("A.md", "Other.md");
    disk::write(root.join("Map.canvas"), &edited).unwrap();

    restart(root, kept.path().join("unfinished.json"), fresh).await;
    assert_eq!(read_to_string(root.join("Map.canvas")).unwrap(), edited);
    assert_eq!(
        read_to_string(root.join("pages/Reader.md")).unwrap(),
        "[[New]]\n"
    );
}

#[cfg(unix)]
#[gpui::test]
async fn restart_leaves_a_copy_outside_the_opened_folder_alone(
    cx: &mut TestAppContext,
    fresh: &mut TestAppContext,
) {
    let folder = linked_notes();
    let root = folder.path();
    let (kept, after) = plan_move(root, "New.md", cx).await;
    disk::rename(root.join("A.md"), root.join("New.md")).unwrap();
    drop(after);
    let outside = TempTree::new(json!({"Reader.md": "[[A]]\n"}));
    disk::rename(root.join("pages"), root.join("aside")).unwrap();
    std::os::unix::fs::symlink(outside.path(), root.join("pages")).unwrap();

    restart(root, kept.path().join("unfinished.json"), fresh).await;
    assert_eq!(
        read_to_string(root.join("Map.canvas")).unwrap(),
        BOARD.replace("A.md", "New.md")
    );
    assert_eq!(
        read_to_string(outside.path().join("Reader.md")).unwrap(),
        "[[A]]\n"
    );
}

#[gpui::test]
async fn a_damaged_record_is_kept_and_the_next_rename_can_proceed(cx: &mut TestAppContext) {
    use std::fs;

    init_test(cx);
    cx.executor().allow_parking();
    let folder = TempTree::new(json!({"Old.md": "first", "Reader.md": "[[Old]]"}));
    let root = folder.path();
    let kept = keep_elsewhere(cx);
    let at = kept.path().join("unfinished.json");
    let damaged = br#"{"from":"Old.md","writes":["#;
    fs::write(&at, damaged).unwrap();
    cx.update(|cx| rename_links::init(at.clone(), cx));
    let project = Project::test(RealFs::new(None, cx.executor()), [root], cx).await;
    let mut events = cx.events(&project);
    cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    cx.run_until_parked();
    let notice = std::iter::from_fn(|| events.try_recv().ok()).find_map(|event| match event {
        project::Event::Toast {
            notification_id,
            message,
            ..
        } if notification_id == "rename-recovery" => Some(message),
        _ => None,
    });

    project
        .update(cx, |project, cx| {
            let path = project.find_project_path(&root.join("Old.md"), cx).unwrap();
            let entry = project.entry_for_path(&path, cx).unwrap().id;
            project.rename_entry(entry, (path.worktree_id, rel_path("New.md")).into(), cx)
        })
        .await
        .unwrap();
    assert_eq!(
        fs::read_to_string(root.join("Reader.md")).unwrap(),
        "[[New]]"
    );
    assert!(!at.exists());
    let saved = fs::read_dir(kept.path())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| fs::read(path).is_ok_and(|bytes| bytes == damaged))
        .expect("the original record");
    assert!(notice.unwrap().contains(&saved.display().to_string()));
}
