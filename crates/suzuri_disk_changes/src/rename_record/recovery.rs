//! What the next start does when a file changes while a cut-short rename is being finished.

use super::{Record, Recovery};
use fs::Fs;
use gpui::TestAppContext;
use project::RealFs;
use serde_json::json;
use std::{fs as disk, path::Path};
use util::test::TempTree;

const BEFORE: &str = "[[Old]]\n";
const AFTER: &str = "[[New]]\n";
const NOT_FINISHED: &str =
    "The rename of “Old” was not finished. Still to change by hand: “Reader”.";

async fn cut_short(root: &Path, fs: &dyn Fs) -> Record {
    let moved = suzuri_note_text::Move {
        from: root.join("Old.md"),
        to: root.join("New.md"),
    };
    let writes = ["Reader.md", "Second.md"].map(|name| suzuri_note_text::Write {
        path: root.join(name),
        before: BEFORE.into(),
        after: AFTER.into(),
    });
    let record = Record::new(fs, &moved, root.to_path_buf(), &writes)
        .await
        .unwrap();
    disk::rename(root.join("Old.md"), root.join("New.md")).unwrap();
    record
}

fn vault() -> TempTree {
    TempTree::new(json!({
        "Old.md": "old\n",
        "Reader.md": BEFORE,
        "Second.md": BEFORE,
    }))
}

#[gpui::test]
async fn test_a_change_while_a_cut_short_rename_is_finished_stays(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let real_fs = RealFs::new(None, cx.executor());
    let mut results = Vec::new();
    for replace in [false, true] {
        let folder = vault();
        let root = folder.path();
        let record = cut_short(root, real_fs.as_ref()).await;
        let reader = root.join("Reader.md");
        let told = record
            .finish_with(real_fs.as_ref(), |_, path| {
                if path == reader {
                    if replace {
                        let replacement = path.with_extension("replacement");
                        disk::write(&replacement, "mine\n").unwrap();
                        disk::rename(replacement, path).unwrap();
                    } else {
                        disk::write(path, "mine\n").unwrap();
                    }
                }
            })
            .await;
        results.push((disk::read_to_string(reader).unwrap(), told));
        assert_eq!(disk::read_to_string(root.join("Second.md")).unwrap(), AFTER);
    }
    assert_eq!(
        results,
        vec![("mine\n".to_string(), Some(NOT_FINISHED.to_string())); 2]
    );
}

#[gpui::test]
async fn test_a_hard_link_keeps_its_names_when_a_cut_short_rename_is_finished(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let real_fs = RealFs::new(None, cx.executor());
    for linked_before_replay in [true, false] {
        let folder = vault();
        let root = folder.path();
        let reader = root.join("Reader.md");
        let shared = root.join("Shared.md");
        if linked_before_replay {
            disk::hard_link(&reader, &shared).unwrap();
        }
        let record = cut_short(root, real_fs.as_ref()).await;
        let told = record
            .finish_with(real_fs.as_ref(), |_, path| {
                if path == reader && !linked_before_replay {
                    disk::hard_link(path, &shared).unwrap();
                }
            })
            .await;

        assert_eq!(disk::read_to_string(&reader).unwrap(), BEFORE);
        assert_eq!(disk::read_to_string(root.join("Second.md")).unwrap(), AFTER);
        disk::write(&reader, "together\n").unwrap();
        assert_eq!(disk::read_to_string(&shared).unwrap(), "together\n");
        assert_eq!(told.as_deref(), Some(NOT_FINISHED));
    }
}

#[cfg(unix)]
#[gpui::test]
async fn the_same_words_in_another_file_do_not_authorize_replay(cx: &mut TestAppContext) {
    use std::os::unix::fs::{MetadataExt as _, symlink};

    cx.executor().allow_parking();
    let real_fs = RealFs::new(None, cx.executor());
    for is_link in [false, true] {
        let folder = vault();
        let root = folder.path();
        let record = cut_short(root, real_fs.as_ref()).await;
        let reader = root.join("Reader.md");
        let replacement = root.join("replacement");
        if is_link {
            disk::write(root.join("other"), BEFORE).unwrap();
            symlink("other", &replacement).unwrap();
        } else {
            disk::write(&replacement, BEFORE).unwrap();
        }
        let inode = disk::symlink_metadata(&replacement).unwrap().ino();
        let told = record
            .finish_with(real_fs.as_ref(), |_, path| {
                if path == reader {
                    disk::rename(&replacement, path).unwrap();
                }
            })
            .await;
        assert_eq!(disk::symlink_metadata(&reader).unwrap().ino(), inode);
        assert_eq!(disk::read_to_string(reader).unwrap(), BEFORE);
        assert_eq!(told.as_deref(), Some(NOT_FINISHED));
    }
}

