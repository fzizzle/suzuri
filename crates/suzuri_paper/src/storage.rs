//! What is kept outside of a note's file: the steps that went wrong on paper, which the next sheet
//! leaves empty again.

use anyhow::Result;
use db::{
    AppDatabase, query,
    sqlez::{domain::Domain, thread_safe_connection::ThreadSafeConnection},
    sqlez_macros::sql,
};
use gpui::App;
use markdown_live_preview::LineMark;

pub(crate) struct SheetsDb(ThreadSafeConnection);

impl Domain for SheetsDb {
    const NAME: &str = "SuzuriSheetsDb";

    const MIGRATIONS: &[&str] = &[sql!(
        CREATE TABLE suzuri_steps_asked_again(
            abs_path TEXT NOT NULL,
            line TEXT NOT NULL,
            previous_line TEXT NOT NULL,
            heading TEXT NOT NULL,
            row INTEGER NOT NULL,
            PRIMARY KEY(abs_path, line, previous_line, heading)
        ) STRICT;
    )];
}

db::static_connection!(SheetsDb, []);

impl SheetsDb {
    /// `None` in an app without a database, as in most tests.
    pub(crate) fn try_global(cx: &App) -> Option<Self> {
        let database = cx.try_global::<AppDatabase>()?;
        Some(Self(database.0.clone()))
    }

    /// The lines that name the steps of a note to ask again.
    pub(crate) fn asked_again(&self, abs_path: String) -> Result<Vec<LineMark>> {
        let rows = self.asked_again_rows(abs_path)?;
        Ok(rows
            .into_iter()
            .map(|(line, before, heading, row)| LineMark {
                line,
                before,
                heading,
                row,
            })
            .collect())
    }

    query! {
        fn asked_again_rows(abs_path: String) -> Result<Vec<(String, String, String, u32)>> {
            SELECT line, previous_line, heading, row
            FROM suzuri_steps_asked_again
            WHERE abs_path = ?
        }
    }

    query! {
        pub(crate) async fn ask_again(
            abs_path: String,
            line: String,
            before: String,
            heading: String,
            row: u32
        ) -> Result<()> {
            INSERT OR REPLACE INTO suzuri_steps_asked_again(
                abs_path, line, previous_line, heading, row
            ) VALUES (?, ?, ?, ?, ?)
        }
    }

    query! {
        pub(crate) async fn forget(
            abs_path: String,
            line: String,
            before: String,
            heading: String
        ) -> Result<()> {
            DELETE FROM suzuri_steps_asked_again
            WHERE abs_path = ? AND line = ? AND previous_line = ? AND heading = ?
        }
    }
}
