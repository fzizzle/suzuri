//! Which workspaces were being read, so that their window reads again after a start.
//!
//! A window has another id at every start, so it is the number of its workspaces that is written
//! down. Nothing but the view is kept here: the place comes back by itself, an exam does not.

use collections::HashSet;
use db::{
    AppDatabase, query,
    sqlez::{domain::Domain, thread_safe_connection::ThreadSafeConnection},
    sqlez_macros::sql,
};
use gpui::{App, AppContext as _, Global, Task, Window, WindowId};
use util::ResultExt as _;
use workspace::{MultiWorkspace, Workspace, WorkspaceDb, WorkspaceId};

use super::{ReadingWindows, is_window_reading};

/// A domain of its own, because a migration appended to one of Zed's would collide with Zed's next
/// one. A row goes with its workspace, whose number is given out again.
struct ReadingViewsDb(ThreadSafeConnection);

impl Domain for ReadingViewsDb {
    const NAME: &str = "SuzuriReadingViewsDb";
    const MIGRATIONS: &[&str] = &[sql!(
        CREATE TABLE IF NOT EXISTS suzuri_reading_views(
            workspace_id INTEGER PRIMARY KEY NOT NULL,
            FOREIGN KEY(workspace_id) REFERENCES workspaces(workspace_id)
            ON DELETE CASCADE
        ) STRICT;
    )];
}

db::static_connection!(ReadingViewsDb, [WorkspaceDb]);

impl ReadingViewsDb {
    /// `None` in a test that has no database.
    fn try_global(cx: &App) -> Option<Self> {
        cx.has_global::<AppDatabase>().then(|| Self::global(cx))
    }

    query! {
        fn kept(workspace_id: WorkspaceId) -> Result<Option<WorkspaceId>> {
            SELECT workspace_id FROM suzuri_reading_views WHERE workspace_id = ?
        }
    }

    query! {
        async fn keep(workspace_id: WorkspaceId) -> Result<()> {
            INSERT OR IGNORE INTO suzuri_reading_views(workspace_id) VALUES (?)
        }
    }

    query! {
        async fn forget(workspace_id: WorkspaceId) -> Result<()> {
            DELETE FROM suzuri_reading_views WHERE workspace_id = ?
        }
    }
}

#[derive(Default)]
struct KeptViews {
    /// The windows that have had their first workspace. From then on the window has the say.
    asked: HashSet<WindowId>,
    /// What is still being written. The next write waits for it, so that an older one cannot
    /// overtake a newer one.
    writing: Option<Task<()>>,
}

impl Global for KeptViews {}

pub(super) fn init(cx: &mut App) {
    // Before the workspace has opened its notes, so that they are pages from the start.
    cx.observe_new::<Workspace>(|workspace, window, cx| {
        let Some(window) = window else {
            return;
        };
        let window = window.window_handle().window_id();
        let is_first = cx.default_global::<KeptViews>().asked.insert(window);
        let Some(id) = workspace.database_id() else {
            return;
        };
        if !is_first {
            write(vec![id], is_window_reading(window, cx), cx);
            return;
        }
        let Some(db) = ReadingViewsDb::try_global(cx) else {
            return;
        };
        if db.kept(id).log_err().flatten().is_some() {
            cx.default_global::<ReadingWindows>().0.insert(window);
        }
    })
    .detach();
}

/// Writes down how `window` shows its notes now.
pub(super) fn keep(window: &Window, cx: &mut App) {
    let Some(window) = window.window_handle().downcast::<MultiWorkspace>() else {
        return;
    };
    // Some callers are inside an update of the workspace, which cannot be read until that is over.
    cx.defer(move |cx| {
        let Ok(multi_workspace) = window.read(cx) else {
            return;
        };
        let ids = multi_workspace
            .workspaces()
            .filter_map(|workspace| workspace.read(cx).database_id())
            .collect();
        write(ids, is_window_reading(window.window_id(), cx), cx);
    });
}

fn write(ids: Vec<WorkspaceId>, reading: bool, cx: &mut App) {
    let Some(db) = ReadingViewsDb::try_global(cx) else {
        return;
    };
    let before = cx.default_global::<KeptViews>().writing.take();
    let writing = cx.background_spawn(async move {
        if let Some(before) = before {
            before.await;
        }
        for id in ids {
            let written = if reading {
                db.keep(id).await
            } else {
                db.forget(id).await
            };
            written.log_err();
        }
    });
    cx.default_global::<KeptViews>().writing = Some(writing);
}