#[gpui::test]
async fn an_edit_during_rollback_is_kept_and_named(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let real_fs = RealFs::new(None, cx.executor());
    let folder = vault();
    let root = folder.path();
    let record = cut_short(root, real_fs.as_ref()).await;
    let reader = root.join("Reader.md");
    let told = record
        .finish_with(real_fs.as_ref(), |from, to| {
            if to == reader {
                disk::write(to, "first edit").unwrap();
            } else if from == reader {
                disk::write(from, "second edit").unwrap();
            }
        })
        .await
        .unwrap();

    assert_eq!(disk::read_to_string(reader).unwrap(), "first edit");
    let other = disk::read_dir(root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| disk::read_to_string(path).unwrap() == "second edit")
        .expect("lost the edit made during rollback");
    assert!(
        told.contains("not finished") && told.contains("“Reader”"),
        "{told}"
    );
    assert!(
        told.contains(other.file_name().unwrap().to_str().unwrap()),
        "{told}"
    );
}

async fn restart(
    root: &Path,
    fs: &dyn Fs,
    moved: &suzuri_note_text::Move,
    path: Option<&Path>,
) -> Record {
    let writes = path.map(|path| suzuri_note_text::Write {
        path: path.into(),
        before: BEFORE.into(),
        after: AFTER.into(),
    });
    let record = Record::new(fs, moved, root.into(), writes.as_slice())
        .await
        .unwrap();
    let journal = tempfile::tempdir().unwrap();
    let kept = journal.path().join("rename.json");
    let live = record.keep(&kept).unwrap();
    disk::create_dir_all(moved.to.parent().unwrap()).unwrap();
    disk::rename(&moved.from, &moved.to).unwrap();
    drop(live);
    let Recovery::Pending(record, _journal) = Recovery::read(&kept).unwrap() else {
        panic!("expected the interrupted rename");
    };
    *record
}

#[cfg(unix)]
#[gpui::test]
async fn restart_keeps_an_unrelated_reader_or_a_redirected_folder(cx: &mut TestAppContext) {
    use std::os::unix::fs::symlink;
    cx.executor().allow_parking();
    let fs = RealFs::new(None, cx.executor());
    for redirect in [true, false] {
        let folder = TempTree::new(json!({"Old.md": "note", "inside": {"Reader.md": BEFORE}}));
        let root = folder.path();
        let outside = tempfile::tempdir().unwrap();
        let moved = suzuri_note_text::Move {
            from: root.join("Old.md"),
            to: root.join("New.md"),
        };
        let reader = root.join("inside/Reader.md");
        let record = restart(root, fs.as_ref(), &moved, Some(&reader)).await;
        if redirect {
            let other = outside.path().join("other");
            disk::rename(root.join("inside"), &other).unwrap();
            symlink(other, root.join("inside")).unwrap();
        } else {
            disk::rename(&reader, root.join("saved")).unwrap();
            disk::write(&reader, BEFORE).unwrap();
        }
        let told = record.finish(fs.as_ref()).await;
        assert_eq!(disk::read_to_string(reader).unwrap(), BEFORE);
        assert_eq!(told.as_deref(), Some(NOT_FINISHED));
    }
}

#[gpui::test]
async fn restart_only_moves_the_original_study_list(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let fs = RealFs::new(None, cx.executor());
    for replace in [true, false] {
        let folder = TempTree::new(json!({"Old.md": "note", "Old.study": "{}"}));
        let root = folder.path();
        let moved = suzuri_note_text::Move {
            from: root.join("Old.md"),
            to: root.join("New.md"),
        };
        let record = restart(root, fs.as_ref(), &moved, None).await;
        let old = root.join("Old.study");
        let text = if replace {
            disk::rename(&old, root.join("saved")).unwrap();
            "{}"
        } else {
            "an edit"
        };
        disk::write(&old, text).unwrap();
        let told = record.finish(fs.as_ref()).await.unwrap();
        assert_eq!(disk::read_to_string(old).unwrap(), text);
        assert!(!root.join("New.study").exists());
        assert!(
            told.contains("not finished") && told.contains("Old.study"),
            "{told}"
        );
    }
}

