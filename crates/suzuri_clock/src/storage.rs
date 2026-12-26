//! What is kept outside of a note's file: the exam under way, for a restart in the middle of it,
//! and the questions that differed, until the note has opened at each of them once.

use anyhow::Result;
use db::{
    AppDatabase, query,
    sqlez::{domain::Domain, thread_safe_connection::ThreadSafeConnection},
    sqlez_macros::sql,
    uuid::Uuid,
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
    pub id: Option<Uuid>,
    pub started_at: i64,
    pub seconds: i64,
    pub question: i64,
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
        // A note can have one older exam with no id. IS also matches those nulls.
        sql!(ALTER TABLE suzuri_exam_under_way ADD COLUMN exam_id BLOB;),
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
        Ok(row.map(|(id, started_at, seconds, question)| ExamUnderWay {
            id,
            started_at,
            seconds,
            question,
        }))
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

    /// Puts these in place of those the note had. In one go, since the student can change their
    /// mind faster than it is written.
    pub(crate) async fn replace_differed(
        &self,
        abs_path: String,
        differed: Vec<LineMark>,
        due_at: i64,
    ) -> Result<()> {
        self.write(move |connection| {
            connection
                .exec_bound::<String>("DELETE FROM suzuri_exam_differed WHERE abs_path = ?")?(
                abs_path.clone(),
            )?;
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
        fn under_way_row(abs_path: String) -> Result<Option<(Option<Uuid>, i64, i64, i64)>> {
            SELECT exam_id, started_at, seconds, question
            FROM suzuri_exam_under_way
            WHERE abs_path = ?
        }
    }

    query! {
        pub(crate) async fn save_under_way(
            abs_path: String,
            id: Uuid,
            started_at: i64,
            seconds: i64
        ) -> Result<()> {
            INSERT OR REPLACE INTO suzuri_exam_under_way(abs_path, exam_id, started_at, seconds, question)
            VALUES (?, ?, ?, ?, 0)
        }
    }

    query! {
        pub(crate) async fn keep_place(question: i64, abs_path: String, id: Option<Uuid>) -> Result<()> {
            UPDATE suzuri_exam_under_way SET question = ? WHERE abs_path = ? AND exam_id IS ?
        }
    }

    query! {
        pub(crate) async fn end(abs_path: String, id: Option<Uuid>) -> Result<()> {
            DELETE FROM suzuri_exam_under_way WHERE abs_path = ? AND exam_id IS ?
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

#[gpui::test]
async fn test_an_exam_saved_before_exams_had_ids(_cx: &mut gpui::TestAppContext) {
    use db::sqlez::domain::Migrator as _;

    let database = ExamsDb(db::open_test_db::<()>("exam-before-ids").await);
    database
        .write(|connection| {
            connection.migrate(ExamsDb::NAME, &ExamsDb::MIGRATIONS[..1], &mut |_, _, _| {
                false
            })?;
            let insert = "INSERT INTO suzuri_exam_under_way VALUES ('heat.md', 120, 1800, 1)";
            connection.exec(insert)?()?;
            ExamsDb::migrate(connection)
        })
        .await
        .expect("add ids to the old table");
    let saved = database
        .under_way("heat.md".into())
        .expect("read the exam")
        .expect("still under way");
    assert_eq!(saved.question, 1);
    database
        .end("heat.md".into(), saved.id)
        .await
        .expect("end the exam");
    assert_eq!(
        database.under_way("heat.md".into()).expect("read again"),
        None
    );
}
