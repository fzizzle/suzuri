//! What is kept outside of a note's file: the exam under way, for a restart in the middle of it,
//! and the questions that differed, until the note has opened at each of them once.

use anyhow::Result;
use collections::HashSet;
use db::{
    AppDatabase, query,
    sqlez::{domain::Domain, thread_safe_connection::ThreadSafeConnection},
    sqlez_macros::sql,
};
use gpui::App;
use markdown_live_preview::LineMark;

/// A question that differed, with the line that names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Differed {
    pub id: i64,
    pub asked: LineMark,
    /// In seconds since the start of 1970, as all times here.
    pub due_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ExamUnderWay {
    pub started_at: i64,
    pub seconds: i64,
    pub question: i64,
    /// How many of the answers have been on the page, or one more where questions came between
    /// them. Nothing while the questions are asked.
    pub answers: i64,
}

pub(crate) struct ExamsDb(ThreadSafeConnection);

impl Domain for ExamsDb {
    const NAME: &str = "SuzuriExamsDb";

    const MIGRATIONS: &[&str] = &[
        sql!(
            CREATE TABLE suzuri_exam_under_way(
                abs_path TEXT PRIMARY KEY,
                started_at INTEGER NOT NULL,
                seconds INTEGER NOT NULL,
                question INTEGER NOT NULL
            ) STRICT;
            CREATE TABLE suzuri_exam_differed(
                id INTEGER PRIMARY KEY,
                abs_path TEXT NOT NULL,
                line TEXT NOT NULL,
                previous_line TEXT NOT NULL,
                heading TEXT NOT NULL,
                row INTEGER NOT NULL,
                due_at INTEGER NOT NULL
            ) STRICT;
        ),
        sql!(
            ALTER TABLE suzuri_exam_under_way ADD COLUMN answers INTEGER NOT NULL DEFAULT 0;
        ),
    ];
}

db::static_connection!(ExamsDb, []);

impl ExamsDb {
    /// `None` in an app without a database, as in most tests.
    pub(crate) fn try_global(cx: &App) -> Option<Self> {
        let database = cx.try_global::<AppDatabase>()?;
        Some(Self(database.0.clone()))
    }

    pub(crate) fn under_way(&self, abs_path: String) -> Result<Option<ExamUnderWay>> {
        let row = self.under_way_row(abs_path)?;
        Ok(
            row.map(|(started_at, seconds, question, answers)| ExamUnderWay {
                started_at,
                seconds,
                question,
                answers,
            }),
        )
    }

    pub(crate) fn differed(&self, abs_path: String) -> Result<Vec<Differed>> {
        let rows = self.differed_rows(abs_path)?;
        Ok(rows
            .into_iter()
            .map(|(id, line, before, heading, row, due_at)| Differed {
                id,
                asked: LineMark {
                    line,
                    before,
                    heading,
                    row,
                },
                due_at,
            })
            .collect())
    }

    /// Puts these in place of what is kept about the questions on the rows `compared` of the note,
    /// and leaves what is kept about others. In one go, since the student can change their mind
    /// faster than it is written.
    pub(crate) async fn replace_differed(
        &self,
        abs_path: String,
        text: String,
        compared: HashSet<u32>,
        differed: Vec<LineMark>,
        due_at: i64,
    ) -> Result<()> {
        self.write(move |connection| {
            let kept = connection.select_bound::<String, (i64, String, String, String, u32)>(
                "SELECT id, line, previous_line, heading, row
                FROM suzuri_exam_differed
                WHERE abs_path = ?",
            )?(abs_path.clone())?;
            let mut forget =
                connection.exec_bound::<i64>("DELETE FROM suzuri_exam_differed WHERE id = ?")?;
            for (id, line, before, heading, row) in kept {
                let asked = LineMark {
                    line,
                    before,
                    heading,
                    row,
                };
                if asked.find(&text).is_some_and(|row| compared.contains(&row)) {
                    forget(id)?;
                }
            }
            let mut insert = connection.exec_bound::<(String, String, String, String, u32, i64)>(
                "INSERT INTO suzuri_exam_differed(
                    abs_path, line, previous_line, heading, row, due_at
                ) VALUES (?, ?, ?, ?, ?, ?)",
            )?;
            for asked in differed {
                let abs_path = abs_path.clone();
                insert((
                    abs_path,
                    asked.line,
                    asked.before,
                    asked.heading,
                    asked.row,
                    due_at,
                ))?;
            }
            Ok(())
        })
        .await
    }

    query! {
        fn under_way_row(abs_path: String) -> Result<Option<(i64, i64, i64, i64)>> {
            SELECT started_at, seconds, question, answers
            FROM suzuri_exam_under_way
            WHERE abs_path = ?
        }
    }

    query! {
        pub(crate) async fn save_under_way(
            abs_path: String,
            started_at: i64,
            seconds: i64,
            question: i64,
            answers: i64
        ) -> Result<()> {
            INSERT OR REPLACE INTO suzuri_exam_under_way(
                abs_path, started_at, seconds, question, answers
            )
            VALUES (?, ?, ?, ?, ?)
        }
    }

    query! {
        pub(crate) async fn end(abs_path: String) -> Result<()> {
            DELETE FROM suzuri_exam_under_way WHERE abs_path = ?
        }
    }

    query! {
        fn differed_rows(abs_path: String) -> Result<Vec<(i64, String, String, String, u32, i64)>> {
            SELECT id, line, previous_line, heading, row, due_at
            FROM suzuri_exam_differed
            WHERE abs_path = ?
        }
    }

    query! {
        pub(crate) async fn forget_differed(id: i64) -> Result<()> {
            DELETE FROM suzuri_exam_differed WHERE id = ?
        }
    }
}
