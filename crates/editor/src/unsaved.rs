//! Unsaved text is in the database, in the row of its tab. It must never be taken out of there
//! while it is nowhere else.
//!
//! A tab can fail to open again at the start of the program, as when its file cannot be read. And
//! the row of a tab goes without the tab having been opened: when its window is left out of a start,
//! or when another window with the same folders takes the place of its window in the database. A
//! trigger of the database puts the text of every such row aside, and [`rescue`] sees to it that it
//! is kept, or comes back in a tab, before it is forgotten.

use crate::{
    Editor, EditorEvent,
    persistence::{EditorDb, SerializedEditor},
};
use anyhow::{Context as _, Result};
use collections::HashMap;
use db::{
    query,
    sqlez::{domain::Domain, thread_safe_connection::ThreadSafeConnection},
};
use gpui::{App, AppContext as _, AsyncApp, Context, Entity, EntityId, Global, Task, WindowHandle};
use language::{Buffer, LineEnding};
use project::Project;
use settings::Settings as _;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
use suzuri_kept::{KeptVersions, Why};
use util::ResultExt as _;
use workspace::{ItemId, MultiWorkspace, Workspace, WorkspaceDb, WorkspaceId};

pub(crate) struct UnsavedDb(ThreadSafeConnection);

impl Domain for UnsavedDb {
    const NAME: &str = stringify!(UnsavedDb);

    // The row of a tab is not missed while another row has the same text of the same file.
    const MIGRATIONS: &[&str] = &[
        "CREATE TABLE suzuri_unsaved(
            id INTEGER PRIMARY KEY,
            path TEXT,
            contents TEXT NOT NULL,
            language TEXT
        ) STRICT;",
        "CREATE TRIGGER suzuri_unsaved_outlives_its_tab AFTER DELETE ON editors
        WHEN OLD.contents IS NOT NULL AND NOT EXISTS (
            SELECT 1 FROM editors
            WHERE contents = OLD.contents
                AND COALESCE(buffer_path, CAST(path AS TEXT))
                    IS COALESCE(OLD.buffer_path, CAST(OLD.path AS TEXT))
                AND (item_id != OLD.item_id OR workspace_id != OLD.workspace_id)
        )
        BEGIN
            INSERT INTO suzuri_unsaved(path, contents, language)
            VALUES (
                COALESCE(OLD.buffer_path, CAST(OLD.path AS TEXT)),
                OLD.contents,
                OLD.language
            );
        END;",
        "DROP TRIGGER suzuri_unsaved_outlives_its_tab;
        CREATE TRIGGER suzuri_unsaved_outlives_its_tab AFTER DELETE ON editors
        WHEN OLD.contents IS NOT NULL AND NOT EXISTS (
            SELECT 1 FROM editors WHERE contents = OLD.contents
                AND CAST(COALESCE(file_read, buffer_path, path) AS TEXT)
                    IS CAST(COALESCE(OLD.file_read, OLD.buffer_path, OLD.path) AS TEXT)
        )
        BEGIN
            INSERT INTO suzuri_unsaved(path, contents, language)
            VALUES (CAST(COALESCE(OLD.file_read, OLD.buffer_path, OLD.path) AS TEXT),
                OLD.contents, OLD.language);
        END;",
    ];
}

db::static_connection!(UnsavedDb, [WorkspaceDb, EditorDb]);

impl UnsavedDb {
    query! {
        fn put_aside_rows() -> Result<Vec<(i64, Option<String>, String)>> {
            SELECT id, path, contents FROM suzuri_unsaved ORDER BY id
        }
    }

    query! {
        async fn forget(id: i64) -> Result<()> {
            DELETE FROM suzuri_unsaved WHERE id = ?
        }
    }

    query! {
        fn tabs_with(contents: String, path: Option<String>) -> Result<Option<i64>> {
            SELECT COUNT(*) FROM editors
            WHERE contents = ?1 AND CAST(COALESCE(file_read, buffer_path, path) AS TEXT) IS ?2
        }
    }

