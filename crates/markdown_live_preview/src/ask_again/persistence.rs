use std::path::Path;

use anyhow::Result;
use db::{
    AppDatabase, query,
    sqlez::{connection::Connection, domain::Domain, thread_safe_connection::ThreadSafeConnection},
    sqlez_macros::sql,
};
use gpui::App;
use suzuri_kept::NoteHome;

use super::{AskedLine, LineMark, places, row_now};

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

/// What there is about the lines of a note, the one that is due first at the front. Whose a row is
/// gets decided here alone.
///
/// While nobody can tell which note it is there is no `home`, and only the row `own` of the box that
/// asks. A row has no home if it was written then, or by an older version. The note with its path as
/// name has it if no other note began under that name. Otherwise it is about a note that has its line
/// now: the one that began there, or the one that is there now if its line is more alike. Once found
/// it gets the home, unless the line only looks alike and the note is elsewhere.
pub(crate) fn asked_lines(
    database: &Connection,
    home: Option<&NoteHome>,
    own: Option<i64>,
    abs_path: &str,
    text: &str,
) -> Result<Vec<AskedLine>> {
    type Row = (
        (i64, String, Option<String>, i64),
        Mark,
        (Option<String>, String),
    );
    let rows = database.select_bound::<(Option<&str>, Option<i64>), Row>(
        "SELECT id, question, unsaved, due_at, line, previous_line, heading, row, home, abs_path
        FROM suzuri_asked_lines WHERE home = ? OR home IS NULL OR id = ? ORDER BY due_at, id",
    )?((home.map(|home| &*home.folder), own))?;
    let mut claim = database.exec_bound("UPDATE suzuri_asked_lines SET home = ? WHERE id = ?")?;
    let mut asked = Vec::new();
    for ((id, question, unsaved, due_at), (line, before, heading, row), (row_home, path)) in rows {
        let mark = LineMark {
            line,
            before,
            heading,
            row,
        };
        // Whether the line is there as it was, or only one like it.
        let found_in = |text: &str| {
            let is_same = places(text).any(|place| place.line == mark.line);
            (is_same || row_now(text, &mark).is_some()).then_some(is_same)
        };
        let is_there = path == abs_path;
        let is_about = |home: &&NoteHome| {
            let has_name_alone = home.name == Path::new(&path) && home.first_text.is_none();
            let began_there = NoteHome::first(Path::new(&path)).folder == home.folder;
            let in_first = || home.first_text.as_deref().and_then(found_in);
            has_name_alone
                || began_there && found_in(text).is_some()
                || is_there && found_in(text) > in_first()
        };
        let found = home.filter(|home| row_home.is_none() && is_about(home));
        if let Some(home) = found
            && (is_there || found_in(text) == Some(true))
        {
            claim((&*home.folder, id))?;
        }
        let home = row_home.or(found.map(|home| home.folder.clone()));
        if home.is_none() && own != Some(id) {
            continue;
        }
        asked.push(AskedLine {
            id: Some(id),
            home,
            question,
            unsaved,
            mark,
            due_at,
        });
    }
    Ok(asked)
}

/// Gives the row the text of `asked`, and says which it is. One with no words left goes.
pub(crate) fn put(database: &Connection, abs_path: &str, asked: &AskedLine) -> Result<Option<i64>> {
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
        (asked.id, asked.home.as_deref(), abs_path),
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
                home: Some("another".into()),
                unsaved: Some("Why is".into()),
                due_at: NEVER,
                ..Default::default()
            };
            put(connection, path, &unsaved)?;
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
                let asked =
                    asked_lines(connection, Some(home), None, path, "After it.")?.into_iter();
                let words = asked.map(|asked| (asked.question, asked.unsaved));
                anyhow::Ok(words.collect::<Vec<_>>())
            };
            let another = NoteHome {
                folder: "another".into(),
                first_text: Some("After it.".into()),
                ..NoteHome::first(Path::new(path))
            };
            assert_eq!(words(&another)?, [("".into(), unsaved.unsaved)]);
            let first = NoteHome::first(Path::new(path));
            assert_eq!(words(&first)?, [("Why?".into(), None)]);
            anyhow::Ok(())
        });
        going_back.await.unwrap();
    }
}
