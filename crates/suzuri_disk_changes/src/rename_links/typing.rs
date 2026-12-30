//! Tests that an automatic link rewrite does not overwrite words typed while its diff is made.

use super::{Plan, write_one};
use gpui::{App, AsyncApp, Entity, Global, Task, TestAppContext};
use language::{Buffer, BufferEvent};
use project::{FakeFs, Project};
use serde_json::json;
use settings::{AutosaveSetting, SettingsStore};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use suzuri_kept::KeptVersions;
use suzuri_note_text::{Decision, ListFate, Write};
use util::path;

const BEFORE: &str = "see [[Old]]\n\nmore\n";
const AFTER: &str = "see [[New]]\n\nmore\n";
const TYPED: &str = "see [[Oxld]]\n\nmore\n";

struct OpenPage {
    fs: Arc<FakeFs>,
    project: Entity<Project>,
    buffer: Entity<Buffer>,
    write: Write,
}

async fn open_page(cx: &mut TestAppContext) -> OpenPage {
    open_file("Reader.md", BEFORE, AFTER, cx).await
}

async fn open_file(name: &str, before: &str, after: &str, cx: &mut TestAppContext) -> OpenPage {
    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        path!("/notes"),
        json!({ (name): before, "Other.md": BEFORE }),
    )
    .await;
    cx.update(|cx| {
        let mut settings = SettingsStore::test(cx);
        settings.update_user_settings(cx, |settings| {
            settings.workspace.autosave = Some(AutosaveSetting::Off);
        });
        cx.set_global(settings);
        crate::rename_links::init(PathBuf::new(), cx);
        KeptVersions::init(path!("/kept").into(), fs.clone(), cx);
    });
    let project = Project::test(fs.clone(), [path!("/notes").as_ref()], cx).await;
    let path = Path::new(path!("/notes")).join(name);
    let buffer = open_buffer(&project, &path, cx).await;
    assert_eq!(buffer.read_with(cx, |page, _| page.text()), before);
    OpenPage {
        fs,
        project,
        buffer,
        write: Write {
            path,
            before: before.into(),
            after: after.into(),
        },
    }
}

async fn open_buffer(
    project: &Entity<Project>,
    path: &Path,
    cx: &mut TestAppContext,
) -> Entity<Buffer> {
    let buffer = project
        .update(cx, |project, cx| project.open_local_buffer(path, cx))
        .await
        .unwrap();
    cx.run_until_parked();
    assert!(!buffer.read_with(cx, |page, _| page.is_dirty()));
    buffer
}

fn disk(page: &OpenPage) -> String {
    String::from_utf8(page.fs.read_file_sync(&page.write.path).unwrap()).unwrap()
}

fn type_in_link(buffer: &Entity<Buffer>, cx: &mut App) {
    buffer.update(cx, |page, cx| {
        let at = BEFORE.find("Old").expect("the link names Old") + 1;
        page.edit([(at..at, "x")], None, cx);
    });
}

struct AtDiff(Box<dyn FnOnce(&mut App) -> Task<()>>);

impl Global for AtDiff {}

fn when_diff_is_computed(cx: &mut TestAppContext, hook: impl FnOnce(&mut App) + 'static) {
    cx.update(|cx| {
        cx.set_global(AtDiff(Box::new(move |cx| {
            hook(cx);
            Task::ready(())
        })))
    });
}

pub(super) fn after_diff(cx: &mut AsyncApp) -> Task<()> {
    cx.update(|cx| {
        if cx.has_global::<AtDiff>() {
            let AtDiff(hook) = cx.remove_global();
            hook(cx)
        } else {
            Task::ready(())
        }
    })
}

async fn rewrite(page: &OpenPage, cx: &mut TestAppContext) -> anyhow::Result<()> {
    let root = PathBuf::from(path!("/notes"));
    let plan = Plan {
        decision: Decision::default(),
        searched: root.clone(),
        fate: ListFate::Nothing,
        real_roots: vec![root],
    };
    write_one(&page.project, &page.write, &plan, &mut cx.to_async()).await
}