    query! {
        async fn copy_aside(item_id: ItemId, workspace_id: WorkspaceId) -> Result<()> {
            INSERT INTO suzuri_unsaved(path, contents, language)
            SELECT CAST(COALESCE(file_read, buffer_path, path) AS TEXT), contents, language FROM editors
            WHERE item_id = ?1 AND workspace_id = ?2 AND contents IS NOT NULL
        }
    }

    query! {
        async fn forget_these_contents(
            item_id: ItemId,
            workspace_id: WorkspaceId,
            contents: String
        ) -> Result<()> {
            UPDATE editors SET contents = NULL
            WHERE item_id = ?1 AND workspace_id = ?2 AND contents = ?3
        }
    }

    query! {
        async fn forget_contents(item_id: ItemId, workspace_id: WorkspaceId) -> Result<()> {
            UPDATE editors SET contents = NULL WHERE item_id = ?1 AND workspace_id = ?2
        }
    }
}

/// How often each editor has been saved, or has had nothing unsaved for another reason.
#[derive(Default)]
struct Saves(HashMap<EntityId, Arc<AtomicUsize>>);

impl Global for Saves {}

/// The row of a tab is written a moment after the typing. A note can be saved and closed before
/// that, and the older text in the row would then pass for text that was never saved. So the row
/// forgets its text as soon as the editor has nothing unsaved.
pub(crate) fn watch(cx: &mut Context<Editor>) {
    cx.subscribe_self(|editor, event: &EditorEvent, cx| {
        if matches!(event, EditorEvent::Saved | EditorEvent::DirtyChanged) {
            forget_if_clean(editor, cx);
        }
    })
    .detach();
}

fn forget_if_clean(editor: &Editor, cx: &mut Context<Editor>) {
    let Some(buffer) = editor.buffer().read(cx).as_singleton() else {
        return;
    };
    // A save that failed leaves it dirty.
    if buffer.read(cx).is_dirty() {
        return;
    }
    let item_id = cx.entity_id();
    saves_of(item_id, cx).fetch_add(1, Ordering::SeqCst);
    let Some(workspace_id) = editor.workspace.as_ref().and_then(|(_, id)| *id) else {
        return;
    };
    // `write` puts it in line for the database at once, before anything that is typed from now
    // on. Nobody waits for it, so it tells of its own failure.
    let database = UnsavedDb::global(cx);
    drop(database.write(move |connection| {
        connection
            .exec_bound::<(ItemId, WorkspaceId)>(
                "UPDATE editors SET contents = NULL WHERE item_id = ?1 AND workspace_id = ?2",
            )
            .and_then(|mut forget| forget((item_id.as_u64(), workspace_id)))
            .log_err();
    }));
}

fn saves_of(editor: EntityId, cx: &mut App) -> Arc<AtomicUsize> {
    cx.default_global::<Saves>()
        .0
        .entry(editor)
        .or_default()
        .clone()
}

/// A text of a tab that is on its way to the database. It may arrive after the save that made it
/// stale.
pub(crate) struct Writing {
    saves: Arc<AtomicUsize>,
    before: usize,
}

impl Writing {
    pub(crate) fn begin(editor: EntityId, cx: &mut App) -> Self {
        let saves = saves_of(editor, cx);
        let before = saves.load(Ordering::SeqCst);
        Self { saves, before }
    }

    /// Called when `contents` are in the row.
    pub(crate) async fn end(
        self,
        db: UnsavedDb,
        item_id: ItemId,
        workspace_id: WorkspaceId,
        contents: Option<String>,
    ) -> Result<()> {
        if let Some(contents) = contents
            && self.saves.load(Ordering::SeqCst) != self.before
        {
            db.forget_these_contents(item_id, workspace_id, contents)
                .await?;
        }
        Ok(())
    }
}

/// With `restore_unsaved_buffers` off the text of a tab does not come back on its page.
pub(crate) fn put_aside(item_id: ItemId, workspace_id: WorkspaceId, cx: &App) {
    let (db, editors) = (UnsavedDb::global(cx), UnsavedDb::global(cx));
    db::write_and_log(cx, move || async move {
        db.copy_aside(item_id, workspace_id).await?;
        // Or it would be put aside a second time when the row goes.
        editors.forget_contents(item_id, workspace_id).await
    });
}

