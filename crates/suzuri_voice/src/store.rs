//! The talks of each note, so that one can go on after a while. They stay on
//! this computer.

use anyhow::{Context as _, Result};
use db::{
    AppDatabase, query,
    sqlez::{connection::Connection, domain::Domain, thread_safe_connection::ThreadSafeConnection},
    sqlez_macros::sql,
};
use gpui::App;

use crate::{
    reply::{Part, Reply, Sentence},
    talk::Turn,
};

/// A talk whose last turn is younger goes on, with the same id.
pub const GO_ON_WITHIN_SECONDS: i64 = 600;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TalkRow {
    /// The start in unix milliseconds. All other times are in seconds.
    pub id: i64,
    /// Of a local file. Talks about other notes are not kept.
    pub abs_path: String,
    pub began_at: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StoredTalk {
    pub id: i64,
    pub began_at: i64,
    pub last_at: i64,
    /// The first one asked is at the front. The line labels in the answers
    /// belong to the numbering of that talk, and not to the file.
    pub turns: Vec<Turn>,
}

/// A domain of its own, since a migration appended to one of Zed's would
/// collide with Zed's next one.
pub struct TalksDb(ThreadSafeConnection);

impl Domain for TalksDb {
    const NAME: &str = "SuzuriTalksDb";
    const MIGRATIONS: &[&str] = &[sql!(
        CREATE TABLE IF NOT EXISTS suzuri_talks(
            id INTEGER PRIMARY KEY,
            abs_path TEXT NOT NULL,
            began_at INTEGER NOT NULL,
            last_at INTEGER NOT NULL
        ) STRICT;
        CREATE INDEX IF NOT EXISTS suzuri_talks_abs_path ON suzuri_talks(abs_path);
        CREATE TABLE IF NOT EXISTS suzuri_talk_turns(
            id INTEGER PRIMARY KEY,
            talk_id INTEGER NOT NULL REFERENCES suzuri_talks(id) ON DELETE CASCADE,
            asked_at INTEGER NOT NULL,
            question TEXT NOT NULL,
            typed INTEGER NOT NULL,
            answer TEXT NOT NULL,
            cut INTEGER NOT NULL
        ) STRICT;
    )];
}

db::static_connection!(TalksDb, []);

impl TalksDb {
    /// Unlike `global`, does not panic when the app has no database.
    pub fn try_global(cx: &App) -> Option<Self> {
        cx.try_global::<AppDatabase>()
            .map(|database| Self(database.0.clone()))
    }

    /// The talk about this note that was held last.
    pub fn latest(&self, abs_path: String) -> Result<Option<StoredTalk>> {
        let Some((id, began_at, last_at)) = self.latest_talk(abs_path)? else {
            return Ok(None);
        };
        let turns = self
            .turns(id)?
            .into_iter()
            .map(|(question, typed, answer, cut)| Turn {
                question,
                typed,
                answer: sentences(&answer),
                cut,
            })
            .collect();
        Ok(Some(StoredTalk {
            id,
            began_at,
            last_at,
            turns,
        }))
    }

    /// Adds a turn to a talk, and the talk with its first turn.
    pub async fn keep(&self, talk: TalkRow, turn: Turn, now: i64) -> Result<()> {
        let keep = move |connection: &Connection| {
            // `INSERT OR REPLACE` would delete the turns of the talk.
            connection.exec_bound(sql!(
                INSERT INTO suzuri_talks(id, abs_path, began_at, last_at)
                VALUES (?1, ?2, ?3, ?4)
                ON CONFLICT(id) DO UPDATE SET last_at = MAX(last_at, excluded.last_at)
            ))?((talk.id, talk.abs_path, talk.began_at, now))
            .context("keeping the talk")?;
            connection.exec_bound(sql!(
                INSERT INTO suzuri_talk_turns(talk_id, asked_at, question, typed, answer, cut)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ))?((
                talk.id,
                now,
                turn.question,
                turn.typed,
                text(&turn.answer),
                turn.cut,
            ))
            .context("keeping the turn")
        };
        self.write(move |connection| {
            // When a page is full, rows move to another one. What they leave behind
            // would outlast their deletion.
            leaving_no_trace(connection, || {
                connection.with_savepoint("keep_turn", || keep(connection))
            })
        })
        .await
    }

    /// The turns go with their talks, and nothing of either can be found in the
    /// file any more.
    pub async fn delete_all(&self) -> Result<()> {
        self.write(|connection| {
            leaving_no_trace(connection, || {
                connection.exec(sql!(DELETE FROM suzuri_talks))?()
            })?;
            // The log holds what was written last, also after it was deleted.
            connection.exec("PRAGMA wal_checkpoint(TRUNCATE)")?()
        })
        .await
    }

    query! {
        fn latest_talk(abs_path: String) -> Result<Option<(i64, i64, i64)>> {
            SELECT id, began_at, last_at
            FROM suzuri_talks
            WHERE abs_path = ?
            ORDER BY last_at DESC, id DESC
            LIMIT 1
        }
    }

    query! {
        fn turns(talk_id: i64) -> Result<Vec<(String, bool, String, bool)>> {
            SELECT question, typed, answer, cut
            FROM suzuri_talk_turns
            WHERE talk_id = ?
            ORDER BY asked_at, id
        }
    }
}

/// Has SQLite overwrite what this write frees, and not only mark it as free.
fn leaving_no_trace(connection: &Connection, write: impl FnOnce() -> Result<()>) -> Result<()> {
    connection.exec("PRAGMA secure_delete=ON")?()?;
    let written = write();
    // It would slow down everything else that is written.
    connection.exec("PRAGMA secure_delete=OFF")?()?;
    written
}

/// The answer as Claude would write it, which `Reply` reads back.
fn text(answer: &[Sentence]) -> String {
    let sentences = answer.iter().map(Sentence::to_string).collect::<Vec<_>>();
    sentences.join("\n")
}

fn sentences(text: &str) -> Vec<Sentence> {
    let mut reply = Reply::new();
    let mut parts = reply.push(text);
    parts.extend(reply.finish());
    parts
        .into_iter()
        .filter_map(|part| match part {
            Part::Sentence(sentence) => Some(sentence),
            Part::NotForMe => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use super::*;

    const NOTE: &str = "/notes/beam.md";
    const BEGAN_AT: i64 = 1_700_000_000;

    fn talk(number: i64, abs_path: &str) -> TalkRow {
        let began_at = BEGAN_AT + number * 1_000;
        TalkRow {
            id: began_at * 1_000,
            abs_path: abs_path.into(),
            began_at,
        }
    }

    fn turn(question: &str, answer: &str) -> Turn {
        Turn {
            question: question.into(),
            typed: false,
            answer: sentences(answer),
            cut: false,
        }
    }

    fn latest(database: &TalksDb, abs_path: &str) -> Option<StoredTalk> {
        database.latest(abs_path.into()).unwrap()
    }

    #[gpui::test]
    async fn deleted_talks_are_not_in_the_file(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let folder = tempfile::tempdir().unwrap();
        let connection = db::open_db::<TalksDb>(folder.path(), db::GlobalDbScope).await;
        let database = TalksDb(connection);
        // So many, and of such lengths, that rows are moved from page to page.
        for number in 0..60 {
            let answer = "Because zyzzyva is rare. ".repeat(number % 7 * 9 + 1);
            let turn = turn("Why is zyzzyva here?", &answer);
            database
                .keep(talk(number as i64 / 5, NOTE), turn, BEGAN_AT)
                .await
                .unwrap();
        }
        let is_on_disk = || {
            let file = db::db_path(folder.path(), db::GlobalDbScope);
            let log = file.with_extension("sqlite-wal");
            [file, log].iter().any(|path| {
                let bytes = std::fs::read(path).unwrap_or_default();
                bytes.windows(7).any(|bytes| bytes == b"zyzzyva")
            })
        };
        assert!(is_on_disk());
        database.delete_all().await.unwrap();
        assert_eq!(latest(&database, NOTE), None);
        assert!(!is_on_disk());
    }

    #[gpui::test]
    async fn a_talk_is_kept_and_read_back() {
        let database = TalksDb::open_test_db("a_talk_is_kept_and_read_back").await;
        let talk = talk(1, NOTE);
        let whole = turn(
            "Pourquoi L au cube ?",
            "@at 42\n@write $\\delta = \\frac{P L^3}{48 E I}$\nThe length is \
             [[L^3|L cubed]], so 1.5 times the span counts. Il vaut [[\\frac{a}{b}|a sur b]] ici !\n\
             @at Shear in beams 7 0.25,0.5 0.5,0.75\nThe other note says why.",
        );
        assert_eq!(whole.answer.len(), 3);
        let cut = Turn {
            question: "And if it is\ntwice as long?".into(),
            typed: true,
            answer: vec![
                whole.answer[2].clone(),
                whole.answer[0].heard("The length is L cubed, so".len()),
            ],
            cut: true,
        };
        let unanswered = turn("Hm?", "");
        let turns = vec![whole, cut, unanswered];
        for (number, turn) in turns.iter().enumerate() {
            let now = talk.began_at + 20 * number as i64;
            database
                .keep(talk.clone(), turn.clone(), now)
                .await
                .unwrap();
        }
        assert_eq!(
            latest(&database, NOTE),
            Some(StoredTalk {
                id: talk.id,
                began_at: talk.began_at,
                last_at: talk.began_at + 40,
                turns,
            })
        );
    }

    #[gpui::test]
    async fn the_latest_talk_of_this_note() {
        let database = TalksDb::open_test_db("the_latest_talk_of_this_note").await;
        for (talk, question) in [
            (talk(2, NOTE), "second"),
            (talk(1, NOTE), "first"),
            (talk(3, "/notes/heat.md"), "another note"),
        ] {
            let now = talk.began_at;
            let turn = turn(question, "Yes.");
            database.keep(talk, turn, now).await.unwrap();
        }
        let latest = latest(&database, NOTE).unwrap();
        assert_eq!(latest.id, talk(2, NOTE).id);
        assert_eq!(latest.turns, [turn("second", "Yes.")]);
    }

    #[gpui::test]
    async fn a_second_turn_does_not_lose_the_first() {
        let database = TalksDb::open_test_db("a_second_turn_does_not_lose_the_first").await;
        let talk = talk(1, NOTE);
        // The writes may come in any order.
        for (question, after) in [("second", 90), ("first", 30)] {
            let turn = turn(question, "Yes.");
            let now = talk.began_at + after;
            database.keep(talk.clone(), turn, now).await.unwrap();
        }
        let latest = latest(&database, NOTE).unwrap();
        assert_eq!(
            latest.turns,
            [turn("first", "Yes."), turn("second", "Yes.")]
        );
        assert_eq!(latest.began_at, talk.began_at);
        assert_eq!(latest.last_at, talk.began_at + 90);
    }

    #[gpui::test]
    async fn nothing_for_an_unknown_note() {
        let database = TalksDb::open_test_db("nothing_for_an_unknown_note").await;
        let talk = talk(1, NOTE);
        let now = talk.began_at;
        database.keep(talk, turn("Why?", ""), now).await.unwrap();
        assert_eq!(latest(&database, "/notes/BEAM.md"), None);
    }

    #[gpui::test]
    async fn delete_all_removes_talks_and_turns() {
        let database = TalksDb::open_test_db("delete_all_removes_talks_and_turns").await;
        let talks = [talk(1, NOTE), talk(2, "/notes/heat.md")];
        for talk in &talks {
            for question in ["Why?", "And then?"] {
                let now = talk.began_at;
                let turn = turn(question, "Yes.");
                database.keep(talk.clone(), turn, now).await.unwrap();
            }
        }
        database.delete_all().await.unwrap();
        for talk in &talks {
            assert_eq!(latest(&database, &talk.abs_path), None);
            assert!(database.turns(talk.id).unwrap().is_empty());
        }

        let [talk, _] = talks;
        let now = talk.began_at;
        database.keep(talk, turn("Again?", ""), now).await.unwrap();
        assert_eq!(latest(&database, NOTE).unwrap().turns.len(), 1);
    }

    #[gpui::test]
    fn no_database_is_no_error(cx: &mut TestAppContext) {
        assert!(cx.update(|cx| TalksDb::try_global(cx).is_none()));
    }
}
