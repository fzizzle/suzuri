//! The speech files, which are fetched once and for the whole app, whether a talk
//! is on or not.

use editor::Editor;
use futures::{StreamExt as _, channel::mpsc::unbounded};
use gpui::{App, Context, Entity, Task};
use settings::Settings as _;
use suzuri_voice::{
    helper::files::{DownloadProblem, FilesState, Progress},
    partner::ModelChoice,
    talk::{Input, State},
};
use util::ResultExt as _;
use workspace::Workspace;

use super::{Talking, speech::WithoutFiles};
use crate::{
    VoiceSettings, apply::tell, follow::call_is_running, is_enabled, note_in_front,
    sentences::Condition,
};

/// The one download. Dropping it stops the download, and nothing more is reported.
pub(super) struct Download {
    last: Progress,
    _task: Task<()>,
}

impl Talking {
    pub(super) fn download_requested(&mut self, cx: &mut Context<Self>) {
        // The first notice that offers the files also says what is sent.
        self.remember_agreement(cx);
        if self.outside.speech_program().is_none() {
            self.tell_about_files(&Condition::NoSpeechProgram, cx);
        } else if self.download.is_none() {
            self.start_download(cx);
        }
    }

    fn start_download(&mut self, cx: &mut Context<Self>) {
        let files = self.outside.speech_files();
        let (reports, mut received_reports) = unbounded();
        let fetch = files.download(cx.http_client(), reports, cx.background_executor());
        let task = cx.spawn(async move |this, cx| {
            while let Some(progress) = received_reports.next().await {
                this.update(cx, |this, cx| {
                    if !is_enabled(cx) {
                        this.stop_download(cx);
                    } else if let Some(download) = &mut this.download {
                        download.last = progress;
                        this.show_download(cx);
                    }
                })
                .log_err();
            }
            let result = fetch.await;
            this.update(cx, |this, cx| {
                this.download = None;
                match result {
                    Ok(()) => this.files_have_come(cx),
                    Err(problem) => this.download_has_failed(problem, cx),
                }
            })
            .log_err();
        });
        self.download = Some(Download {
            last: Progress {
                done: 0,
                of: files.size(),
            },
            _task: task,
        });
    }

    pub(super) fn stop_download(&mut self, cx: &mut Context<Self>) {
        self.download = None;
        self.give_up_wanted(cx);
    }

    /// Shows how far the download is, if there is one and room for it.
    pub(super) fn show_download(&mut self, cx: &mut Context<Self>) {
        if let Some(Download { last, .. }) = &self.download {
            let condition = Condition::Downloading {
                done: last.done,
                total: last.of,
            };
            self.tell_about_files(&condition, cx);
        }
    }

    fn files_have_come(&mut self, cx: &mut Context<Self>) {
        self.take_news_off(cx);
        if let Some(running) = &self.running {
            let is_away = running.talk.state() == State::Away;
            if call_is_running(cx) {
                self.turn_speech_on(WithoutFiles::SaySo, cx);
            } else if is_away || self.is_note_in_front(cx) {
                // While it is away the talk opens nothing before the student is back.
                self.handle(Input::SpeechReady, cx);
            }
        } else {
            let wanted = self.wanted.as_ref();
            let note = wanted.and_then(|wanted| wanted.note.upgrade());
            // This forgets the talk when the note is not in front any more.
            self.start_with(FilesState::Ready, cx);
            if self.running.is_none() && self.wanted.is_none() {
                self.tell_that_files_are_here(note, cx);
            }
            self.let_go_of_note(cx);
        }
    }

    /// Nothing opens where the student does not expect it, but the end of the
    /// download was promised to be seen.
    fn tell_that_files_are_here(&mut self, note: Option<Entity<Editor>>, cx: &mut Context<Self>) {
        let note = note
            .or_else(|| self.view.read(cx).note())
            .or_else(|| any_note_in_front(cx));
        let Some(note) = note else {
            return;
        };
        if self.view.read(cx).note().as_ref() == Some(&note) || self.attach(&note, cx) {
            self.tell_about_files(&Condition::SpeechFilesHere, cx);
        }
    }

    fn download_has_failed(&mut self, problem: DownloadProblem, cx: &mut Context<Self>) {
        log::error!("The speech files could not be fetched: {problem:?}");
        self.take_news_off(cx);
        if let Some(running) = &mut self.running {
            running.speech.offers_files = true;
        }
        self.tell_about_files(&Condition::DownloadFailed(problem), cx);
        self.let_go_of_note(cx);
    }

    fn tell_about_files(&mut self, condition: &Condition, cx: &mut Context<Self>) {
        if let Some(running) = &mut self.running {
            // The news of a download may not get the place, and then the page must
            // not count it as shown.
            if !matches!(condition, Condition::Downloading { .. }) {
                running.page.tell_meanwhile(condition, cx);
                return;
            }
        } else if let Some(note) = self.wanted.as_ref().and_then(|talk| talk.note.upgrade()) {
            self.attach_if_detached(&note, cx);
        }
        let model = ModelChoice::parse(&VoiceSettings::get_global(cx).model);
        tell(&self.view, condition, &model, cx);
    }

    /// The view has nothing to do with a note once the last notice has left it.
    fn attach_if_detached(&self, note: &Entity<Editor>, cx: &mut Context<Self>) {
        if self.view.read(cx).note().is_none() {
            self.attach(note, cx);
        }
    }

    fn take_news_off(&self, cx: &mut Context<Self>) {
        self.view.update(cx, |view, cx| {
            let notice = view.notice.as_ref();
            if notice.is_some_and(|strip| strip.notice.progress.is_some()) {
                view.show_notice(None, cx);
            }
        });
    }

    /// The news that was put away has kept the view on a note without a talk.
    fn let_go_of_note(&self, cx: &mut Context<Self>) {
        self.view.update(cx, |view, cx| {
            if !view.is_talking()
                && view.words.is_none()
                && view.notice.is_none()
                && view.unsent.is_none()
            {
                view.detach(cx);
            }
        });
    }
}

fn any_note_in_front(cx: &mut App) -> Option<Entity<Editor>> {
    let active = cx.active_window();
    active.into_iter().chain(cx.windows()).find_map(|window| {
        let note = window.update(cx, |_, window, cx| {
            let workspace = Workspace::for_window(window, cx)?;
            note_in_front(workspace.read(cx), cx)
        });
        // A window that has gone has no note.
        note.ok().flatten()
    })
}