/// A tab that came back with unsaved text is written down as it is now known, before the rows of
/// the tabs from before are cleaned away.
pub(crate) fn written_down_again(
    editor: Task<Result<Entity<Editor>>>,
    row: SerializedEditor,
    workspace_id: WorkspaceId,
    cx: &App,
) -> Task<Result<Entity<Editor>>> {
    if row.contents.is_none() {
        return editor;
    }
    cx.spawn(async move |cx| {
        let editor = editor.await?;
        let item_id = editor.entity_id().as_u64();
        let db = cx.update(|cx| EditorDb::global(cx));
        // A row under this number may be that of a tab that has not come back yet.
        if let Ok(None) = db.get_serialized_editor(item_id, workspace_id) {
            let written = db.save_serialized_editor(item_id, workspace_id, row).await;
            if let Err(error) = written {
                log::error!("could not write down a restored tab: {error:#}");
            }
        }
        Ok(editor)
    })
}

/// What is written down beside a draft: the digest of the text its file had, or nothing for it while
/// two versions are apart, and that of the draft. An older version of the program does not know the
/// column, and leaves it as it is when it writes another draft into the row.
pub(crate) fn note_base(base: Option<&str>, draft: &str) -> String {
    let base = base.map(suzuri_kept::base_digest).unwrap_or_default();
    format!("{base}/{}", suzuri_kept::base_digest(draft))
}

/// None if nothing is known of it.
pub(crate) fn has_base(noted: Option<&str>, draft: &str, file: &str) -> Option<bool> {
    let (base, of_draft) = noted?.split_once('/')?;
    (of_draft == suzuri_kept::base_digest(draft)).then(|| base == suzuri_kept::base_digest(file))
}

/// The tabs whose unsaved text the student did not want, and the version of the text then.
#[derive(Default)]
struct GivenUp(HashMap<EntityId, clock::Global>);

impl Global for GivenUp {}

pub(crate) fn give_up(
    editor: EntityId,
    buffer: &Entity<Buffer>,
    workspace_id: Option<WorkspaceId>,
    cx: &mut App,
) {
    let version = buffer.read(cx).version();
    cx.default_global::<GivenUp>().0.insert(editor, version);
    if let Some(workspace_id) = workspace_id {
        let db = UnsavedDb::global(cx);
        db::write_and_log(cx, move || async move {
            db.forget_contents(editor.as_u64(), workspace_id).await
        });
    }
}

/// Not once something was typed there again.
pub(crate) fn is_given_up(editor: EntityId, buffer: &Entity<Buffer>, cx: &App) -> bool {
    cx.try_global::<GivenUp>().is_some_and(|given_up| {
        let version = buffer.read(cx).version();
        given_up.0.get(&editor) == Some(&version)
    })
}

struct Rescuing;

impl Global for Rescuing {}

/// Looks at the text that was put aside. It is forgotten once it is in another tab, in its file or
/// in a kept version, and stays for the next time if it cannot be.
pub(crate) fn rescue(cx: &mut App) {
    if cx.has_global::<Rescuing>() {
        return;
    }
    let rows = match UnsavedDb::global(cx).put_aside_rows() {
        Ok(rows) if rows.is_empty() => return,
        Ok(rows) => rows,
        Err(error) => {
            log::error!("could not look for unsaved text: {error:#}");
            return;
        }
    };
    cx.set_global(Rescuing);
    cx.spawn(async move |cx| {
        for (id, path, contents) in rows {
            if let Err(error) = rescue_one(id, path, contents, cx).await {
                log::error!("what was unsaved stays in the database: {error:#}");
            }
        }
        cx.update(|cx| cx.remove_global::<Rescuing>());
    })
    .detach();
}

