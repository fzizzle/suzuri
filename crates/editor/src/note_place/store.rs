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
        // A row written by this version names a file; an older row, still readable and writable by
        // the old app, is marked 0 and may have been written under the path a note was opened by.
        sql!(
            ALTER TABLE suzuri_note_places ADD COLUMN canonical INTEGER NOT NULL DEFAULT 0;
        ),
    ];
}

db::static_connection!(SuzuriNotePlacesDb, [WorkspaceDb]);

impl SuzuriNotePlacesDb {
    /// `None` in a test that has no database.
    pub(super) fn try_global(cx: &App) -> Option<Self> {
        cx.has_global::<AppDatabase>().then(|| Self::global(cx))
    }

    #[cfg(test)]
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
        async fn save_canonical_place_of_note(abs_path: String, place: String) -> Result<()> {
            INSERT INTO suzuri_note_places(abs_path, place, sequence, canonical)
            VALUES ((?), (?), (SELECT (IFNULL(MAX(sequence), 0) + 1) FROM suzuri_note_places), 1)
            ON CONFLICT(abs_path) DO UPDATE SET
                place = excluded.place,
                sequence = excluded.sequence,
                canonical = 1;
            DELETE FROM suzuri_note_places
            WHERE abs_path NOT IN (
                SELECT abs_path FROM suzuri_note_places ORDER BY sequence DESC LIMIT 1000
            );
        }
    }

    #[cfg(test)]
    query! {
        pub(super) fn place_of_note(abs_path: String) -> Result<Option<String>> {
            SELECT place FROM suzuri_note_places WHERE abs_path = (?)
        }
    }

    query! {
        pub(super) fn note_record(abs_path: String) -> Result<Option<(String, i64)>> {
            SELECT place, canonical FROM suzuri_note_places WHERE abs_path = (?)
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

#[derive(Default)]
struct LinkClaims(Mutex<HashMap<String, String>>);

impl Global for LinkClaims {}

pub(super) fn init(cx: &mut App) {
    cx.default_global::<LinkClaims>();
    cx.default_global::<UnwrittenPlaces>();
}

fn stored_record(path: &str, cx: &App) -> Option<(NotePlace, bool)> {
    if let Some(unwritten) = cx.try_global::<UnwrittenPlaces>()
        && let Some(place) = unwritten.places.lock().get(path)
    {
        return Some((place.clone(), true));
    }
    let db = SuzuriNotePlacesDb::try_global(cx)?;
    let (stored, canonical) = db.note_record(path.to_string()).log_err()??;
    let place: NotePlace = serde_json::from_str(&stored).log_err()?;
    Some((place, canonical != 0))
}

fn has_record(path: &str, cx: &App) -> bool {
    if let Some(unwritten) = cx.try_global::<UnwrittenPlaces>()
        && unwritten.places.lock().contains_key(path)
    {
        return true;
    }
    let Some(db) = SuzuriNotePlacesDb::try_global(cx) else {
        return true;
    };
    match db.note_record(path.to_string()) {
        Ok(record) => record.is_some(),
        Err(error) => {
            log::error!("{error:#}");
            true
        }
    }
}

/// Claims a literal path for one file before returning what was stored there. The claim is kept
/// in memory at once, so a second file cannot borrow the same legacy row before the write lands.
fn claim_legacy(literal: &str, target: &str, cx: &App) -> bool {
    let Some(claims) = cx.try_global::<LinkClaims>() else {
        return false;
    };
    if let Some(claimed) = claims.0.lock().get(literal) {
        return claimed == target;
    }
    let Some(db) = SuzuriNotePlacesDb::try_global(cx) else {
        return false;
    };
    match db.link_target_of(literal.to_string()) {
        Ok(Some(claimed)) => {
            let mut cache = claims.0.lock();
            cache.entry(literal.to_string()).or_insert(claimed) == target
        }
        Err(error) => {
            log::error!("{error:#}");
            false
        }
        Ok(None) => {
            {
                let mut cache = claims.0.lock();
                if let Some(claimed) = cache.get(literal) {
                    return claimed == target;
                }
                cache.insert(literal.to_string(), target.to_string());
            }
            let literal = literal.to_string();
            let target = target.to_string();
            cx.background_spawn(async move {
                db.remember_link_target(literal, target).await.log_err();
            })
            .detach();
            true
        }
    }
}

fn keep_place_at(path: &str, place: &NotePlace, cx: &App) {
    if staged_marks(path, cx).is_some() || has_record(path, cx) {
        return;
    }
    let Some(unwritten) = cx.try_global::<UnwrittenPlaces>() else {
        return;
    };
    let Some(db) = SuzuriNotePlacesDb::try_global(cx) else {
        return;
    };
    unwritten
        .places
        .lock()
        .insert(path.to_string(), place.clone());
    flush(path.to_string(), unwritten.clone(), db, cx).detach();
}

pub(super) fn place_of_note(path: &str, cx: &App) -> Option<NotePlace> {
    let (place, canonical) = stored_record(path, cx)?;
    (canonical || claim_legacy(path, path, cx)).then_some(place)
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
/// note was opened by. The first file seen behind that path may use it, and the target keeps a
/// copy so the note does not lose it if that path is used for another file later.
pub(super) fn legacy_place_of_link(literal: &str, target: &str, cx: &App) -> Option<NotePlace> {
    let (place, canonical) = stored_record(literal, cx)?;
    if canonical || !claim_legacy(literal, target, cx) {
        return None;
    }
    if literal != target {
        keep_place_at(target, &place, cx);
    }
    Some(place)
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
            db.save_canonical_place_of_note(path.clone(), stored)
                .await
                .log_err();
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
