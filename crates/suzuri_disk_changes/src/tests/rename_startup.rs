use super::*;
use crate::{rename_links, rename_record::Record};
use std::fs::{self as disk, read_to_string};
use suzuri_note_text::{Move, Write};

#[gpui::test]
async fn startup_finishes_before_the_next_rename_can_keep_its_record(cx: &mut TestAppContext) {
    init_test(cx);
    cx.executor().allow_parking();
    let fs = RealFs::new(None, cx.executor());
    let folder = TempTree::new(json!({"Old.md": "note", "Reader.md": "[[Old]]"}));
    let root = folder.path();
    let kept = keep_elsewhere(cx);
    let at = kept.path().join("unfinished.json");
    let moved = Move {
        from: root.join("Old.md"),
        to: root.join("New.md"),
    };
    let write = Write {
        path: root.join("Reader.md"),
        before: "[[Old]]".into(),
        after: "[[New]]".into(),
    };
    let record = Record::new(fs.as_ref(), &moved, root.into(), &[write])
        .await
        .unwrap();
    record.keep(&at).unwrap();
    std::fs::rename(&moved.from, &moved.to).unwrap();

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
    cx.update(|cx| after(cx)).await;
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
