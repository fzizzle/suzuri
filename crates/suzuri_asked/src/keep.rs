//! An answer of the agent that is kept: an entry of the list `asked` in the second
//! file of the note. The note itself does not change.
//!
//! The file is written only while it is what was read. What it has besides stays as it was.

use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::Result;
use chrono::Local;
use fs::Fs;
use gpui::{AppContext as _, AsyncWindowContext, Context, WeakEntity, Window};
use language::TransactionId;
use serde::{Deserialize, Serialize, de};
use serde_json::{Map, Value, json, ser::Formatter};
use suzuri_kept::{study_file_for, study_list_beside};
use suzuri_study::{kept_on, one_line};
use util::ResultExt as _;

use crate::{
    agent::MODEL,
    asked::{AgentAnswer, NoteAsked, Stage, in_window, path_of},
    read::Reading,
    signs,
    write::{CANNOT, CHANGED},
};

const LIST: &str = "asked";
const UNREADABLE: &str = "The second file cannot be read, so this was not kept.";
const FILE_CHANGED: &str = "The second file has changed meanwhile. Nothing was written.";
const FILE_CANNOT: &str = "The second file cannot be written. Nothing was kept.";
const NO_ROW: &str = "This line has no formula to keep it with.";

const BY_AGENT: &str = "From the agent, not from the note. Enter keeps it.";
/// Where a chat can be opened. Short, so that it stays at two lines beside the page.
const BY_AGENT_OR_CHAT: &str = "From the agent, not the note. Enter keeps it, A offers a chat.";
const JUST_KEPT: &str = "Kept with the note, from the agent.";

/// An answer in the list. One without a sign tells why its row follows from the one above.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub(crate) struct Entry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign: Option<String>,
    /// The row of the note, on one line. The answer counts while the note has it.
    pub row: String,
    /// Which row it is of those that read the same, and how many there are. With a sign it is
    /// there only where the others stand in other exercises.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nth: Option<[usize; 2]>,
    /// A few words, for the names of the signs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub says: String,
    pub by: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The day, such as 2026-12-25.
    #[serde(default)]
    pub on: String,
}

/// The entries that can be read. A bad one harms no other.
pub(crate) fn entries(file: &str) -> Vec<Entry> {
    let Some(Value::Array(list)) = read(file).and_then(|mut file| file.remove(LIST)) else {
        return Vec::new();
    };
    let entries = list.into_iter().map(serde_json::from_value::<Entry>);
    entries
        .filter_map(Result::ok)
        .filter(|entry| !entry.says.trim().is_empty())
        .collect()
}

fn read(file: &str) -> Option<Map<String, Value>> {
    let file = file.strip_prefix('\u{feff}').unwrap_or(file);
    serde_json::from_str(file).ok()
}

/// Reading into a Value directly would discard earlier occurrences of
/// repeated keys, even inside lists belonging to another tool.
struct Checked(Value);

impl<'de> Deserialize<'de> for Checked {
    fn deserialize<D: de::Deserializer<'de>>(source: D) -> Result<Self, D::Error> {
        struct Check;
        impl<'de> de::Visitor<'de> for Check {
            type Value = Checked;

            fn expecting(&self, out: &mut std::fmt::Formatter) -> std::fmt::Result {
                out.write_str("JSON without repeated keys")
            }

            fn visit_map<M: de::MapAccess<'de>>(self, mut entries: M) -> Result<Checked, M::Error> {
                let mut map = Map::new();
                while let Some((key, Checked(value))) = entries.next_entry::<String, Checked>()? {
                    if map.insert(key, value).is_some() {
                        return Err(de::Error::custom("a key occurs twice"));
                    }
                }
                Ok(Checked(Value::Object(map)))
            }