#[gpui::test]
async fn a_rename_skips_a_folder_redirected_during_the_diff(cx: &mut TestAppContext) {
    use futures::FutureExt as _;

    let page = open_page(cx).await;
    let fs = page.fs.clone();
    fs.insert_tree(path!("/outside"), json!({ "Reader.md": BEFORE }))
        .await;
    fs.pause_events();
    when_diff_is_computed(cx, move |_| {
        fs.insert_symlink(path!("/notes"), path!("/outside").into())
            .now_or_never()
            .expect("redirect the folder before the writer resumes");
    });

    let error = rewrite(&page, cx).await.unwrap_err();
    assert!(
        error.to_string().contains("outside the opened folder"),
        "{error}"
    );
    assert_eq!(
        page.fs.read_file_sync(path!("/outside/Reader.md")).unwrap(),
        BEFORE.as_bytes()
    );
    assert_eq!(page.buffer.read_with(cx, |page, _| page.text()), BEFORE);
    assert!(!page.buffer.read_with(cx, |page, _| page.is_dirty()));
}

#[gpui::test]
async fn a_link_is_written_when_nothing_is_typed(cx: &mut TestAppContext) {
    let page = open_page(cx).await;

    let result = rewrite(&page, cx).await;
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(page.buffer.read_with(cx, |page, _| page.text()), AFTER);
    assert!(!page.buffer.read_with(cx, |page, _| page.is_dirty()));
    assert_eq!(disk(&page), AFTER);
}

#[gpui::test]
async fn typing_in_a_link_stays_unsaved(cx: &mut TestAppContext) {
    let page = open_page(cx).await;
    let buffer = page.buffer.clone();
    when_diff_is_computed(cx, move |cx| type_in_link(&buffer, cx));

    let result = rewrite(&page, cx).await;
    assert_eq!(disk(&page), BEFORE, "rename returned {result:?}");
    assert!(result.is_err(), "{result:?}");
    assert_eq!(page.buffer.read_with(cx, |page, _| page.text()), TYPED);
    assert!(page.buffer.read_with(cx, |page, _| page.is_dirty()));
}

#[gpui::test]
async fn typing_in_another_window_stops_the_rewrite(cx: &mut TestAppContext) {
    let page = open_page(cx).await;
    let second = Project::test(page.fs.clone(), [path!("/notes").as_ref()], cx).await;
    let second_buffer = open_buffer(&second, &page.write.path, cx).await;
    assert_ne!(page.buffer, second_buffer);
    let hook_buffer = second_buffer.clone();
    when_diff_is_computed(cx, move |cx| type_in_link(&hook_buffer, cx));

    let result = rewrite(&page, cx).await;
    assert_eq!(disk(&page), BEFORE, "rename returned {result:?}");
    assert!(result.is_err(), "{result:?}");
    assert_eq!(second_buffer.read_with(cx, |page, _| page.text()), TYPED);
    assert!(second_buffer.read_with(cx, |page, _| page.is_dirty()));
    assert_eq!(page.buffer.read_with(cx, |page, _| page.text()), BEFORE);
    assert!(!page.buffer.read_with(cx, |page, _| page.is_dirty()));
}

#[gpui::test]
async fn a_rename_cannot_queue_a_save_of_later_typing(cx: &mut TestAppContext) {
    let page = open_page(cx).await;
    let project = page.project.clone();
    let buffer = page.buffer.clone();
    let (started, saved) = futures::channel::oneshot::channel();
    when_diff_is_computed(cx, move |cx| {
        let save = project.update(cx, |project, cx| project.save_buffer(buffer.clone(), cx));
        assert!(buffer.read(cx).is_being_saved());
        assert!(!buffer.read(cx).is_dirty());
        assert!(started.send(save).is_ok());
    });

    // A queued save reads the page again after the first save finishes.
    let mut typed = false;
    let _subscription = cx.update(|cx| {
        cx.subscribe(&page.buffer, move |buffer, event, cx| {
            if matches!(event, BufferEvent::Saved) && !typed {
                typed = true;
                type_in_link(&buffer, cx);
            }
        })
    });
    let result = rewrite(&page, cx).await;
    saved.await.unwrap().await.unwrap();
    cx.run_until_parked();
    assert_eq!(disk(&page), BEFORE, "rename returned {result:?}");
    assert!(result.is_err(), "{result:?}");
    assert_eq!(page.buffer.read_with(cx, |page, _| page.text()), TYPED);
    assert!(page.buffer.read_with(cx, |page, _| page.is_dirty()));
}