async fn rescue_one(
    id: i64,
    path: Option<String>,
    contents: String,
    cx: &mut AsyncApp,
) -> Result<()> {
    let db = cx.update(|cx| UnsavedDb::global(cx));
    if db.tabs_with(contents.clone(), path.clone())?.unwrap_or(0) > 0 {
        return db.forget(id).await;
    }
    // A page that shows it has no row of its own yet. It is looked at again later.
    let on_a_page = cx.update(|cx| is_on_a_page(path.as_deref().map(Path::new), &contents, cx));
    let Some(path) = path.map(PathBuf::from) else {
        if contents.is_empty() {
            return db.forget(id).await;
        }
        if !on_a_page && cx.update(|cx| restores_unsaved(cx)) {
            open_again(contents, cx).await?;
            db.forget(id).await?;
        }
        return Ok(());
    };
    let (store, fs) = cx
        .update(|cx| KeptVersions::store(cx))
        .context("nothing can be kept")?;
    let in_file = fs.load(&path).await.ok().map(|mut text| {
        LineEnding::normalize(&mut text);
        text
    });
    if in_file.as_deref() == Some(contents.as_str()) {
        return db.forget(id).await;
    }
    if on_a_page {
        return Ok(());
    }
    let keep = cx.background_spawn(async move {
        let keep = store.keep(
            fs.as_ref(),
            &path,
            contents.as_bytes(),
            None,
            Why::NotOpened,
        );
        keep.await
    });
    let kept = keep.await?;
    cx.update(|cx| KeptVersions::tell(kept, cx));
    db.forget(id).await
}

fn restores_unsaved(cx: &App) -> bool {
    project::project_settings::ProjectSettings::get_global(cx)
        .session
        .restore_unsaved_buffers
}

fn windows(cx: &App) -> impl Iterator<Item = WindowHandle<MultiWorkspace>> {
    let windows = cx.windows().into_iter();
    windows.filter_map(|window| window.downcast::<MultiWorkspace>())
}

fn is_on_a_page(path: Option<&Path>, contents: &str, cx: &App) -> bool {
    windows(cx).any(|window| {
        let Ok(window) = window.read(cx) else {
            return false;
        };
        window.workspaces().any(|workspace| {
            let mut editors = workspace.read(cx).items_of_type::<Editor>(cx);
            editors.any(|editor| {
                let editor = editor.read(cx);
                let Some(buffer) = editor.buffer().read(cx).as_singleton() else {
                    return false;
                };
                let buffer = buffer.read(cx);
                buffer.file_read(cx).as_deref() == path && buffer.text() == contents
            })
        })
    })
}

/// A page without a file comes back in a tab of the window that is in front.
async fn open_again(contents: String, cx: &mut AsyncApp) -> Result<()> {
    let (window, workspace, project) = cx.update(|cx| {
        let active = cx.active_window().and_then(|window| window.downcast());
        let window: WindowHandle<MultiWorkspace> = active
            .or_else(|| windows(cx).next())
            .context("no window for it yet")?;
        let workspace: Entity<Workspace> = window.read(cx)?.workspace().clone();
        let project: Entity<Project> = workspace.read(cx).project().clone();
        anyhow::Ok((window, workspace, project))
    })?;
    let buffer = project
        .update(cx, |project, cx| project.create_buffer(None, true, cx))
        .await?;
    buffer.update(cx, |buffer, cx| {
        buffer.set_content_language_detection_enabled(true);
        buffer.set_text(contents.clone(), cx);
    });
    let (item_id, workspace_id) = window.update(cx, |_, window, cx| {
        let editor = cx.new(|cx| Editor::for_buffer(buffer, Some(project), window, cx));
        let item_id = editor.entity_id().as_u64();
        workspace.update(cx, |workspace, cx| {
            workspace.add_item_to_active_pane(Box::new(editor), None, false, window, cx);
            (item_id, workspace.database_id())
        })
    })?;
    let workspace_id = workspace_id.context("the window is not written down")?;
    let row = SerializedEditor {
        contents: Some(contents),
        ..Default::default()
    };
    let db = cx.update(|cx| EditorDb::global(cx));
    db.save_serialized_editor(item_id, workspace_id, row).await
}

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
                    Ok(kept) => {
                        // The row has nothing left that is nowhere else.
                        let db = UnsavedDb::global(cx);
                        db::write_and_log(cx, move || async move {
                            db.forget_contents(item.1, item.0).await
                        });
                        KeptVersions::tell(kept, cx)
                    }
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
