use std::path::Path;

use anyhow::Result;
use db::{
    AppDatabase, query,
    sqlez::{connection::Connection, domain::Domain, thread_safe_connection::ThreadSafeConnection},
    sqlez_macros::sql,
};
use gpui::App;
use suzuri_kept::NoteHome;

use super::{AskedLine, LineMark, row_now};

/// A domain of its own, since a migration appended to one of Zed's would
/// collide with Zed's next one.
pub(crate) struct SuzuriAskedLinesDb(ThreadSafeConnection);

impl Domain for SuzuriAskedLinesDb {
    const NAME: &str = "SuzuriAskedLinesDb";
    // A step may only add a table or a column, or an older version refuses the whole database.
    const MIGRATIONS: &[&str] = &[
        sql!(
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
        ),
        sql!(
            ALTER TABLE suzuri_asked_lines ADD COLUMN home TEXT;
            ALTER TABLE suzuri_asked_lines ADD COLUMN unsaved TEXT;
        ),
    ];
}

db::static_connection!(SuzuriAskedLinesDb, []);

impl SuzuriAskedLinesDb {
    /// Unlike `global`, does not panic when the app has no database.
    pub(crate) fn try_global(cx: &App) -> Option<Self> {
        cx.try_global::<AppDatabase>()
            .map(|database| Self(database.0.clone()))
    }

    query! {
        pub(crate) async fn postpone(due_at: i64, id: Option<i64>) -> Result<()> {
            UPDATE suzuri_asked_lines SET due_at = ? WHERE id = ?
        }
    }
}

type Mark = (String, String, String, u32);

/// What there is about the lines of a note, the one that is due first at the front.
///
/// An older version wrote down no home. Its rows belong to the home that was made from their path,
/// and never to another note that has the name since. If no note began under that name, they belong
/// to the one that is open under it now and still has their line. Once found they get its home.
pub(crate) fn asked_lines(
    database: &Connection,
    home: &NoteHome,
    abs_path: &str,
    text: &str,
) -> Result<Vec<AskedLine>> {
    type Row = ((i64, String, Option<String>, i64), Mark, Option<String>);
    let rows = database.select_bound::<&str, Row>(
        "SELECT id, question, unsaved, due_at, line, previous_line, heading, row,
            CASE WHEN home IS NULL THEN abs_path END
        FROM suzuri_asked_lines WHERE home = ? OR home IS NULL ORDER BY due_at, id",
    )?(&home.folder)?;
    let mut claim = database.exec_bound("UPDATE suzuri_asked_lines SET home = ? WHERE id = ?")?;
    let mut asked = Vec::new();
    for ((id, question, unsaved, due_at), (line, before, heading, row), path) in rows {
        let mark = LineMark {
            line,
            before,
            heading,
            row,
        };
        if let Some(path) = path {
            let began_there = NoteHome::first(Path::new(&path)).folder == home.folder;
            let has_name = home.is_first_here && path == abs_path;
            if !began_there && !(has_name && row_now(text, &mark).is_some()) {
                continue;
            }
            claim((&*home.folder, id))?;
        }
        asked.push(AskedLine {
            id: Some(id),
            question,
            unsaved,
            mark,
            due_at,
        });
    }
    Ok(asked)
}

/// Gives the row the text of `asked`, and says which it is. One with no words left goes.
pub(crate) fn put(
    database: &Connection,
    home: &str,
    abs_path: &str,
    asked: &AskedLine,
) -> Result<Option<i64>> {
    if asked.question.is_empty() && asked.unsaved.is_none() {
        database.exec_bound("DELETE FROM suzuri_asked_lines WHERE id = ?")?(asked.id)?;
        return Ok(None);
    }
    let mark = &asked.mark;
    database.select_row_bound(
        "INSERT OR REPLACE INTO suzuri_asked_lines(id, home, abs_path, question, unsaved, due_at,
            line, previous_line, heading, row)
        VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )?((
        (asked.id, home, abs_path),
        (&*asked.question, asked.unsaved.as_deref(), asked.due_at),
        (&*mark.line, &*mark.before, &*mark.heading, mark.row),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ask_again::NEVER;

    /// Somebody can go back to a version that knows neither homes nor unsaved words, and then come
    /// here again.
    #[gpui::test]
    async fn an_older_version_can_use_the_questions_again(_cx: &mut gpui::TestAppContext) {
        let database = db::open_test_db::<SuzuriAskedLinesDb>("questions-of-two-versions").await;
        let going_back = database.write(|connection| {
            let path = "/notes/note.md";
            let unsaved = AskedLine {
                unsaved: Some("Why is".into()),
                due_at: NEVER,
                ..Default::default()
            };
            put(connection, "another", path, &unsaved)?;
            let steps = &SuzuriAskedLinesDb::MIGRATIONS[..1];
            connection.migrate(SuzuriAskedLinesDb::NAME, steps, &mut |_, _, _| false)?;
            let year_9000 = 221_845_392_000_i64;
            let due = "SELECT id FROM suzuri_asked_lines WHERE abs_path = ? AND due_at < ?";
            let due = connection.select_bound::<(&str, i64), i64>(due)?((path, year_9000))?;
            assert!(due.is_empty(), "words that nobody saved");
            connection.exec_bound(
                "INSERT INTO suzuri_asked_lines
                (abs_path, question, line, previous_line, heading, row, due_at)
                VALUES (?, 'Why?', 'After it.', '', '', 2, 5)",
            )?(path)?;

            let steps = SuzuriAskedLinesDb::MIGRATIONS;
            connection.migrate(SuzuriAskedLinesDb::NAME, steps, &mut |_, _, _| false)?;
            let words = |home: &NoteHome| {
                let asked = asked_lines(connection, home, path, "After it.")?.into_iter();
                let words = asked.map(|asked| (asked.question, asked.unsaved));
                anyhow::Ok(words.collect::<Vec<_>>())
            };
            let another = NoteHome {
                folder: "another".into(),
                is_first_here: false,
            };
            assert_eq!(words(&another)?, [("".into(), unsaved.unsaved)]);
            let first = NoteHome::first(Path::new(path));
            assert_eq!(words(&first)?, [("Why?".into(), None)]);
            anyhow::Ok(())
        });
        going_back.await.unwrap();
    }
}
