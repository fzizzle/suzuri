//! A tab with something unsaved in it can fail to open again at the start of the program, as when its
//! file cannot be read. Its text is in the database until the tabs that did not come back are cleaned
//! away, so it is kept before that.

use crate::Editor;
use anyhow::Result;
use gpui::{App, AppContext as _, Entity, Global, Task};
use std::path::{Path, PathBuf};
use suzuri_kept::{KeptVersions, Why};
use workspace::{ItemId, WorkspaceId};

pub(crate) struct Unsaved {
    path: PathBuf,
    text: Option<String>,
    item: (WorkspaceId, ItemId),
}

/// The tabs whose text could not be kept. It stays in the database.
#[derive(Default)]
struct NotKept(Vec<(WorkspaceId, ItemId)>);

impl Global for NotKept {}

pub(crate) fn with_not_kept(
    mut items: Vec<ItemId>,
    workspace_id: WorkspaceId,
    cx: &App,
) -> Vec<ItemId> {
    if let Some(NotKept(not_kept)) = cx.try_global() {
        let not_kept = not_kept.iter().filter(|(of, _)| *of == workspace_id);
        items.extend(not_kept.map(|(_, item)| *item));
    }
    items
}

impl Unsaved {
    pub(crate) fn new(
        path: &Path,
        text: Option<&str>,
        item_id: ItemId,
        workspace_id: WorkspaceId,
    ) -> Self {
        Self {
            path: path.to_path_buf(),
            text: text.map(str::to_string),
            item: (workspace_id, item_id),
        }
    }

    pub(crate) fn keep_unless_opened(
        self,
        editor: Task<Result<Entity<Editor>>>,
        cx: &App,
    ) -> Task<Result<Entity<Editor>>> {
        let Some((text, (store, fs))) = self.text.zip(KeptVersions::store(cx)) else {
            return editor;
        };
        let (path, item) = (self.path, self.item);
        cx.spawn(async move |cx| {
            let editor = editor.await;
            if editor.is_err() {
                let keep = cx.background_spawn(async move {
                    let keep =
                        store.keep(fs.as_ref(), &path, text.as_bytes(), None, Why::NotOpened);
                    keep.await
                });
                let kept = keep.await;
                cx.update(|cx| match kept {
                    Ok(kept) => KeptVersions::tell(kept, cx),
                    Err(error) => {
                        log::error!("what was unsaved stays in the database: {error:#}");
                        cx.default_global::<NotKept>().0.push(item);
                    }
                });
            }
            editor
        })
    }
}
