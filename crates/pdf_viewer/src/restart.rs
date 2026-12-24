//! A PDF comes back when Suzuri starts again: on its side of the split, at the page and the zoom it
//! was read at. It is kept with its tab, in Suzuri's own database.

use std::path::PathBuf;

use anyhow::{Context as _, Result};
use db::{
    query,
    sqlez::{domain::Domain, thread_safe_connection::ThreadSafeConnection},
    sqlez_macros::sql,
};
use gpui::{App, AppContext as _, Context, Entity, Task, WeakEntity, Window};
use project::{Project, ProjectItem as _, ProjectPath};
use workspace::{
    ItemId, SerializableItem, Workspace, WorkspaceDb, WorkspaceId, delete_unloaded_items,
};

use super::{MAX_ZOOM, MIN_ZOOM, PdfItem, PdfViewEvent, PdfViewer};

/// Where a document is being read. It does not depend on the width of the pane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PdfPlace {
    /// Counted from 0.
    page: usize,
    /// What is at the top of the view, in PDF points below the top of the page.
    top: f32,
    zoom: f32,
}

impl PdfViewer {
    /// Has the place saved when it is another one than in the last frame.
    pub(crate) fn note_place(&mut self, cx: &mut Context<Self>) {
        if self.metadata.is_none() || self.requested_page.is_some() {
            return;
        }
        let place = self.place();
        if self
            .place_in_last_frame
            .replace(place)
            .is_some_and(|before| before != place)
        {
            cx.emit(PdfViewEvent::PlaceChanged);
        }
    }

    fn place(&self) -> PdfPlace {
        let (page, top) = self
            .requested_page
            .or_else(|| {
                (self.laid_out_viewport_width > 0.0)
                    .then(|| Self::page_fit_width(self.laid_out_viewport_width))
                    .and_then(|fit_width| self.reading_position(fit_width))
            })
            .unwrap_or_default();
        PdfPlace {
            page,
            top,
            zoom: self.zoom_level,
        }
    }

    fn show_place(&mut self, place: PdfPlace) {
        self.zoom_level = place.zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        self.requested_page = Some((place.page, place.top));
    }
}

