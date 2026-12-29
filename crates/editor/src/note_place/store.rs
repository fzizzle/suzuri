//! The places in Suzuri's own database.

use std::{future::Future, sync::Arc};

use anyhow::Result;
use collections::HashMap;
use db::{
    AppDatabase, query,
    sqlez::{domain::Domain, thread_safe_connection::ThreadSafeConnection},
    sqlez_macros::sql,
};
use gpui::{App, AppContext as _, Global, Task};
use parking_lot::Mutex;
use util::ResultExt as _;
use workspace::{ItemId, WorkspaceDb, WorkspaceId};

use super::{NotePlace, PageMarks};

/// The `DELETE` in `save_place_of_note` spells the same number.
#[cfg(test)]
pub(super) const MOST_NOTES: usize = 1000;

/// A domain of its own, because a migration appended to `EditorDb` would collide with Zed's next
/// one.
pub(super) struct SuzuriNotePlacesDb(ThreadSafeConnection);

impl Domain for SuzuriNotePlacesDb {
    const NAME: &str = stringify!(SuzuriNotePlacesDb);
    // The sequence tells the notes used last, and is unique for the sake of its index.
    const MIGRATIONS: &[&str] = &[
        sql!(
            CREATE TABLE IF NOT EXISTS suzuri_note_places(
                abs_path TEXT PRIMARY KEY NOT NULL,
                place TEXT NOT NULL,
                sequence INTEGER NOT NULL UNIQUE
            ) STRICT;
            CREATE TABLE IF NOT EXISTS suzuri_tab_places(
                item_id INTEGER NOT NULL,
                workspace_id INTEGER NOT NULL,
                place TEXT NOT NULL,
                PRIMARY KEY(item_id, workspace_id),
                FOREIGN KEY(workspace_id) REFERENCES workspaces(workspace_id)
                ON DELETE CASCADE
            ) STRICT;
        ),
        // Only added to: the old app can still open and write the tables. A tab remembers the
        // file that supplied it, and a path that led to one file remembers which one.
        sql!(
            ALTER TABLE suzuri_tab_places ADD COLUMN target TEXT NOT NULL DEFAULT '-';
            CREATE TABLE IF NOT EXISTS suzuri_note_place_links(
                opened_by TEXT PRIMARY KEY NOT NULL,
                target TEXT NOT NULL
            ) STRICT;
        ),
    ];
}

db::static_connection!(SuzuriNotePlacesDb, [WorkspaceDb]);

impl SuzuriNotePlacesDb {
    /// `None` in a test that has no database.
    pub(super) fn try_global(cx: &App) -> Option<Self> {
        cx.has_global::<AppDatabase>().then(|| Self::global(cx))
    }

    query! {
        pub(super) async fn save_place_of_note(abs_path: String, place: String) -> Result<()> {
            INSERT INTO suzuri_note_places(abs_path, place, sequence)
            VALUES ((?), (?), (SELECT (IFNULL(MAX(sequence), 0) + 1) FROM suzuri_note_places))
            ON CONFLICT(abs_path) DO UPDATE SET
                place = excluded.place,
                sequence = excluded.sequence;
            DELETE FROM suzuri_note_places
            WHERE abs_path NOT IN (
                SELECT abs_path FROM suzuri_note_places ORDER BY sequence DESC LIMIT 1000
            );
        }
    }

    query! {
        pub(super) fn place_of_note(abs_path: String) -> Result<Option<String>> {
            SELECT place FROM suzuri_note_places WHERE abs_path = (?)
        }
    }

    query! {
        async fn save_place_of_tab(
            item_id: ItemId,
            workspace_id: WorkspaceId,
            place: String,
            target: String
        ) -> Result<()> {
            INSERT OR REPLACE INTO suzuri_tab_places(item_id, workspace_id, place, target)
            VALUES (?, ?, ?, ?)
        }
    }

    query! {
        pub(super) fn place_of_tab(
            item_id: ItemId,
            workspace_id: WorkspaceId
        ) -> Result<Option<(String, String)>> {
            SELECT place, target FROM suzuri_tab_places WHERE item_id = ? AND workspace_id = ?
        }
    }

    query! {
        pub(super) fn link_target_of(opened_by: String) -> Result<Option<String>> {
            SELECT target FROM suzuri_note_place_links WHERE opened_by = (?)
        }
    }

    query! {
        async fn remember_link_target(opened_by: String, target: String) -> Result<()> {
            INSERT OR IGNORE INTO suzuri_note_place_links(opened_by, target) VALUES (?, ?)
        }
    }

    #[cfg(test)]
    query! {
        pub(super) fn paths() -> Result<Vec<String>> {
            SELECT abs_path FROM suzuri_note_places ORDER BY sequence DESC
        }
    }

    #[cfg(test)]
    query! {
        pub(super) fn tab_count() -> Result<Option<usize>> {
            SELECT COUNT(*) FROM suzuri_tab_places
        }
    }
}