            fn visit_seq<S: de::SeqAccess<'de>>(self, mut entries: S) -> Result<Checked, S::Error> {
                let mut list = Vec::new();
                while let Some(Checked(value)) = entries.next_element()? {
                    list.push(value);
                }
                Ok(Checked(Value::Array(list)))
            }

            fn visit_unit<E>(self) -> Result<Checked, E> {
                Ok(Checked(Value::Null))
            }
            fn visit_bool<E>(self, value: bool) -> Result<Checked, E> {
                Ok(Checked(value.into()))
            }
            fn visit_str<E>(self, value: &str) -> Result<Checked, E> {
                Ok(Checked(value.into()))
            }
            fn visit_i64<E>(self, value: i64) -> Result<Checked, E> {
                Ok(Checked(value.into()))
            }
            fn visit_u64<E>(self, value: u64) -> Result<Checked, E> {
                Ok(Checked(value.into()))
            }
            fn visit_f64<E>(self, value: f64) -> Result<Checked, E> {
                Ok(Checked(value.into()))
            }
        }
        source.deserialize_any(Check)
    }
}

/// The second file with an entry more, in place of one about the same. `None` for a file that
/// is not one.
pub(crate) fn with_entry(file: Option<&str>, entry: &Entry) -> Option<String> {
    let mut parts = match file {
        Some(file) => {
            let file = file.strip_prefix('\u{feff}').unwrap_or(file);
            let Checked(Value::Object(parts)) = serde_json::from_str(file).ok()? else {
                return None;
            };
            parts
        }
        None => Map::from_iter([("study".to_string(), json!(1))]),
    };
    let list = parts.entry(LIST).or_insert_with(|| json!([]));
    let list = list.as_array_mut()?;
    let key = entry.sign.as_deref().map(signs::key);
    let row = one_line(&entry.row);
    list.retain(|other| {
        // What cannot be read stays as it is.
        let Ok(other) = serde_json::from_value::<Entry>(other.clone()) else {
            return true;
        };
        match (&key, &other.sign) {
            // In another exercise the letter can mean another thing.
            (Some(key), Some(sign)) if signs::key(sign) != *key => true,
            (Some(_), Some(_)) | (None, None) => {
                one_line(&other.row) != row || other.nth != entry.nth
            }
            _ => true,
        }
    });
    list.push(serde_json::to_value(entry).ok()?);
    written(&parts)
}