impl SerializableItem for PdfViewer {
    fn serialized_item_kind() -> &'static str {
        "PdfViewer"
    }

    fn cleanup(
        workspace_id: WorkspaceId,
        alive_items: Vec<ItemId>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<()>> {
        let db = SuzuriPdfViewersDb::global(cx);
        delete_unloaded_items(alive_items, workspace_id, "suzuri_pdf_viewers", &db, cx)
    }

    fn deserialize(
        project: Entity<Project>,
        _workspace: WeakEntity<Workspace>,
        workspace_id: WorkspaceId,
        item_id: ItemId,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Entity<Self>>> {
        let db = SuzuriPdfViewersDb::global(cx);
        window.spawn(cx, async move |cx| {
            let (path, page, top, zoom) = db
                .viewer(item_id, workspace_id)?
                .context("this PDF was not saved")?;
            let (worktree, path) = project
                .update(cx, |project, cx| {
                    project.find_or_create_worktree(path, false, cx)
                })
                .await?;
            let item = cx
                .update(|_, cx| {
                    let path = ProjectPath {
                        worktree_id: worktree.read(cx).id(),
                        path,
                    };
                    PdfItem::try_open(&project, &path, cx)
                })?
                .context("not a PDF")?
                .await?;
            cx.update(|window, cx| {
                cx.new(|cx| {
                    let mut viewer = Self::new(item, project, window, cx);
                    viewer.show_place(PdfPlace { page, top, zoom });
                    viewer
                })
            })
        })
    }

    fn serialize(
        &mut self,
        workspace: &mut Workspace,
        item_id: ItemId,
        _closing: bool,
        cx: &mut Context<Self>,
    ) -> Option<Task<Result<()>>> {
        let workspace_id = workspace.database_id()?;
        let path = self.pdf_item.read(cx).abs_path().to_path_buf();
        let PdfPlace { page, top, zoom } = self.place();
        let db = SuzuriPdfViewersDb::global(cx);
        Some(cx.background_spawn(async move {
            db.save_viewer(item_id, workspace_id, path, page, top, zoom)
                .await
        }))
    }

    fn should_serialize(&self, event: &Self::Event) -> bool {
        matches!(event, PdfViewEvent::PlaceChanged)
    }
}

struct SuzuriPdfViewersDb(ThreadSafeConnection);

impl Domain for SuzuriPdfViewersDb {
    const NAME: &str = stringify!(SuzuriPdfViewersDb);
    const MIGRATIONS: &[&str] = &[sql!(
        CREATE TABLE IF NOT EXISTS suzuri_pdf_viewers(
            item_id INTEGER NOT NULL,
            workspace_id INTEGER NOT NULL,
            abs_path BLOB NOT NULL,
            page INTEGER NOT NULL,
            top REAL NOT NULL,
            zoom REAL NOT NULL,
            PRIMARY KEY(item_id, workspace_id),
            FOREIGN KEY(workspace_id) REFERENCES workspaces(workspace_id)
            ON DELETE CASCADE
        ) STRICT;
    )];
}

db::static_connection!(SuzuriPdfViewersDb, [WorkspaceDb]);

impl SuzuriPdfViewersDb {
    query! {
        async fn save_viewer(
            item_id: ItemId,
            workspace_id: WorkspaceId,
            abs_path: PathBuf,
            page: usize,
            top: f32,
            zoom: f32
        ) -> Result<()> {
            INSERT OR REPLACE INTO suzuri_pdf_viewers(
                item_id, workspace_id, abs_path, page, top, zoom
            )
            VALUES (?, ?, ?, ?, ?, ?)
        }
    }

    query! {
        fn viewer(
            item_id: ItemId,
            workspace_id: WorkspaceId
        ) -> Result<Option<(PathBuf, usize, f32, f32)>> {
            SELECT abs_path, page, top, zoom
            FROM suzuri_pdf_viewers
            WHERE item_id = ? AND workspace_id = ?
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{path::Path, sync::Arc};

    use editor::Editor;
    use gpui::{TestAppContext, VisualTestContext, px};
    use serde_json::json;
    use workspace::{AppState, MultiWorkspace, OpenOptions, SplitDirection, open_paths};

    use super::*;
    use crate::navigation_tests::blank_pdf;

    async fn start(
        folder: &Path,
        app_state: &Arc<AppState>,
        cx: &mut TestAppContext,
    ) -> (Entity<Workspace>, VisualTestContext) {
        cx.update(|cx| {
            open_paths(
                &[folder.to_path_buf()],
                app_state.clone(),
                OpenOptions::default(),
                cx,
            )
        })
        .await
        .expect("the folder opens");
        cx.run_until_parked();
        let window = cx.update(|cx| {
            cx.windows()[0]
                .downcast::<MultiWorkspace>()
                .expect("a window with a workspace")
        });
        let workspace = window
            .read_with(cx, |window, _| window.workspace().clone())
            .expect("the window is open");
        (workspace, VisualTestContext::from_window(window.into(), cx))
    }

    async fn quit(workspace: Entity<Workspace>, cx: &mut VisualTestContext) {
        workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.flush_serialization(window, cx)
            })
            .await;
        drop(workspace);
        cx.update(|window, _| window.remove_window());
        cx.run_until_parked();
    }

    async fn open(workspace: &Entity<Workspace>, path: PathBuf, cx: &mut VisualTestContext) {
        workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.open_abs_path(path, Default::default(), window, cx)
            })
            .await
            .expect("the file opens");
        cx.run_until_parked();
    }

    fn pdfs(workspace: &Entity<Workspace>, cx: &VisualTestContext) -> Vec<Entity<PdfViewer>> {
        workspace.read_with(cx, |workspace, cx| {
            workspace.items_of_type::<PdfViewer>(cx).collect()
        })
    }

    #[gpui::test]
    async fn a_pdf_beside_a_note_comes_back_at_its_page(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let app_state = cx.update(|cx| {
            let app_state = AppState::test(cx);
            cx.set_global(db::AppDatabase::test_new());
            editor::init(cx);
            crate::init(cx);
            app_state
        });
        // The bytes of a PDF are read from the disk itself.
        let directory = tempfile::tempdir().expect("a temp dir");
        let folder = std::fs::canonicalize(directory.path()).expect("the temp dir is there");
        let pdf = blank_pdf(10);
        std::fs::write(folder.join("Course.pdf"), &pdf).expect("the PDF is written");
        app_state
            .fs
            .as_fake()
            .insert_tree(&folder, json!({ "Note.md": "Words.\n", "Course.pdf": pdf }))
            .await;

        let (workspace, mut window) = start(&folder, &app_state, cx).await;
        open(&workspace, folder.join("Note.md"), &mut window).await;
        workspace.update_in(&mut window, |workspace, window, cx| {
            let pane = workspace.active_pane().clone();
            workspace.split_pane(pane, SplitDirection::Right, window, cx);
        });
        open(&workspace, folder.join("Course.pdf"), &mut window).await;
        let viewer = pdfs(&workspace, &window).pop().expect("the PDF is open");
        viewer.update(&mut window, |viewer, cx| {
            viewer.zoom_level = 1.5;
            viewer.show_page(6, cx);
        });
        window.run_until_parked();
        viewer.update(&mut window, |viewer, cx| viewer.scroll_by(120.0, cx));
        window.run_until_parked();
        let place = viewer.read_with(&window, |viewer, _| viewer.place());
        assert_eq!((place.page, place.zoom), (6, 1.5));
        assert!(place.top > 10.0, "{place:?}");
        drop(viewer);

        let mut running = (workspace, window);
        for start_number in 1..=3 {
            quit(running.0, &mut running.1).await;
            // Nobody touches the PDF.
            running = start(&folder, &app_state, cx).await;
            let (workspace, window) = &running;
            let viewer = pdfs(workspace, window).pop().expect("the PDF is back");
            let restored = viewer.read_with(window, |viewer, _| {
                assert!(viewer.requested_page.is_none(), "it is drawn");
                assert!(viewer.scroll_handle.offset().y < px(0.0));
                viewer.place()
            });
            assert_eq!(
                (restored.page, restored.zoom),
                (6, 1.5),
                "restart {start_number}"
            );
            assert!(
                (restored.top - place.top).abs() < 0.5,
                "restart {start_number}: {restored:?} instead of {place:?}"
            );
            workspace.read_with(window, |workspace, cx| {
                let panes = workspace.panes();
                assert_eq!(panes.len(), 2, "each on its side");
                let shown = |index: usize| panes[index].read(cx).active_item();
                assert!(shown(0).is_some_and(|item| item.downcast::<Editor>().is_some()));
                assert!(shown(1).is_some_and(|item| item.downcast::<PdfViewer>().is_some()));
            });
        }
    }
}