#[gpui::test]
async fn undo_during_a_rename_leaves_the_link_for_the_reader(cx: &mut TestAppContext) {
    let page = open_page(cx).await;
    let buffer = page.buffer.clone();
    when_diff_is_computed(cx, move |cx| {
        type_in_link(&buffer, cx);
        buffer.update(cx, |page, cx| page.undo(cx).unwrap());
        assert_eq!(buffer.read(cx).text(), BEFORE);
        assert!(!buffer.read(cx).is_dirty());
    });

    let result = rewrite(&page, cx).await;
    assert!(result.is_err(), "{result:?}");
    assert_eq!(disk(&page), BEFORE);
    assert_eq!(page.buffer.read_with(cx, |page, _| page.text()), BEFORE);
}

#[gpui::test]
async fn a_rename_skips_a_page_that_changed_files(cx: &mut TestAppContext) {
    let page = open_page(cx).await;
    let buffer = page.buffer.clone();
    when_diff_is_computed(cx, move |cx| {
        buffer.update(cx, |page, cx| {
            let mut file = project::File::from_dyn(page.file()).unwrap().clone();
            file.path = util::rel_path::rel_path("Other.md").into();
            page.file_updated(Arc::new(file), cx);
        });
    });

    let result = rewrite(&page, cx).await;
    assert_eq!(page.buffer.read_with(cx, |page, _| page.text()), BEFORE);
    assert!(result.is_err(), "{result:?}");
    assert_eq!(disk(&page), BEFORE);
}

#[gpui::test]
async fn a_rename_skips_a_new_conflict(cx: &mut TestAppContext) {
    let page = open_page(cx).await;
    let buffer = page.buffer.clone();
    when_diff_is_computed(cx, move |cx| {
        buffer.update(cx, |page, _| page.set_conflict());
    });

    let result = rewrite(&page, cx).await;
    assert_eq!(page.buffer.read_with(cx, |page, _| page.text()), BEFORE);
    assert!(result.is_err(), "{result:?}");
    assert_eq!(disk(&page), BEFORE);
    assert!(page.buffer.read_with(cx, |page, _| page.has_conflict()));
}

async fn with_a_stale_window(type_again: bool, cx: &mut TestAppContext) {
    let mut page = open_page(cx).await;
    let second = Project::test(page.fs.clone(), [path!("/notes").as_ref()], cx).await;
    let current = open_buffer(&second, &page.write.path, cx).await;
    page.fs.pause_events();
    page.write.before = "see [[Old]]\n\nmine\n".into();
    page.write.after = "see [[New]]\n\nmine\n".into();
    current.update(cx, |buffer, cx| {
        buffer.set_text(page.write.before.clone(), cx)
    });
    second
        .update(cx, |project, cx| project.save_buffer(current.clone(), cx))
        .await
        .unwrap();
    assert_eq!(disk(&page), page.write.before);
    assert_eq!(page.buffer.read_with(cx, |page, _| page.text()), BEFORE);
    assert!(!page.buffer.read_with(cx, |page, _| page.is_dirty()));
    if type_again {
        let stale = page.buffer.clone();
        when_diff_is_computed(cx, move |cx| type_in_link(&stale, cx));
    }

    let result = rewrite(&page, cx).await;
    if type_again {
        assert!(result.is_err());
        assert_eq!(page.buffer.read_with(cx, |page, _| page.text()), TYPED);
        assert!(page.buffer.read_with(cx, |page, _| page.is_dirty()));
        assert_eq!(disk(&page), page.write.before);
    } else {
        result.unwrap();
        assert_eq!(disk(&page), page.write.after);
    }
    assert_eq!(current.read_with(cx, |page, _| page.text()), disk(&page));
    assert!(!current.read_with(cx, |page, _| page.is_dirty()));
}

#[gpui::test]
async fn a_stale_window_uses_the_draft_saved_in_another_window(cx: &mut TestAppContext) {
    with_a_stale_window(false, cx).await;
}

#[gpui::test]
async fn new_typing_in_the_stale_window_stops_the_rewrite(cx: &mut TestAppContext) {
    with_a_stale_window(true, cx).await;
}

