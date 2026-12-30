use super::*;
use crate::{rename_links, rename_record::Record};
use suzuri_note_text::{Move, Write};

async fn record_for(root: &Path, fs: &RealFs, to: &str) -> Record {
    let moved = Move {
        from: root.join("Old.md"),
        to: root.join(to),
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
    let record = record_for(folder.path(), &real_fs, "New.md").await;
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
async fn a_second_record_does_not_replace_an_unfinished_one(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let fs = RealFs::new(None, cx.executor());
    let folder = TempTree::new(json!({"Old.md": "note", "Reader.md": "[[Old]]"}));
    let journal = TempTree::new(json!({}));
    let at = journal.path().join("unfinished.json");
    record_for(folder.path(), &fs, "New.md")
        .await
        .keep(&at)
        .unwrap();
    let pending = std::fs::read(&at).unwrap();
    let second = record_for(folder.path(), &fs, "Other.md").await;
    assert!(second.keep(&at).is_err());
    assert_eq!(std::fs::read(&at).unwrap(), pending);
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
    record_for(root, &fs, "New.md").await.keep(&at).unwrap();
    std::fs::rename(root.join("Old.md"), root.join("New.md")).unwrap();

    let turns = cx.update(|cx| {
        rename_links::init(at.clone(), cx);
        rename_links::turns(cx)
    });
    let mut next = turns.lock_owned();
    assert!(
        futures::poll!(&mut next).is_pending(),
        "the next rename can replace the record"
    );

    let project = Project::test(fs, [root], cx).await;
    cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let _turn = next.await;
    assert!(!at.exists());
    assert_eq!(
        std::fs::read_to_string(root.join("Reader.md")).unwrap(),
        "[[New]]"
    );
}
