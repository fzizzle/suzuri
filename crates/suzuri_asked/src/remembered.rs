//! What the agent said before, on this computer. The same question about the same
//! words of a note is answered from here at once.

use std::{
    collections::{HashMap, VecDeque, hash_map::DefaultHasher},
    hash::{Hash as _, Hasher as _},
};

use anyhow::Result;
use db::{
    AppDatabase, query,
    sqlez::{domain::Domain, thread_safe_connection::ThreadSafeConnection},
    sqlez_macros::sql,
};
use gpui::{App, Global};
use util::ResultExt as _;

use crate::agent::{About, AgentQuestion, AgentReply};

/// The oldest of a note go first.
pub(crate) const PER_NOTE: usize = 200;

struct SuzuriAgentAnswersDb(ThreadSafeConnection);

impl Domain for SuzuriAgentAnswersDb {
    const NAME: &str = "SuzuriAgentAnswersDb";
    const MIGRATIONS: &[&str] = &[sql!(
        CREATE TABLE IF NOT EXISTS suzuri_agent_answers(
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            abs_path TEXT NOT NULL,
            question TEXT NOT NULL,
            name TEXT NOT NULL,
            says TEXT NOT NULL,
            UNIQUE(abs_path, question)
        ) STRICT;
    )];
}

db::static_connection!(SuzuriAgentAnswersDb, []);

impl SuzuriAgentAnswersDb {
    /// Unlike `global`, does not panic when the app has no database.
    fn try_global(cx: &App) -> Option<Self> {
        cx.try_global::<AppDatabase>()
            .map(|database| Self(database.0.clone()))
    }

    query! {
        fn answer(abs_path: String, question: String) -> Result<Option<(String, String)>> {
            SELECT name, says FROM suzuri_agent_answers WHERE abs_path = ? AND question = ?
        }
    }

    async fn keep(&self, note: String, question: String, (name, says): Words) -> Result<()> {
        self.write(move |connection| {
            connection.with_savepoint("keep_agent_answer", || {
                connection.exec_bound::<(String, String, String, String)>(sql!(
                    INSERT OR REPLACE INTO suzuri_agent_answers(abs_path, question, name, says)
                    VALUES (?, ?, ?, ?)
                ))?((note.clone(), question, name, says))?;
                connection.exec_bound::<(String, String, i64)>(sql!(
                    DELETE FROM suzuri_agent_answers
                    WHERE abs_path = ? AND id NOT IN (
                        SELECT id FROM suzuri_agent_answers
                        WHERE abs_path = ? ORDER BY id DESC LIMIT ?
                    )
                ))?((note.clone(), note.clone(), PER_NOTE as i64))
            })
        })
        .await
    }
}

/// The name and the answer. Both are empty where the agent could not tell.
type Words = (String, String);

/// Where the app has no database.
#[derive(Default)]
struct InMemory(HashMap<String, VecDeque<(String, Words)>>);

impl Global for InMemory {}

/// Another row, another note or another sign makes another one.
fn key_of(question: &AgentQuestion) -> String {
    let AgentQuestion {
        about,
        row,
        context,
    } = question;
    let sign = match about {
        About::Sign { tex } => Some(tex),
        About::Row => None,
    };
    let mut hasher = DefaultHasher::new();
    (sign, row, context).hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// `note` is where the note is on the disk.
pub(crate) fn recall(note: &str, question: &AgentQuestion, cx: &App) -> Option<AgentReply> {
    let key = key_of(question);
    let (name, says) = match SuzuriAgentAnswersDb::try_global(cx) {
        Some(database) => database.answer(note.into(), key).log_err().flatten()?,
        None => {
            let answers = cx.try_global::<InMemory>()?.0.get(note)?;
            let (_, words) = answers.iter().find(|(known, _)| *known == key)?;
            words.clone()
        }
    };
    if says.is_empty() {
        return Some(AgentReply::Unsure);
    }
    Some(AgentReply::Says {
        name: (!name.is_empty()).then_some(name),
        text: says,
    })
}

pub(crate) fn remember(note: &str, question: &AgentQuestion, reply: &AgentReply, cx: &mut App) {
    let key = key_of(question);
    let words = match reply {
        AgentReply::Says { name, text } => (name.clone().unwrap_or_default(), text.clone()),
        AgentReply::Unsure => Words::default(),
    };
    let note = note.to_string();
    if let Some(database) = SuzuriAgentAnswersDb::try_global(cx) {
        let keeping = async move { database.keep(note, key, words).await.log_err() };
        cx.background_executor().spawn(keeping).detach();
        return;
    }
    let answers = cx.default_global::<InMemory>().0.entry(note).or_default();
    answers.retain(|(known, _)| *known != key);
    answers.push_back((key, words));
    if answers.len() > PER_NOTE {
        answers.pop_front();
    }
}