enum Sibling {
    StayOpen,
    Close,
    OpenAndClose,
}

async fn saved_during_diff(page: &OpenPage, path: &Path, window: Sibling, cx: &mut TestAppContext) {
    let second = Project::test(page.fs.clone(), [path!("/notes").as_ref()], cx).await;
    let sibling = match window {
        Sibling::OpenAndClose => None,
        _ => Some(open_buffer(&second, path, cx).await),
    };
    let kept_open = if matches!(window, Sibling::StayOpen) {
        sibling.clone()
    } else {
        None
    };
    page.fs.pause_events();
    let newer = String::from_utf8(page.fs.read_file_sync(path).unwrap())
        .unwrap()
        .replace("more", "mine");
    let text = newer.clone();
    let writer = second.clone();
    let fs = page.fs.clone();
    let saved_path = path.to_path_buf();
    cx.update(|cx| {
        cx.set_global(AtDiff(Box::new(move |cx| {
            cx.spawn(async move |cx| {
                let other = match sibling {
                    Some(buffer) => buffer,
                    None => writer
                        .update(cx, |project, cx| project.open_local_buffer(&saved_path, cx))
                        .await
                        .unwrap(),
                };
                other.update(cx, |page, cx| page.set_text(text.clone(), cx));
                writer
                    .update(cx, |project, cx| project.save_buffer(other.clone(), cx))
                    .await
                    .unwrap();
                assert_eq!(fs.read_file_sync(saved_path).unwrap(), text.as_bytes());
                assert!(!other.read_with(cx, |page, _| page.is_dirty() || page.is_being_saved()));
                drop(other);
            })
        })));
    });

    let result = rewrite(page, cx).await;
    assert_eq!(
        String::from_utf8(page.fs.read_file_sync(path).unwrap()).unwrap(),
        newer,
        "rename returned {result:?}"
    );
    if let Some(sibling) = kept_open {
        assert_eq!(sibling.read_with(cx, |page, _| page.text()), newer);
    }
    if path == page.write.path {
        assert!(result.is_err());
        assert_eq!(
            page.buffer.read_with(cx, |page, _| page.text()),
            page.write.before
        );
    } else {
        result.unwrap();
        assert_eq!(disk(page), page.write.after);
    }
}

#[gpui::test]
async fn a_note_saved_during_diff_keeps_its_new_words(cx: &mut TestAppContext) {
    let page = open_page(cx).await;
    saved_during_diff(&page, &page.write.path, Sibling::StayOpen, cx).await;
}

async fn open_board(cx: &mut TestAppContext) -> OpenPage {
    let before = r#"{"nodes":[{"type":"file","file":"Old.md"},{"type":"text","text":"more"}]}"#;
    open_file(
        "Board.canvas",
        before,
        &before.replace("Old.md", "New.md"),
        cx,
    )
    .await
}

#[gpui::test]
async fn a_board_saved_during_diff_keeps_its_new_words(cx: &mut TestAppContext) {
    let page = open_board(cx).await;
    saved_during_diff(&page, &page.write.path, Sibling::StayOpen, cx).await;
}

#[gpui::test]
async fn another_note_saved_during_diff_does_not_stop_a_rename(cx: &mut TestAppContext) {
    let page = open_page(cx).await;
    saved_during_diff(
        &page,
        Path::new(path!("/notes/Other.md")),
        Sibling::StayOpen,
        cx,
    )
    .await;
}

#[gpui::test]
async fn a_note_saved_then_closed_keeps_its_new_words(cx: &mut TestAppContext) {
    let page = open_page(cx).await;
    saved_during_diff(&page, &page.write.path, Sibling::Close, cx).await;
}

#[gpui::test]
async fn a_board_saved_then_closed_keeps_its_new_words(cx: &mut TestAppContext) {
    let page = open_board(cx).await;
    saved_during_diff(&page, &page.write.path, Sibling::Close, cx).await;
}

#[gpui::test]
async fn a_board_opened_saved_then_closed_during_diff_keeps_its_new_words(cx: &mut TestAppContext) {
    let page = open_board(cx).await;
    saved_during_diff(&page, &page.write.path, Sibling::OpenAndClose, cx).await;
}
