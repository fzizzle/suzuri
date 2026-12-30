use super::*;
use crate::{
    rename_links,
    rename_record::{CHECK_IO, Record},
};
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