#[gpui::test]
async fn restart_follows_a_reader_inside_a_moved_folder(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let fs = RealFs::new(None, cx.executor());
    let folder = TempTree::new(json!({"Old": {"Reader.md": BEFORE}}));
    let root = folder.path();
    let moved = suzuri_note_text::Move {
        from: root.join("Old"),
        to: root.join("new folder/New"),
    };
    let reader = moved.to.join("Reader.md");
    let record = restart(root, fs.as_ref(), &moved, Some(&reader)).await;
    let told = record.finish(fs.as_ref()).await;
    assert_eq!(disk::read_to_string(reader).unwrap(), AFTER);
    assert_eq!(told.as_deref(), Some("The rename of “Old” was finished."));
}

#[gpui::test]
async fn restart_after_exchange_names_the_edit_left_beside_the_reader(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let fs = RealFs::new(None, cx.executor());
    let folder = TempTree::new(json!({"Old.md": "note", "Reader.md": BEFORE}));
    let root = folder.path();
    let moved = suzuri_note_text::Move {
        from: root.join("Old.md"),
        to: root.join("New.md"),
    };
    let reader = root.join("Reader.md");
    let record = restart(root, fs.as_ref(), &moved, Some(&reader)).await;
    let beside = reader.with_added_extension("rename.saved");
    disk::write(&beside, AFTER).unwrap();
    disk::write(&reader, "late edit").unwrap();
    fs.change_places(&reader, &beside).await.unwrap();
    let told = record.finish(fs.as_ref()).await;
    assert_eq!(disk::read_to_string(reader).unwrap(), AFTER);
    assert_eq!(disk::read_to_string(beside).unwrap(), "late edit");
    assert!(
        told.as_ref().is_some_and(
            |text| text.contains("Reader.md.rename.saved") && text.contains("not finished")
        ),
        "{told:?}"
    );
}

#[gpui::test]
async fn restart_names_a_list_that_cannot_follow_the_note(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let fs = RealFs::new(None, cx.executor());
    let folder = TempTree::new(json!({"Old.md": "note", "Old.study": "{}", "sub": {}}));
    let root = folder.path();
    let moved = suzuri_note_text::Move {
        from: root.join("Old.md"),
        to: root.join("New.md"),
    };
    let record = restart(root, fs.as_ref(), &moved, None).await;
    disk::write(root.join("sub/New.md"), "namesake").unwrap();
    let told = record.finish(fs.as_ref()).await.unwrap();
    assert_eq!(disk::read_to_string(root.join("Old.study")).unwrap(), "{}");
    assert!(
        told.contains("not finished") && told.contains("Old.study"),
        "{told}"
    );
}

#[cfg(unix)]
#[gpui::test]
async fn restart_leaves_a_list_in_a_redirected_folder(cx: &mut TestAppContext) {
    use std::os::unix::fs::symlink;
    cx.executor().allow_parking();
    let fs = RealFs::new(None, cx.executor());
    for redirect in ["source", "destination"] {
        let folder = TempTree::new(
            json!({"source": {"Old.md": "note", "Old.study": "{}"}, "destination": {}}),
        );
        let root = folder.path();
        let outside = tempfile::tempdir().unwrap();
        let moved = suzuri_note_text::Move {
            from: root.join("source/Old.md"),
            to: root.join("destination/New.md"),
        };
        let record = restart(root, fs.as_ref(), &moved, None).await;
        let other = outside.path().join(redirect);
        disk::rename(root.join(redirect), &other).unwrap();
        symlink(other, root.join(redirect)).unwrap();
        let told = record.finish(fs.as_ref()).await.unwrap();
        assert_eq!(
            disk::read_to_string(root.join("source/Old.study")).unwrap(),
            "{}"
        );
        assert!(!root.join("destination/New.study").exists());
        assert!(
            told.contains("not finished") && told.contains("Old.study"),
            "{told}"
        );
    }
}

#[gpui::test]
async fn restart_refuses_a_record_without_file_identities(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let fs = RealFs::new(None, cx.executor());
    let folder = vault();
    let root = folder.path();
    let record = cut_short(root, fs.as_ref()).await;
    let mut old = serde_json::to_value(record).unwrap();
    let fields = old.as_object_mut().unwrap();
    fields.remove("targets");
    fields.remove("list_digest");
    let record: Record = serde_json::from_value(old).unwrap();
    let told = record.finish(fs.as_ref()).await.unwrap();
    for name in ["Reader", "Second"] {
        assert_eq!(
            disk::read_to_string(root.join(format!("{name}.md"))).unwrap(),
            BEFORE
        );
        assert!(told.contains(name), "{told}");
    }
}
