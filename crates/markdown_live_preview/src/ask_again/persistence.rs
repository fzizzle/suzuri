use db::{
    AppDatabase, query,
    sqlez::{domain::Domain, thread_safe_connection::ThreadSafeConnection},
    sqlez_macros::sql,
};
use gpui::App;

use super::AskedLine;

/// A domain of its own, since a migration appended to one of Zed's would
/// collide with Zed's next one.
pub(crate) struct SuzuriAskedLinesDb(ThreadSafeConnection);

impl Domain for SuzuriAskedLinesDb {
    const NAME: &str = "SuzuriAskedLinesDb";
    const MIGRATIONS: &[&str] = &[sql!(
        CREATE TABLE IF NOT EXISTS suzuri_asked_lines(
            id INTEGER PRIMARY KEY,
            abs_path TEXT NOT NULL,
            question TEXT NOT NULL,
            line TEXT NOT NULL,
            previous_line TEXT NOT NULL,
            heading TEXT NOT NULL,
            row INTEGER NOT NULL,
            due_at INTEGER NOT NULL
        ) STRICT;
    )];
}

db::static_connection!(SuzuriAskedLinesDb, []);

impl SuzuriAskedLinesDb {
    /// Unlike `global`, does not panic when the app has no database.
    pub(crate) fn try_global(cx: &App) -> Option<Self> {
        cx.try_global::<AppDatabase>()
            .map(|database| Self(database.0.clone()))
    }

    /// The questions about a note, the one that is due first at the front.
    pub(crate) fn asked_lines(&self, abs_path: String) -> anyhow::Result<Vec<AskedLine>> {
        let rows = self.rows(abs_path)?;
        Ok(rows
            .into_iter()
            .map(
                |(id, question, line, before, heading, row, due_at)| AskedLine {
                    id,
                    question,
                    line,
                    before,
                    heading,
                    row,
                    due_at,
                },
            )
            .collect())
    }

    query! {
        fn rows(abs_path: String) -> Result<Vec<(i64, String, String, String, String, u32, i64)>> {
            SELECT id, question, line, previous_line, heading, row, due_at
            FROM suzuri_asked_lines
            WHERE abs_path = ?
            ORDER BY due_at, id
        }
    }

    // Replaces the question `id`, or adds one when that is `None`.
    query! {
        pub(crate) async fn save(
            id: Option<i64>,
            abs_path: String,
            question: String,
            line: String,
            before: String,
            heading: String,
            row: u32,
            due_at: i64
        ) -> Result<()> {
            INSERT OR REPLACE INTO suzuri_asked_lines(
                id, abs_path, question, line, previous_line, heading, row, due_at
            )
            VALUES (?, ?, ?, ?, ?, ?, ?, ?)
        }
    }

    query! {
        pub(crate) async fn postpone(due_at: i64, id: i64) -> Result<()> {
            UPDATE suzuri_asked_lines SET due_at = ? WHERE id = ?
        }
    }

    query! {
        pub(crate) async fn delete(id: i64) -> Result<()> {
            DELETE FROM suzuri_asked_lines WHERE id = ?
        }
    }
}
