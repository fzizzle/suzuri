//! What is kept outside of a note's file: the exam under way, for a restart in the middle of it,
//! and the questions that differed, until the note has opened at each of them once.

use anyhow::Result;
use collections::{HashMap, HashSet};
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
    pub exam_id: Option<Uuid>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ExamUnderWay {
    pub id: Option<Uuid>,
    pub started_at: i64,
    pub seconds: i64,
    /// Which one it is, counted from nothing, where its line cannot be found again.
    pub question: i64,
    pub asked: Option<LineMark>,
    /// Zero while the questions are asked, -1 when time ran out before comparison, and more at the
    /// answers. Older versions take all questions up to that one as seen, which they need not be.
    pub answers: i64,
    /// What was on the page with its answer. Empty while the answer is held back.
    pub shown: Option<String>,
}

/// When it began, its length, the question and the answers, as the columns are.
type Course = (i64, i64, i64, i64);
/// The line that names the question. Nothing is there from before it was kept.
type Asked = (Option<String>, Option<String>, Option<String>, Option<u32>);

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
        sql!(
            ALTER TABLE suzuri_exam_under_way ADD COLUMN answers INTEGER NOT NULL DEFAULT 0;
        ),
        sql!(
            ALTER TABLE suzuri_exam_under_way ADD COLUMN line TEXT;
            ALTER TABLE suzuri_exam_under_way ADD COLUMN previous_line TEXT;
            ALTER TABLE suzuri_exam_under_way ADD COLUMN heading TEXT;
            ALTER TABLE suzuri_exam_under_way ADD COLUMN row INTEGER;
        ),
        sql!(ALTER TABLE suzuri_exam_under_way ADD COLUMN shown TEXT;),
        sql!(ALTER TABLE suzuri_exam_differed ADD COLUMN exam_id BLOB;),
    ];

    fn migrations(
        connection: &db::sqlez::connection::Connection,
    ) -> Result<&'static [&'static str]> {
        // Both versions added a fifth column. Preserve each history so the
        // earlier app can still check its own migrations when it opens this file.
        let first = connection.select_row::<String>(
            "SELECT name FROM pragma_table_info('suzuri_exam_under_way') WHERE cid = 4",
        )?()?;
        if first.as_deref() == Some("answers") {
            const STEPS: &[&str] = ExamsDb::MIGRATIONS;
            const ANSWERS_FIRST: &[&str] =
                &[STEPS[0], STEPS[2], STEPS[3], STEPS[1], STEPS[4], STEPS[5]];
            Ok(ANSWERS_FIRST)
        } else {
            Ok(Self::MIGRATIONS)
        }
    }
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
        Ok(row.map(
            |(id, (started_at, seconds, question, answers), asked, shown)| {
                let (line, before, heading, row) = asked;
                let asked = line.zip(before).zip(heading.zip(row)).map(
                    |((line, before), (heading, row))| LineMark {
                        line,
                        before,
                        heading,
                        row,
                    },
                );
                ExamUnderWay {
                    id,
                    started_at,
                    seconds,
                    question,
                    asked,
                    answers,
                    shown,
                }
            },
        ))
    }

    pub(crate) async fn save_under_way(
        &self,
        abs_path: String,
        exam: ExamUnderWay,
        starting: bool,
    ) -> Result<()> {
        let course = (exam.started_at, exam.seconds, exam.question, exam.answers);
        let asked = match exam.asked {
            Some(asked) => (
                Some(asked.line),
                Some(asked.before),
                Some(asked.heading),
                Some(asked.row),
            ),
            None => (None, None, None, None),
        };
        if starting {
            self.write_under_way(abs_path, exam.id, course, asked, exam.shown)
                .await
        } else {
            self.keep_place(course, asked, exam.shown, abs_path, exam.id)
                .await
        }
    }

    pub(crate) fn differed(&self, abs_path: String) -> Result<Vec<Differed>> {
        let rows = self.differed_rows(abs_path)?;
        Ok(rows
            .into_iter()
            .map(
                |(id, line, before, heading, row, due_at, exam_id)| Differed {
                    exam_id,
                    id,
                    asked: LineMark {
                        line,
                        before,
                        heading,
                        row,
                    },
                    due_at,
                },
            )
            .collect())
    }

    /// Puts these in place of what is kept about the questions on the rows `compared` of the note,
    /// and leaves what is kept about others. A mark that this exam made before keeps its day, and
    /// `due_at` is for the new ones. In one go, since the student can change their mind faster than
    /// it is written.
    pub(crate) async fn replace_differed(
        &self,
        abs_path: String,
        text: String,
        compared: HashSet<u32>,
        differed: Vec<LineMark>,
        due_at: i64,
        exam_id: Option<Uuid>,
    ) -> Result<()> {
        self.write(move |connection| {
            // Another window can have begun an exam since. That one has its own marks, and says
            // which questions are compared, but these were made and are kept beside them.
            let owns_note = connection.select_row_bound::<(String, Option<Uuid>), i64>(
                "SELECT 1 FROM suzuri_exam_under_way WHERE abs_path = ? AND exam_id IS ?",
            )?((abs_path.clone(), exam_id))?;
            let owns_note = owns_note.is_some();
            type Kept = (i64, String, String, String, u32, i64, Option<Uuid>);
            let kept = connection.select_bound::<String, Kept>(
                "SELECT id, line, previous_line, heading, row, due_at, exam_id
                FROM suzuri_exam_differed
                WHERE abs_path = ?",
            )?(abs_path.clone())?;
            let mut forget =
                connection.exec_bound::<i64>("DELETE FROM suzuri_exam_differed WHERE id = ?")?;
            let mut marked_by_others = HashSet::default();
            let mut days = HashMap::default();
            for (id, line, before, heading, row, day, marked_by) in kept {
                let asked = LineMark {
                    line,
                    before,
                    heading,
                    row,
                };
                let row = asked.find(&text).filter(|row| compared.contains(row));
                match row {
                    Some(row) if owns_note || marked_by == exam_id => {
                        forget(id)?;
                        if marked_by == exam_id {
                            days.insert(row, day);
                        }
                    }
                    Some(row) => {
                        marked_by_others.insert(row);
                    }
                    None => {}
                }
            }
            let mut insert = connection
                .exec_bound::<(String, String, String, String, u32, i64, Option<Uuid>)>(
                    "INSERT INTO suzuri_exam_differed(
                    abs_path, line, previous_line, heading, row, due_at, exam_id
                ) VALUES (?, ?, ?, ?, ?, ?, ?)",
                )?;
            let is_new = |asked: &LineMark| {
                asked
                    .find(&text)
                    .is_none_or(|row| !marked_by_others.contains(&row))
            };
            for asked in differed.into_iter().filter(is_new) {
                let abs_path = abs_path.clone();
                let day = days.get(&asked.row).copied();
                insert((
                    abs_path,
                    asked.line,
                    asked.before,
                    asked.heading,
                    asked.row,
                    day.unwrap_or(due_at),
                    exam_id,
                ))?;
            }
            Ok(())
        })
        .await
    }

    /// The exam and what was marked in it, once its note is at another path.
    pub(crate) async fn move_exam(&self, from: String, to: String, id: Option<Uuid>) -> Result<()> {
        self.write(move |connection| {
            for statement in [
                "UPDATE OR REPLACE suzuri_exam_under_way SET abs_path = ?
                WHERE abs_path = ? AND exam_id IS ?",
                "UPDATE suzuri_exam_differed SET abs_path = ?
                WHERE abs_path = ? AND exam_id IS ?",
            ] {
                connection.exec_bound::<(String, String, Option<Uuid>)>(statement)?((
                    to.clone(),
                    from.clone(),
                    id,
                ))?;
            }
            Ok(())
        })
        .await
    }

    query! {
        fn under_way_row(abs_path: String) -> Result<Option<(Option<Uuid>, Course, Asked, Option<String>)>> {
            SELECT exam_id, started_at, seconds, question, answers, line, previous_line, heading, row, shown
            FROM suzuri_exam_under_way
            WHERE abs_path = ?
        }
    }

    query! {
        async fn write_under_way(abs_path: String, id: Option<Uuid>, course: Course, asked: Asked, shown: Option<String>) -> Result<()> {
            INSERT OR REPLACE INTO suzuri_exam_under_way(
                abs_path, exam_id, started_at, seconds, question, answers, line, previous_line, heading, row, shown
            )
            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
        }
    }

    query! {
        async fn keep_place(course: Course, asked: Asked, shown: Option<String>, abs_path: String, id: Option<Uuid>) -> Result<()> {
            UPDATE suzuri_exam_under_way SET started_at = ?, seconds = ?, question = ?, answers = ?,
                line = ?, previous_line = ?, heading = ?, row = ?, shown = ? WHERE abs_path = ? AND exam_id IS ?
        }
    }

    query! {
        pub(crate) async fn end(abs_path: String, id: Option<Uuid>) -> Result<()> {
            DELETE FROM suzuri_exam_under_way WHERE abs_path = ? AND exam_id IS ?
        }
    }

    query! {
        fn differed_rows(abs_path: String) -> Result<Vec<(i64, String, String, String, u32, i64, Option<Uuid>)>> {
            SELECT id, line, previous_line, heading, row, due_at, exam_id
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

#[gpui::test]
async fn both_orders_of_the_exam_columns_open_again(_cx: &mut gpui::TestAppContext) {
    use db::sqlez::domain::Migrator as _;
    let steps = ExamsDb::MIGRATIONS;
    for (name, old) in [
        ("ids-first", vec![steps[0], steps[1]]),
        ("answers-first", vec![steps[0], steps[2]]),
        ("lines-first", vec![steps[0], steps[2], steps[3]]),
        ("new-note", Vec::new()),
    ] {
        let database = ExamsDb(db::open_test_db::<()>(name).await);
        database.write(move |connection| {
            connection.migrate(ExamsDb::NAME, &old, &mut |_, _, _| false)?;
            if !old.is_empty() {
                connection.exec("INSERT INTO suzuri_exam_under_way (abs_path,started_at,seconds,question) VALUES ('heat.md',120,1800,1)")?()?;
                connection.exec("INSERT INTO suzuri_exam_differed (abs_path,line,previous_line,heading,row,due_at) VALUES ('heat.md','How warm?','','# Heat',2,500)")?()?;
            }
            ExamsDb::migrate(connection)?;
            ExamsDb::migrate(connection)?;
            connection.migrate(ExamsDb::NAME, &old, &mut |_, _, _| false)
        }).await.expect(name);
        let saved = database.under_way("heat.md".into()).expect(name);
        if name != "new-note" {
            let saved = saved.expect(name);
            assert_eq!((saved.id, saved.question, saved.answers), (None, 1, 0));
            let differed = database.differed("heat.md".into()).expect(name);
            assert_eq!((differed[0].due_at, differed[0].exam_id), (500, None));
        }
    }
}