/// The places that are on their way into the database, for a note that is closed and opened again
/// at once.
#[derive(Clone, Default)]
pub(super) struct UnwrittenPlaces {
    places: Arc<Mutex<HashMap<String, NotePlace>>>,
    /// Held while one is written, so that an older one cannot overtake a newer one.
    writing: Arc<futures::lock::Mutex<()>>,
}

impl Global for UnwrittenPlaces {}

pub(super) fn place_of_note(path: &str, cx: &App) -> Option<NotePlace> {
    let db = SuzuriNotePlacesDb::try_global(cx)?;
    if let Some(unwritten) = cx.try_global::<UnwrittenPlaces>()
        && let Some(place) = unwritten.places.lock().get(path)
    {
        return Some(place.clone());
    }
    parse(db.place_of_note(path.to_string()))
}

pub(super) fn place_of_tab(
    item_id: ItemId,
    workspace_id: WorkspaceId,
    cx: &App,
) -> Option<(NotePlace, Option<String>)> {
    let (place, target) = SuzuriNotePlacesDb::try_global(cx)?
        .place_of_tab(item_id, workspace_id)
        .log_err()??;
    let place: NotePlace = serde_json::from_str(&place).log_err()?;
    Some((place, (target != "-").then_some(target)))
}

/// A place kept before the note was known by the file that supplied it may sit under the path the
/// note was opened by. The first file seen behind that path is recorded, and only it may use it.
pub(super) fn legacy_place_of_link(opened_by: &str, target: &str, cx: &App) -> Option<NotePlace> {
    let db = SuzuriNotePlacesDb::try_global(cx)?;
    let claimed = db.link_target_of(opened_by.to_string()).log_err().flatten();
    if claimed.as_deref().is_some_and(|claimed| claimed != target) {
        return None;
    }
    if claimed.is_none() {
        let opened_by = opened_by.to_string();
        let target = target.to_string();
        cx.background_spawn(async move {
            db.remember_link_target(opened_by, target).await.log_err();
        })
        .detach();
    }
    place_of_note(opened_by, cx)
}

fn parse(stored: Result<Option<String>>) -> Option<NotePlace> {
    serde_json::from_str(&stored.log_err()??).log_err()
}

#[derive(Default)]
struct StagedMarks(HashMap<String, PageMarks>);

impl Global for StagedMarks {}

pub(super) fn staged_marks<'a>(path: &str, cx: &'a App) -> Option<&'a PageMarks> {
    cx.try_global::<StagedMarks>()?.0.get(path)
}

pub(super) fn stage_marks(path: String, marks: PageMarks, cx: &mut App) {
    cx.default_global::<StagedMarks>().0.insert(path, marks);
}

pub(super) fn write_place_of_note(path: String, place: NotePlace, cx: &mut App) -> Task<()> {
    let Some(db) = SuzuriNotePlacesDb::try_global(cx) else {
        return Task::ready(());
    };
    cx.default_global::<StagedMarks>().0.remove(&path);
    let unwritten = cx.default_global::<UnwrittenPlaces>().clone();
    unwritten.places.lock().insert(path.clone(), place);
    flush(path, unwritten, db, cx)
}

pub(super) fn flush_place_of_note(path: String, cx: &App) -> Option<Task<()>> {
    let unwritten = cx.try_global::<UnwrittenPlaces>()?;
    let db = SuzuriNotePlacesDb::try_global(cx)?;
    unwritten
        .places
        .lock()
        .contains_key(&path)
        .then(|| flush(path, unwritten.clone(), db, cx))
}

fn flush(path: String, unwritten: UnwrittenPlaces, db: SuzuriNotePlacesDb, cx: &App) -> Task<()> {
    cx.background_spawn(async move {
        let _writing = unwritten.writing.lock().await;
        let Some(place) = unwritten.places.lock().get(&path).cloned() else {
            return;
        };
        if let Some(stored) = serde_json::to_string(&place).log_err() {
            db.save_place_of_note(path.clone(), stored).await.log_err();
        }
        let mut places = unwritten.places.lock();
        if places.get(&path) == Some(&place) {
            places.remove(&path);
        }
    })
}

pub(super) fn write_place_of_tab(
    item_id: ItemId,
    workspace_id: WorkspaceId,
    place: &NotePlace,
    target: Option<String>,
    cx: &App,
) -> impl Future<Output = Result<()>> + use<> {
    let db = SuzuriNotePlacesDb::global(cx);
    let stored = serde_json::to_string(place);
    let target = target.unwrap_or_else(|| "-".to_string());
    async move {
        db.save_place_of_tab(item_id, workspace_id, stored?, target)
            .await
    }
}

/// A closed tab does not come back under its number. Its note is known by its path.
pub(crate) fn forget_closed_tabs(
    alive_items: Vec<ItemId>,
    workspace_id: WorkspaceId,
    cx: &mut App,
) -> Task<Result<()>> {
    let db = SuzuriNotePlacesDb::global(cx);
    workspace::delete_unloaded_items(alive_items, workspace_id, "suzuri_tab_places", &db, cx)
}
