use super::*;
use crate::{rename_links, rename_record::Record};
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
