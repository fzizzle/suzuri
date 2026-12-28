//! The agent panel as the last step: a chat about what was asked, filled in and not sent.
//!
//! The page does not know the panel. The app says with [`on_open_chat`] how it is opened.

use std::{path::PathBuf, rc::Rc};

use editor::Editor;
use gpui::{App, Context, Global, Window};
use project::DisableAiSettings;

use crate::{
    agent::About,
    asked::{NoteAsked, OLD_NOTE, Stage},
};

pub(crate) const NO_FOLDER: &str = "The chat needs an open folder.";

/// What was asked, for a chat that goes on from there.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatAbout {
    /// Empty to keep the panel from attaching the entire note.
    pub note: PathBuf,
    /// The path from its folder on, so that the chat can still find it. The reader sees it in
    /// the message before it is sent.
    pub name: Option<String>,
    /// Without dollars. `None` where it was about the row itself.
    pub sign: Option<String>,
    /// The row of a formula, or the line of text.
    pub row: String,
    /// What the agent said, if it did.
    pub answer: Option<String>,
}

impl ChatAbout {
    /// The start of the message. The reader's own words go behind it.
    pub fn message(&self) -> String {
        let mut message = String::new();
        if let Some(name) = &self.name {
            message += &format!("The note: {name}\n");
        }
        if !self.row.is_empty() {
            message += &format!("The row: {}\n", self.row);
        }
        if let Some(sign) = &self.sign {
            message += &format!("The sign: ${sign}$\n");
        } else {
            message += "The question: why does this row follow from the one above?\n";
        }
        if let Some(answer) = &self.answer {
            message += &format!("What an agent said about it: {answer}\n");
        }
        message + "\n"
    }
}

type OpenChat = Rc<dyn Fn(ChatAbout, &mut Window, &mut App)>;

struct OpensChat(OpenChat);

impl Global for OpensChat {}

/// What opens a chat from now on, in every note. Without it the key types an a, as always.
pub fn on_open_chat(cx: &mut App, open: OpenChat) {
    cx.set_global(OpensChat(open));
}

fn opens_chat(note: &Editor, cx: &App) -> Option<OpenChat> {
    let open = cx.try_global::<OpensChat>()?.0.clone();
    let buffer = note.buffer().read(cx).as_singleton();
    let is_off = DisableAiSettings::is_ai_disabled_for_buffer(buffer.as_ref(), cx);
    (!is_off).then_some(open)
}

// A project chat can read other notes in the folder, including those
// whose text did not appear in the question.
fn project_is_covered(editor: &Editor, cx: &App) -> bool {
    markdown_live_preview::note_editors(cx)
        .into_iter()
        .any(|other| {
            let other = other.read(cx);
            if !markdown_live_preview::sheet_is_laid(other)
                && !markdown_live_preview::is_partly_off_page(other)
            {
                return false;
            }
            if other.project() == editor.project() {
                return true;
            }
            // Another window can open this folder as a separate project.
            let Some(buffer) = other.buffer().read(cx).as_singleton() else {
                return false;
            };
            let Some(file) = buffer.read(cx).file().and_then(|file| file.as_local()) else {
                return false;
            };
            editor.project().is_some_and(|project| {
                project
                    .read(cx)
                    .find_worktree(&file.abs_path(cx), cx)
                    .is_some()
            })
        })
}

impl NoteAsked {
    /// Whether a chat about this note can be opened at all.
    pub(crate) fn has_chat(&self, cx: &App) -> bool {
        let editor = self.editor.upgrade();
        editor.is_some_and(|editor| opens_chat(editor.read(cx), cx).is_some())
    }

    /// Whether the key opens the chat now. Before there is an answer it types an a.
    pub(crate) fn is_chat_near(&self, cx: &App) -> bool {
        self.question.as_ref().is_some_and(|question| {
            question.visit.is_none()
                && !question.is_aside()
                && !matches!(
                    question.stage,
                    Stage::Asking | Stage::Offered | Stage::Waiting
                )
        }) && self.has_chat(cx)
    }

    /// A offers to open the panel. Only Enter may start a project session.
    pub(crate) fn open_chat(
        &mut self,
        confirmed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_chat_near(cx) {
            return;
        }
        if self.is_kept_from_view(cx) {
            return self.go_home(window, cx);
        }
        let covered = self.covered(cx);
        let (Some(editor), Some(question)) = (self.editor.upgrade(), &self.question) else {
            return;
        };
        let note = editor.downgrade();
        let editor = editor.read(cx);
        if project_is_covered(editor, cx) {
            return self.go_home(window, cx);
        }
        let buffer = editor.buffer().read(cx).as_singleton();
        let name = buffer.and_then(|buffer| {
            let path = buffer.read(cx).file()?.path().clone();
            Some(path.as_unix_str().to_string())
        });
        let Some(open) = opens_chat(editor, cx) else {
            return;
        };
        // The panel opens no chat without one, and says nothing about it.
        let has_folder = editor
            .project()
            .is_some_and(|project| project.read(cx).visible_worktrees(cx).next().is_some());
        if !has_folder {
            return self.say(NO_FOLDER, cx);
        }
        if question.is_stale {
            return self.say(OLD_NOTE, cx);
        }
        let Stage::Chat(answer) = &question.stage else {
            let answer = match &question.stage {
                Stage::Agent(answer) => Some(answer.text.clone()),
                _ => None,
            };
            return self.show(
                Stage::Chat(answer),
                "Enter opens chat with folder access.".into(),
                None,
                cx,
            );
        };
        if !confirmed {
            return;
        }
        // The row is the same with or without the marks of closed lines, and only the row is used.
        let asked = question.question_for_agent(&covered, &[]);
        let (sign, row) = match asked.map(|asked| (asked.about, asked.row)) {
            Some((About::Sign { tex }, row)) => (Some(tex), row),
            Some((About::Row, row)) => (None, row),
            // What was typed belongs to no line.
            None if question.at().is_none() => (Some(question.tex()), String::new()),
            None => return self.go_home(window, cx),
        };
        let about = ChatAbout {
            note: PathBuf::new(),
            name,
            sign,
            row,
            answer: answer.clone(),
        };
        self.go_home(window, cx);
        window.defer(cx, move |window, cx| {
            if let Some(editor) = note.upgrade()
                && !suzuri_study::exam_in_progress(cx)
                && !project_is_covered(editor.read(cx), cx)
            {
                open(about, window, cx);
            }
        });
    }
}