/// As the tool that names the pieces of a note writes the file: a line for each entry of a list.
fn written(parts: &Map<String, Value>) -> Option<String> {
    let lines = parts
        .iter()
        .map(|(key, value)| {
            let value = match value {
                Value::Array(list) => {
                    let entries = list.iter().map(on_one_line);
                    format!("[\n {}]", entries.collect::<Option<Vec<_>>>()?.join(",\n "))
                }
                value => on_one_line(value)?,
            };
            Some(format!("{}: {value}", on_one_line(&json!(key))?))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(format!("{{{}}}\n", lines.join(",\n")))
}

fn on_one_line(value: &Value) -> Option<String> {
    let mut line = Vec::new();
    let mut serializer = serde_json::Serializer::with_formatter(&mut line, Spaced);
    value.serialize(&mut serializer).log_err()?;
    String::from_utf8(line).log_err()
}

/// A blank after each comma and colon.
struct Spaced;

impl Spaced {
    fn next<W: ?Sized + io::Write>(writer: &mut W, is_first: bool) -> io::Result<()> {
        if is_first {
            Ok(())
        } else {
            writer.write_all(b", ")
        }
    }
}

impl Formatter for Spaced {
    fn begin_array_value<W: ?Sized + io::Write>(
        &mut self,
        writer: &mut W,
        is_first: bool,
    ) -> io::Result<()> {
        Self::next(writer, is_first)
    }

    fn begin_object_key<W: ?Sized + io::Write>(
        &mut self,
        writer: &mut W,
        is_first: bool,
    ) -> io::Result<()> {
        Self::next(writer, is_first)
    }

    fn begin_object_value<W: ?Sized + io::Write>(&mut self, writer: &mut W) -> io::Result<()> {
        writer.write_all(b": ")
    }
}

/// A second file as it was and as it was made.
#[derive(Clone)]
pub(crate) struct FileStep {
    path: PathBuf,
    before: Option<String>,
    after: Option<String>,
    /// What the note itself could take back then, so that both are taken back in their order.
    over: Option<TransactionId>,
}

#[derive(Clone, Copy)]
enum FileAction {
    Keep,
    Undo,
    Redo,
}

impl AgentAnswer {
    pub fn line(&self, has_chat: bool) -> String {
        match &self.kept_on {
            Some(day) => kept_on(day, Local::now().date_naive()),
            None if self.is_just_kept => JUST_KEPT.into(),
            None if has_chat => BY_AGENT_OR_CHAT.into(),
            None => BY_AGENT.into(),
        }
    }
}

impl NoteAsked {
    /// Enter on an answer of the agent.
    pub(crate) fn keep_answer(
        &mut self,
        answer: &AgentAnswer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.writing.is_some() || answer.kept_on.is_some() || answer.is_just_kept {
            return;
        }
        let (Some(editor), Some(question)) = (self.editor.upgrade(), &self.question) else {
            return;
        };
        if question.is_stale {
            return self.say(CHANGED, cx);
        }
        let note = path_of(editor.read(cx), cx);
        let (Some(note), Some(reading)) = (note, question.reading.clone()) else {
            return self.say(CANNOT, cx);
        };
        // A list that is there is added to. A new one is made beside a note only.
        let path = match reading.file {
            Some(_) => Some(study_list_beside(&note)),
            None => study_file_for(&note),
        };
        let Some(path) = path else {
            return self.say(CANNOT, cx);
        };
        let Some((sign, row, nth)) = question.kept_for() else {
            return self.say(NO_ROW, cx);
        };
        let entry = Entry {
            sign,
            row,
            nth,
            name: answer.name.clone(),
            says: answer.text.clone(),
            by: "agent".into(),
            model: Some(MODEL.into()),
            on: Local::now().format("%Y-%m-%d").to_string(),
        };
        let Some(after) = with_entry(reading.file.as_deref(), &entry) else {
            return self.say(UNREADABLE, cx);
        };
        let step = FileStep {
            path,
            before: reading.file.clone(),
            after: Some(after),
            over: self.top_of_undo(cx),
        };
        self.write_file(step, FileAction::Keep, window, cx);
    }

    fn top_of_undo(&self, cx: &Context<Self>) -> Option<TransactionId> {
        let step = self.buffer(cx)?.read(cx).peek_undo_stack()?;
        Some(step.transaction_id())
    }

    /// Undo and redo on the page. Returns false when the last step is not a file.
    pub(crate) fn take_back_file(
        &mut self,
        again: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let top = self.top_of_undo(cx);
        let (steps, action) = if again {
            (&self.undone_files, FileAction::Redo)
        } else {
            (&self.kept_files, FileAction::Undo)
        };
        let Some(step) = steps.last().filter(|step| step.over == top) else {
            return false;
        };
        // Leave it on the stack until the disk accepts the change. Otherwise
        // trying again would undo the previous step in the note itself.
        if self.writing.is_none() {
            self.write_file(step.clone(), action, window, cx);
        }
        true
    }

    /// Makes the step, or takes it back.
    fn write_file(
        &mut self,
        step: FileStep,
        action: FileAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor.upgrade() else {
            return;
        };
        let (file_system, text) = {
            let editor = editor.read(cx);
            let project = editor
                .project()
                .map(|project| project.read(cx).fs().clone());
            (project, editor.buffer().read(cx).snapshot(cx).text())
        };
        let Some(file_system) = file_system else {
            return self.say(FILE_CANNOT, cx);
        };
        let store = suzuri_kept::KeptVersions::store(cx).map(|(store, _)| store);
        self.writing = Some(cx.spawn_in(window, async move |note, cx| {
            let (from, to) = if matches!(action, FileAction::Undo) {
                (&step.after, &step.before)
            } else {
                (&step.before, &step.after)
            };
            let written = replace(
                &file_system,
                &step.path,
                from.as_deref(),
                to.as_deref(),
                store.as_deref(),
            )
            .await;
            if let Err(problem) = written {
                let can_be_tried_again = matches!(problem, Problem::Cannot(_));
                let words = match problem {
                    Problem::Changed => FILE_CHANGED,
                    Problem::Aside => "Another version was left beside the note. Check both files.",
                    Problem::Interrupted => {
                        "The second file was only partly written. Its old text is kept."
                    }
                    Problem::Unreadable => UNREADABLE,
                    Problem::ReadOnly => "The second file is read-only. It stays as it is.",
                    Problem::Cannot(error) => {
                        log::error!("the second file was not written: {error:#}");
                        FILE_CANNOT
                    }
                };
                in_window(&note, cx, |note, _, cx| {
                    note.writing = None;
                    if !can_be_tried_again {
                        // It has something else now. What is older in the note can be taken back.
                        let is_other = |other: &FileStep| other.path != step.path;
                        note.kept_files.retain(is_other);
                        note.undone_files.retain(is_other);
                    }
                    if let Some(question) = &mut note.question {
                        // The next question reads the file anew.
                        question.is_stale = true;
                    }
                    note.say(words, cx);
                });
                return;
            }
            let file = to.clone();
            let reading = cx
                .background_spawn(async move { Reading::new(text, file.as_deref()) })
                .await;
            is_written(&note, step, action, reading, cx);
        }));
    }
}

fn is_written(
    note: &WeakEntity<NoteAsked>,
    step: FileStep,
    action: FileAction,
    reading: Reading,
    cx: &mut AsyncWindowContext,
) {
    in_window(note, cx, |note, _, cx| {
        note.writing = None;
        match action {
            FileAction::Keep => {
                note.undone_files.clear();
                note.kept_files.push(step);
            }
            FileAction::Undo => {
                note.kept_files.pop();
                note.undone_files.push(step);
            }
            FileAction::Redo => {
                note.undone_files.pop();
                note.kept_files.push(step);
            }
        }
        let has_chat = note.has_chat(cx);
        let Some(question) = &mut note.question else {
            return;
        };
        let is_same_note = question
            .reading
            .as_ref()
            .is_some_and(|before| before.text == reading.text);
        if !is_same_note {
            return;
        }
        let is_kept = match question.kept_for() {
            Some((Some(sign), ..)) => question
                .at()
                .is_some_and(|at| reading.kept(&signs::key(&sign), at).is_some()),
            Some((None, ..)) => question
                .at()
                .is_some_and(|at| reading.reason_at(at).is_some()),
            None => false,
        };
        if let Stage::Agent(answer) = &mut question.stage {
            answer.is_just_kept = is_kept;
            answer.kept_on = None;
            let line = answer.line(has_chat);
            question.set_line(&line);
        }
        question.reading = Some(reading.into());
        question.notice = None;
        note.changed(cx);
    });
}

#[derive(Debug)]
pub(crate) enum Problem {
    /// The file is not what was read.
    Changed,
    Aside,
    Interrupted,
    Unreadable,
    ReadOnly,
    Cannot(anyhow::Error),
}

impl<E: Into<anyhow::Error>> From<E> for Problem {
    fn from(error: E) -> Self {
        let error = error.into();
        if error.downcast_ref::<io::Error>().is_some_and(|error| {
            matches!(
                error.kind(),
                io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem
            )
        }) {
            Self::ReadOnly
        } else {
            Self::Cannot(error)
        }
    }
}

/// Writes a file that has `from` in it, in one go where the disk can do that. `None` is no file.
pub(crate) async fn replace(
    file_system: &Arc<dyn Fs>,
    path: &Path,
    from: Option<&str>,
    to: Option<&str>,
    store: Option<&suzuri_kept::Store>,
) -> Result<(), Problem> {
    let is_there = file_system.metadata(path).await?;
    let (Some(from), Some(metadata)) = (from, &is_there) else {
        if is_there.is_some() && file_system.load(path).await.is_err() {
            return Err(Problem::Unreadable);
        }
        if from.is_some() || is_there.is_some() {
            return Err(Problem::Changed);
        }
        let beside = fs::path_beside(path, LIST);
        let to = to.unwrap_or_default().as_bytes();
        file_system
            .write_beside(&beside, None, to)
            .await?
            .ok_or_else(|| anyhow::anyhow!("cannot make a second file"))?;
        let made = file_system.rename(&beside, path, Default::default()).await;
        if made.is_err() {
            remove(file_system, &beside).await;
        }
        return Ok(made?);
    };
    if file_system.load(path).await? != from {
        return Err(Problem::Changed);
    }
    if !metadata.is_writable {
        return Err(Problem::ReadOnly);
    }
    let Some(to) = to else {
        // Undo of a creation. Check what actually left the name, and
        // never put it back over a third writer.
        let aside = fs::path_beside(path, LIST);
        file_system.rename(path, &aside, Default::default()).await?;
        if file_system
            .load(&aside)
            .await
            .is_ok_and(|text| text == from)
        {
            return Ok(file_system.remove_file(&aside, Default::default()).await?);
        }
        let back = file_system.rename(&aside, path, Default::default()).await;
        if back.is_err() {
            leave_beside(file_system, &aside, path).await;
            return Err(Problem::Aside);
        }
        return Err(Problem::Changed);
    };
    // A link stays one.
    let path = &file_system.canonicalize(path).await?;
    let beside = fs::path_beside(path, LIST);
    let is_alike = file_system
        .write_beside(&beside, Some(path), to.as_bytes())
        .await?
        .is_some();
    if !is_alike || file_system.change_places(&beside, path).await.is_err() {
        // The temporary file holds the replacement. It cannot restore the original.
        if is_alike {
            remove(file_system, &beside).await;
        }
        if file_system.load(path).await? != from {
            return Err(Problem::Changed);
        }
        return write_in_place(file_system, path, from, to, store).await;
    }
    if file_system.load(&beside).await.is_ok_and(|old| old == from) {
        remove(file_system, &beside).await;
        return Ok(());
    }
    // Even the rollback can displace a third version.
    if file_system.change_places(&beside, path).await.is_ok()
        && file_system.load(&beside).await.is_ok_and(|old| old == to)
    {
        remove(file_system, &beside).await;
        return Err(Problem::Changed);
    }
    leave_beside(file_system, &beside, path).await;
    Err(Problem::Aside)
}

/// Not every disk can exchange two files, and a file with a second name is to keep both.
async fn write_in_place(
    file_system: &Arc<dyn Fs>,
    path: &Path,
    from: &str,
    to: &str,
    store: Option<&suzuri_kept::Store>,
) -> Result<(), Problem> {
    // At the next start the same search finds interrupted notes and study files.
    let (backup, _writing) = if let Some(store) = store {
        let (backup, writing) = store
            .put_aside(file_system.as_ref(), path, from.as_bytes())
            .await?;
        (backup, Some(writing))
    } else {
        let backup = fs::path_beside(path, LIST);
        file_system
            .write_beside(&backup, None, from.as_bytes())
            .await?
            .ok_or_else(|| anyhow::anyhow!("cannot put the second file aside"))?;
        (backup, None)
    };
    let beside = backup.as_path();
    let written = file_system
        .overwrite_if(path, from.as_bytes(), to.as_bytes())
        .await;
    let problem = match written {
        Ok(Some(_)) => None,
        Ok(None) => Some(Problem::Changed),
        Err(error) => {
            let is_as_before = file_system.load(path).await.is_ok_and(|now| now == from);
            if !is_as_before && file_system.is_file(beside).await {
                log::error!("the second file was written in part only: {error}");
                if store.is_some() {
                    return Err(Problem::Interrupted);
                }
                leave_beside(file_system, beside, path).await;
                return Err(Problem::Aside);
            }
            Some(error.into())
        }
    };
    if file_system.is_file(beside).await {
        remove(file_system, beside).await;
    }
    problem.map_or(Ok(()), Err)
}

/// Under a name that is seen.
async fn leave_beside(file_system: &Arc<dyn Fs>, beside: &Path, path: &Path) {
    let name = path.with_added_extension("saved");
    let left = file_system.rename(beside, &name, Default::default()).await;
    left.log_err();
}

async fn remove(file_system: &Arc<dyn Fs>, beside: &Path) {
    let removed = file_system.remove_file(beside, Default::default()).await;
    removed.log_err();
}
