use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use editor::{Editor, SelectionEffects};
use gpui::{App, AppContext as _, Entity, Focusable as _, TestAppContext, VisualTestContext};
use markdown_live_preview::{TextPart, ToggleSheet};
use pretty_assertions::assert_eq;
use serde_json::json;
use suzuri_voice::{
    helper::{Helper, HelperEvents, files::SpeechFiles},
    sound::devices::Devices,
};
use suzuri_voice::{
    language::Language,
    partner::{
        FakePartner, Message, MessagePart, ModelChoice, Opening, Partner, PartnerEvent,
        PartnerEvents, Problem, Question, TurnId,
    },
    reply::{At, Piece, Sentence},
    store::{StoredTalk, TalksDb},
    talk::{EndReason, Ending, Notice, Output, SentenceId, Show, State, Turn, WrittenAnswer},
};
use suzuri_voice_helper::protocol::Start;
use util::path;

use super::{Outside, Talking};
use crate::{
    StartedBy, UserRequest, Voice,
    line::LineLook,
    sentences::NoticeAction,
    talk_view,
    tests::{TestDesk, draw, set_user_settings},
    view,
    words::Words,
};

mod covers;
mod place;
mod privacy;
mod sent;
mod speech;

use speech::SpeechStandIn;

const NOTE: &str = "\
# Cooling

The plate cools slowly.

The heat leaves through both faces.

$$
q = h A
$$

The air is still.
";

const BEGAN_AT: i64 = 1_800_000_000;

/// Stands in for the clock on the wall, for `claude` and the way to it, and for
/// speech.
struct StandIn {
    claude_is_there: bool,
    seconds: i64,
    opened: Vec<Opened>,
    speech: SpeechStandIn,
}

#[derive(Clone)]
struct Opened {
    choice: ModelChoice,
    opening: Opening,
    partner: FakePartner,
}

impl Outside for Rc<RefCell<StandIn>> {
    fn claude_is_there(&self) -> bool {
        self.borrow().claude_is_there
    }

    fn open_partner(
        &self,
        choice: &ModelChoice,
        opening: Opening,
        _: &mut App,
    ) -> (Box<dyn Partner>, PartnerEvents) {
        let (partner, events) = FakePartner::new();
        self.borrow_mut().opened.push(Opened {
            choice: choice.clone(),
            opening,
            partner: partner.clone(),
        });
        (Box::new(partner), events)
    }

    fn unix_seconds(&self) -> i64 {
        self.borrow().seconds
    }

    fn speech_program(&self) -> Option<PathBuf> {
        let has_program = self.borrow().speech.has_program;
        has_program.then(|| PathBuf::from("suzuri-voice-helper"))
    }

    fn speech_files(&self) -> SpeechFiles {
        self.borrow().speech.files()
    }

    fn start_helper(
        &self,
        _: &Path,
        start: Start,
        cx: &App,
    ) -> anyhow::Result<(Helper, HelperEvents)> {
        let speech = &mut self.borrow_mut().speech;
        speech.start(start, cx.background_executor())
    }

    fn devices(&self, _: &App) -> Box<dyn Devices> {
        Box::new(self.borrow().speech.devices.clone())
    }
}

struct Desk<'a> {
    desk: TestDesk,
    outside: Rc<RefCell<StandIn>>,
    note: Entity<Editor>,
    cx: &'a mut VisualTestContext,
}

impl Drop for Desk<'_> {
    fn drop(&mut self) {
        // The app of a test can keep hold of the stand-in for good.
        if let Ok(outside) = self.outside.try_borrow() {
            outside.speech.remove_files();
        }
    }
}

impl<'a> Desk<'a> {
    /// Nobody has ever talked here.
    async fn first(cx: &'a mut TestAppContext) -> Self {
        let (desk, cx) = TestDesk::new(cx).await;
        let outside = Rc::new(RefCell::new(StandIn {
            claude_is_there: true,
            seconds: BEGAN_AT,
            opened: Vec::new(),
            speech: SpeechStandIn::new(),
        }));
        cx.update(|_, cx| {
            cx.set_global(db::AppDatabase::test_new());
            crate::run_talks(Rc::new(outside.clone()), cx);
        });
        // It would redraw the note twice a second for as long as a test waits.
        set_user_settings(json!({ "cursor_blink": false }), cx);
        let note = desk.open_text("Cooling.md", NOTE, cx).await;
        Self {
            desk,
            outside,
            note,
            cx,
        }
    }

    /// The student has agreed to what is sent.
    async fn new(cx: &'a mut TestAppContext) -> Self {
        let mut desk = Self::first(cx).await;
        desk.ask_for(UserRequest::Start {
            note: desk.note.clone(),
            by: StartedBy::Writing,
        });
        desk.press(NoticeAction::Agree);
        desk.ask_for(UserRequest::End);
        desk.wait(9);
        desk.outside.borrow_mut().opened.clear();
        desk
    }

    fn ask_for(&mut self, request: UserRequest) {
        self.desk.update_view(self.cx, |_, _, cx| cx.emit(request));
    }

    fn start(&mut self, by: StartedBy) {
        let note = self.note.clone();
        self.ask_for(UserRequest::Start { note, by });
    }

    fn write(&mut self, question: &str) {
        let (note, question) = (self.note.clone(), question.to_string());
        self.desk.update_view(self.cx, |view, _, cx| {
            view.write(&note, question.into(), cx)
        });
    }

    fn press(&mut self, action: NoticeAction) {
        self.desk
            .update_view(self.cx, |view, window, cx| view.press(action, window, cx));
    }

    fn escape(&mut self) {
        self.cx.update(|window, cx| {
            let note = self.note.focus_handle(cx);
            window.focus(&note, cx);
        });
        self.cx.dispatch_action(editor::actions::Cancel);
        self.wait_a_moment();
    }

    /// Until what leaves the page has left it.
    fn wait_a_moment(&mut self) {
        self.cx.executor().advance_clock(Duration::from_millis(500));
        draw(self.cx);
    }

    fn wait(&mut self, seconds: u64) {
        self.outside.borrow_mut().seconds += seconds as i64;
        self.cx
            .executor()
            .advance_clock(Duration::from_secs(seconds));
        draw(self.cx);
    }

    fn sessions(&self) -> usize {
        self.outside.borrow().opened.len()
    }

    fn session(&self) -> Opened {
        let outside = self.outside.borrow();
        outside.opened.last().expect("a session is open").clone()
    }

    /// Whether the driver has let go of a session, which ends its program.
    fn is_dropped(&self, session: usize) -> bool {
        let outside = self.outside.borrow();
        let opened = outside.opened.get(session);
        opened.expect("it was opened").partner.is_only_handle()
    }

    /// Nothing before a session is open, which the first question does.
    fn asked(&self) -> Vec<(TurnId, String)> {
        let opened = self.outside.borrow().opened.last().cloned();
        let asked = opened.map_or(Vec::new(), |opened| opened.partner.asked());
        asked
            .into_iter()
            .map(|(turn, message)| (turn, text_of(&message)))
            .collect()
    }

    /// How many questions were asked in all the sessions there were.
    fn questions(&self) -> usize {
        let outside = self.outside.borrow();
        let opened = outside.opened.iter();
        opened.map(|opened| opened.partner.asked().len()).sum()
    }

    fn event(&mut self, event: PartnerEvent) {
        self.session().partner.send(event);
        draw(self.cx);
    }

    /// The whole answer to the last question.
    fn answer(&mut self, text: &str) {
        let (turn, _) = self.asked().pop().expect("something was asked");
        let text = text.to_string();
        self.event(PartnerEvent::Text { turn, text });
        self.event(PartnerEvent::Done { turn });
    }

    fn fail(&mut self, problem: Problem) {
        let (turn, _) = self.asked().pop().expect("something was asked");
        let turn = Some(turn);
        self.event(PartnerEvent::Failed { turn, problem });
    }

    fn words(&mut self) -> Option<Words> {
        self.desk.view.read_with(self.cx, |view, _| {
            Some(view.words.as_ref()?.words().clone())
        })
    }

    fn sentence(&mut self) -> Option<String> {
        self.words().map(|words| plain(&words.sentence))
    }

    fn notice(&mut self) -> Option<String> {
        self.desk.view.read_with(self.cx, |view, _| {
            Some(view.notice.as_ref()?.notice.sentence.to_string())
        })
    }

    fn detail(&mut self) -> Option<String> {
        self.desk.view.read_with(self.cx, |view, _| {
            let detail = view
                .unsent
                .as_ref()
                .or(view.notice.as_ref())?
                .notice
                .detail
                .clone()?;
            Some(detail.to_string())
        })
    }

    /// What the line lies beside.
    fn beside(&mut self) -> String {
        let note = self.note.clone();
        self.desk.view.update(self.cx, |view, cx| {
            let thing = view.this(cx).expect("there is something to talk about");
            let snapshot = note.read(cx).buffer().read(cx).snapshot(cx);
            snapshot.text_for_range(thing.range).collect()
        })
    }

    /// What is in the field for a question when it opens.
    fn draft(&mut self) -> String {
        let note = self.note.clone();
        self.desk
            .view
            .read_with(self.cx, |view, cx| view.draft(&note, cx))
    }

    fn is_talking(&mut self) -> bool {
        self.desk
            .view
            .read_with(self.cx, |view, _| view.is_talking())
    }

    fn driver(&mut self) -> Entity<Talking> {
        self.cx.read(|cx| {
            let driver = cx.global::<Voice>().talking.clone();
            driver.expect("somebody runs the talks")
        })
    }

    fn change(&mut self, from: &str, to: &str) {
        self.note.update(self.cx, |note, cx| {
            let start = note.text(cx).find(from).expect("it is in the note");
            let range = multi_buffer::MultiBufferOffset(start)
                ..multi_buffer::MultiBufferOffset(start + from.len());
            note.edit([(range, to)], cx);
        });
        draw(self.cx);
    }

    fn put_cursor(&mut self, text: &str) {
        self.note.update_in(self.cx, |note, window, cx| {
            let start = note.text(cx).find(text).expect("it is in the note");
            let start = multi_buffer::MultiBufferOffset(start);
            let effects = SelectionEffects::no_scroll();
            note.change_selections(effects, window, cx, |selections| {
                selections.select_ranges([start..start])
            });
        });
        draw(self.cx);
    }

    fn stored(&mut self, name: &str) -> Option<StoredTalk> {
        let path = Path::new(path!("/notes")).join(name);
        self.cx.read(|cx| {
            let database = TalksDb::try_global(cx).expect("there is a database");
            let latest = database.latest(path.to_string_lossy().into_owned());
            latest.expect("the database can be read")
        })
    }
}

fn text_of(message: &Message) -> String {
    let texts = message.parts.iter().map(|part| match part {
        MessagePart::Text(text) => text.as_str(),
        MessagePart::Picture(_) => "(picture)",
    });
    texts.collect::<Vec<_>>().join("\n")
}

fn plain(parts: &[TextPart]) -> String {
    let texts = parts.iter().map(|part| match part {
        TextPart::Text(text) | TextPart::Formula(text) => text.as_ref(),
    });
    texts.collect()
}

fn questions(stored: Option<StoredTalk>) -> Vec<String> {
    let turns = stored.map(|talk| talk.turns).unwrap_or_default();
    turns.into_iter().map(|turn| turn.question).collect()
}

#[gpui::test]
async fn test_a_written_question_is_answered_on_the_page(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.write("Where does it go?");
    assert_eq!(desk.sessions(), 1);
    let session = desk.session();
    let opening = text_of(&session.opening.message);
    assert!(opening.contains("The plate cools slowly."), "{opening}");
    assert_eq!(session.choice, ModelChoice::ClaudeByLength);
    desk.event(PartnerEvent::Ready);
    let asked = desk.asked();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].1.ends_with("Where does it go?"), "{asked:?}");
    let said = [TextPart::Text("Where does it go?".into())];
    assert_eq!(desk.words().expect("the question is shown").said, said);
    assert!(desk.is_talking());

    desk.answer("@at 5\n@write $q = h A$\nIt leaves [[q|q]] twice.\nThe air takes it.\n");
    let words = desk.words().expect("the answer is shown");
    assert_eq!(words.said, said);
    assert_eq!(
        words.sentence,
        [
            TextPart::Text("It leaves ".into()),
            TextPart::Formula("q".into()),
            TextPart::Text(" twice.".into()),
            TextPart::Text(" ".into()),
            TextPart::Text("The air takes it.".into()),
        ]
    );
    assert_eq!(words.formulas, ["q = h A"]);
    assert!(words.stays && !words.cut);
    assert_eq!(desk.beside(), "The heat leaves through both faces.");

    let stored = desk.stored("Cooling.md").expect("the talk is stored");
    assert_eq!(stored.turns.len(), 1);
    assert_eq!(stored.turns[0].question, "Where does it go?");
    assert_eq!(stored.turns[0].answer.len(), 2);
    assert!(stored.turns[0].typed);

    // The answer stays, and what "this" is belongs to the student again.
    desk.wait(60);
    assert!(desk.sentence().is_some());
    desk.write("And this?");
    let (_, second) = desk.asked().pop().expect("it was asked");
    assert!(second.contains("Beside: line 1."), "{second}");
}

#[gpui::test]
async fn test_a_question_before_the_note_is_read_waits_and_is_asked_once(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let note = desk.note.clone();
    let view = desk.desk.view.clone();
    // Both are on their way before anybody has acted on the first one.
    view.update(desk.cx, |view, cx| {
        view.write(&note, "Why?".into(), cx);
        view.write(&note, "Does it stop?".into(), cx);
    });
    assert!(desk.is_talking());
    assert_eq!(desk.sessions(), 0, "the note is still being read");
    draw(desk.cx);

    assert_eq!(desk.sessions(), 1);
    let asked = desk.asked();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].1.ends_with("Why? Does it stop?"), "{asked:?}");
    assert!(
        !asked[0].1.contains("replaces"),
        "the model knows of no question before: {asked:?}"
    );
}

#[gpui::test]
async fn test_a_change_survives_a_lost_question(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.write("Why?");
    desk.answer("Because.\n");
    desk.change("slowly", "fast");
    desk.write("And now?");
    let (first, message) = desk.asked().pop().expect("it was asked");
    assert!(message.contains("The plate cools fast."), "{message}");
    desk.fail(Problem::Offline);
    let offline = desk.notice().expect("it is said");
    assert!(offline.starts_with("No internet."), "{offline}");

    desk.wait(5);
    let (second, message) = desk.asked().pop().expect("it was asked");
    assert!(second > first);
    assert!(message.contains("The plate cools fast."), "{message}");
    assert!(message.ends_with("And now?"), "{message}");
    assert_eq!(desk.sessions(), 1);
}

#[gpui::test]
async fn test_an_edit_goes_with_the_next_question_only(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.write("Why?");
    desk.answer("Because.\n");
    desk.change("slowly", "fast");
    let mut messages = Vec::new();
    for question in ["And now?", "And then?"] {
        desk.write(question);
        messages.extend(desk.asked().pop());
        desk.answer("Yes.\n");
    }
    assert!(messages[0].1.contains("The plate cools fast."));
    assert!(!messages[1].1.contains("The plate cools fast."));
}

#[gpui::test]
async fn test_a_place_under_the_sheet_or_gone_leaves_the_line(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.write("Why?");
    desk.answer("@at 5\nIt leaves there.\n");
    assert_eq!(desk.beside(), "The heat leaves through both faces.");

    // It stays beside what was asked about, which is where the cursor is.
    desk.write("And there?");
    desk.answer("@at Other 5\nThat is another note.\n");
    assert_eq!(desk.beside(), "# Cooling");
    desk.write("And there?");
    desk.answer("@at 400\nThat is nowhere.\n");
    assert_eq!(desk.beside(), "# Cooling");
    desk.change("The air is still.", "");
    desk.write("And there?");
    desk.answer("@at 11\nThat is gone.\n");
    assert_eq!(desk.beside(), "# Cooling");

    desk.write("And there?");
    desk.answer("@at 8\nIt is a product.\n");
    assert!(desk.beside().contains("q = h A"));
    desk.cx.dispatch_action(ToggleSheet);
    draw(desk.cx);
    let covered_from = desk.note.update(desk.cx, |note, cx| {
        markdown_live_preview::covered_from(note, cx).expect("the sheet lies there")
    });
    assert!(covered_from.row <= 4, "{covered_from:?}");
    desk.write("And there?");
    desk.answer("@at 5\nIt is covered.\n");
    assert_eq!(desk.beside(), "# Cooling");
}

#[gpui::test]
async fn test_an_answer_without_a_place_is_about_what_was_asked(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.write("Where does it go?");
    desk.answer("@at 5\nIt leaves there.\n");
    assert_eq!(desk.beside(), "The heat leaves through both faces.");

    desk.put_cursor("The air is still.");
    desk.write("What is still air?");
    let (_, message) = desk.asked().pop().expect("it was asked");
    assert!(message.contains("Beside: line 11."), "{message}");
    assert_eq!(desk.beside(), "The air is still.");
    // The student reads on while the answer is on its way.
    desk.put_cursor("The plate cools slowly.");
    desk.answer("Air that nothing moves.\n");
    assert_eq!(look(&mut desk), Some(LineLook::Speaking));
    assert_eq!(desk.beside(), "The air is still.");
}

#[gpui::test]
async fn test_a_talk_goes_on_within_ten_minutes(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.write("Why?");
    desk.answer("Because.\n");
    let first = desk.stored("Cooling.md").expect("the talk is stored");
    desk.ask_for(UserRequest::End);
    desk.outside.borrow_mut().seconds += 599;

    desk.write("Does it stop?");
    let opening = text_of(&desk.session().opening.message);
    assert!(
        opening.contains("Student: Why?\nYou: Because."),
        "{opening}"
    );
    desk.answer("No.\n");
    let second = desk.stored("Cooling.md").expect("the talk is stored");
    assert_eq!((second.id, second.began_at), (first.id, first.began_at));
    assert_eq!(second.last_at, first.last_at + 599);
    assert_eq!(questions(Some(second)), ["Why?", "Does it stop?"]);

    desk.ask_for(UserRequest::End);
    assert_eq!(
        desk.notice().as_deref(),
        Some("One question in under a minute."),
        "those of before do not count"
    );
    desk.outside.borrow_mut().seconds += 601;
    desk.write("Again?");
    let opening = text_of(&desk.session().opening.message);
    assert!(!opening.contains("Student:"), "{opening}");
    desk.answer("Yes.\n");
    let third = desk.stored("Cooling.md").expect("the talk is stored");
    assert_ne!(third.id, first.id);
    assert_eq!(questions(Some(third)), ["Again?"]);
}

#[gpui::test]
async fn test_the_first_talk_says_what_is_sent_before_anything_is_opened(cx: &mut TestAppContext) {
    let mut desk = Desk::first(cx).await;
    desk.write("Why?");
    let what_is_sent =
        "Claude gets your words, this note with its figures, and the notes it links to.";
    assert_eq!(desk.notice().as_deref(), Some(what_is_sent));
    assert_eq!(desk.sessions(), 0);
    assert!(!desk.is_talking());

    // The second one does not take the place of the first.
    desk.write("Does it stop?");
    assert_eq!(desk.notice().as_deref(), Some(what_is_sent));
    assert_eq!(desk.sessions(), 0);
    desk.press(NoticeAction::Agree);
    assert!(desk.is_talking());
    let asked = desk.asked();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].1.ends_with("Why? Does it stop?"), "{asked:?}");

    // It is said once.
    desk.ask_for(UserRequest::End);
    desk.write("Again?");
    assert_eq!(desk.sessions(), 2);
    let told = desk.cx.update(|_, cx| {
        cx.remove_global::<Voice>();
        crate::init_page(cx);
        crate::run_talks(Rc::new(desk.outside.clone()), cx);
        talk_view(cx).expect("the voice is set up")
    });
    desk.desk.view = told;
    desk.write("After a restart?");
    assert_eq!(desk.sessions(), 3);

    // Another one that gets it is another matter.
    desk.ask_for(UserRequest::End);
    set_user_settings(
        json!({ "cursor_blink": false, "voice": { "model": "ollama/qwen3:8b" } }),
        desk.cx,
    );
    desk.write("And you?");
    let notice = desk.notice().expect("it is said again");
    assert!(notice.starts_with("qwen3:8b gets your words"), "{notice}");
    assert_eq!(desk.sessions(), 3);
}

#[gpui::test]
async fn test_a_question_is_not_sent_unasked(cx: &mut TestAppContext) {
    let mut desk = Desk::first(cx).await;
    desk.write("A secret?");
    desk.press(NoticeAction::NotNow);
    desk.wait_a_moment();
    assert_eq!(desk.notice(), None, "there was no talk to look back on");
    assert_eq!(desk.cx.debug_bounds(view::PAGE), None);

    desk.write("Another secret?");
    desk.escape();
    assert_eq!(desk.notice(), None);
    assert_eq!(desk.cx.debug_bounds(view::PAGE), None);
    desk.write("Why?");
    desk.press(NoticeAction::Agree);
    let asked = desk.asked();
    assert_eq!(asked.len(), 1);
    assert!(!asked[0].1.contains("secret"), "{asked:?}");
    assert!(asked[0].1.ends_with("Why?"), "{asked:?}");
}

#[gpui::test]
async fn test_a_question_that_is_not_answered_is_in_the_field_again(cx: &mut TestAppContext) {
    let mut desk = Desk::first(cx).await;
    desk.write("Why?");
    assert_eq!(desk.draft(), "");
    desk.press(NoticeAction::NotNow);
    assert_eq!(desk.draft(), "Why?");
    desk.wait_a_moment();
    desk.write("Where to?");
    desk.escape();
    assert_eq!(desk.draft(), "Where to?");

    desk.write("Where to?");
    desk.press(NoticeAction::Agree);
    desk.fail(Problem::Busy);
    assert_eq!(desk.draft(), "Where to?");
    desk.write("Where to?");
    desk.answer("Into the air.\n");
    assert_eq!(desk.draft(), "", "it was answered");

    // Two that were written one after the other are asked as one.
    desk.write("Why?");
    desk.write("Does it stop?");
    desk.fail(Problem::Limit { until: None });
    assert_eq!(desk.draft(), "Why? Does it stop?");

    // What the student has begun to write since comes first.
    desk.write("And then?");
    let note = desk.note.clone();
    desk.desk.update_view(desk.cx, |view, _, cx| {
        view.keep_draft(&note, "Or".into(), cx)
    });
    desk.ask_for(UserRequest::End);
    assert_eq!(desk.draft(), "Or");
    desk.write("And then?");
    desk.ask_for(UserRequest::End);
    assert_eq!(desk.draft(), "And then?");
}

#[gpui::test]
async fn test_a_question_that_is_not_answered_goes_back_to_its_note(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let first = desk.note.clone();
    desk.write("Why?");
    let text = "# Heating\n\nThe plate heats.\n";
    desk.note = desk.desk.open_text("Heating.md", text, desk.cx).await;
    desk.write("How fast?");
    assert_eq!(desk.draft(), "");
    desk.fail(Problem::Busy);
    assert_eq!(desk.draft(), "How fast?");
    desk.note = first;
    assert_eq!(desk.draft(), "Why?");
}

#[gpui::test]
async fn test_an_open_field_gets_the_question_back(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.write("Why?");
    desk.cx.dispatch_action(crate::WriteQuestion);
    draw(desk.cx);
    desk.fail(Problem::Busy);
    desk.cx.simulate_input(" Really?");
    assert_eq!(desk.draft(), "Why? Really?");
}

#[gpui::test]
async fn test_the_first_talk_with_reduced_motion(cx: &mut TestAppContext) {
    let mut desk = Desk::first(cx).await;
    desk.cx.update(|_, cx| cx.set_reduce_motion(true));
    desk.write("Why?");
    // The notice is gone at once, and the note with it.
    desk.press(NoticeAction::Agree);
    desk.answer("Because.\n");
    assert_eq!(desk.sentence().as_deref(), Some("Because."));
    assert!(desk.cx.debug_bounds(view::PAGE).is_some());
}

#[gpui::test]
async fn test_a_place_in_a_callout(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let note = "First.\n\n> [!note] Remember\n> The rod is long.\n>\n> The plate is wide.\n";
    desk.note = desk.desk.open_text("Callout.md", note, desk.cx).await;
    desk.write("Where?");
    desk.answer("@at 6\nThere.\n");
    assert_eq!(desk.beside(), "The plate is wide.");
}

#[gpui::test]
async fn the_page_says_whether_the_microphone_is_open_in_every_state(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.write("Which way does heat flow?");
    use crate::view::{
        Microphone::{Off, On},
        Status::*,
    };
    for (status, mic, activity) in [
        (Listening, "Mic on", "Listening"),
        (Hearing, "Mic on", "Speech detected"),
        (Thinking(On), "Mic on", "Thinking"),
        (Speaking(On), "Mic on", "Speaking"),
        (NoAudio(On), "Mic on", "No audio"),
        (InWriting, "Mic off", "In writing"),
        (WrittenAnswer, "Mic off", "Written answer"),
        (Thinking(Off), "Mic off", "Thinking"),
        (NoAudio(Off), "Mic off", "No audio"),
        (Paused, "Mic off", "Paused"),
        (NeedsAttention, "Mic off", "Needs attention"),
    ] {
        desk.desk
            .view
            .update(desk.cx, |view, cx| view.set_status(status, cx));
        draw(desk.cx);
        for label in ["Mic on", "Mic off", "No microphone"] {
            assert_eq!(
                desk.cx.debug_bounds(label).is_some(),
                mic == label,
                "{mic} · {activity}"
            );
        }
        assert!(
            desk.cx.debug_bounds(activity).is_some(),
            "{mic} · {activity}"
        );
    }
}

#[gpui::test]
async fn test_shift_twice_offers_writing_without_the_speech_program(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.start(StartedBy::Voice);
    assert_eq!(
        desk.notice().as_deref(),
        Some("This version cannot listen or speak. You can write your question.")
    );
    assert!(!desk.is_talking());
    assert_eq!(desk.sessions(), 0);
    assert_eq!(look(&mut desk), None);

    desk.write("Why?");
    assert_eq!(desk.asked().len(), 1);
    assert_eq!(look(&mut desk), Some(LineLook::Thinking));
    desk.answer("Because.\n");
    assert!(desk.cx.debug_bounds("Mic off").is_some());
    assert!(desk.cx.debug_bounds("Written answer").is_some());
    // The line is there for what the answer is about, and hears nothing.
    assert_eq!(look(&mut desk), Some(LineLook::Speaking));
    desk.ask_for(UserRequest::Quiet(true));
    desk.ask_for(UserRequest::Quiet(false));
    assert_eq!(look(&mut desk), Some(LineLook::Speaking));
    desk.press(NoticeAction::Download);
    let notice = desk.notice().expect("it is said");
    assert!(notice.starts_with("This version cannot"), "{notice}");
    assert!(desk.is_talking());
}

fn look(desk: &mut Desk) -> Option<LineLook> {
    let view = &desk.desk.view;
    view.read_with(desk.cx, |view, _| view.look())
}

#[gpui::test]
async fn test_without_claude_code_nothing_is_opened(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.outside.borrow_mut().claude_is_there = false;
    desk.write("Why?");
    let notice = desk.notice().expect("it is said");
    assert_eq!(notice, "Talking needs Claude Code on this computer.");
    assert_eq!(desk.sessions(), 0);

    // It has been installed, and the question still stands.
    desk.outside.borrow_mut().claude_is_there = true;
    desk.write("Does it stop?");
    let asked = desk.asked();
    assert!(asked[0].1.ends_with("Why? Does it stop?"), "{asked:?}");
}

#[gpui::test]
async fn test_what_was_read_is_said_unless_a_question_came_first(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.start(StartedBy::Writing);
    assert_eq!(
        desk.notice().as_deref(),
        Some("I have Cooling open. What are you looking at?")
    );
    assert_eq!(look(&mut desk), None);
    desk.ask_for(UserRequest::End);
    desk.write("Why?");
    assert_eq!(desk.notice(), None);
}

#[gpui::test]
async fn test_every_output_is_carried_out(cx: &mut TestAppContext) {
    let sentence = Sentence {
        pieces: vec![Piece::Words("It leaves there.".into())],
        ..Sentence::default()
    };
    let turn = Turn {
        question: "Why?".into(),
        typed: true,
        answer: vec![sentence.clone()],
        cut: false,
    };
    let mut desk = Desk::new(cx).await;
    desk.start(StartedBy::Writing);
    let outputs = [
        Output::Listen(Language::French),
        Output::Microphone(false),
        Output::GoesOn,
        Output::Say {
            id: SentenceId(1),
            sentence: sentence.clone(),
            language: Language::English,
        },
        Output::StopSound,
        Output::Open,
        Output::Ask {
            turn: TurnId(1),
            question: Question {
                text: "Why?".into(),
                typed: true,
                replaces: false,
                heard: None,
            },
        },
        // Only a session that has received a question knows the line numbers.
        Output::MoveLine(At {
            note: None,
            line: "5".parse().expect("the label of a line"),
            area: None,
        }),
        Output::StopPartner,
        Output::Open,
        Output::Show(Show::Question("Why?".into())),
        Output::Show(Show::Sentence(sentence.clone())),
        Output::Show(Show::Cut(sentence.clone())),
        Output::Show(Show::Cut(Sentence::default())),
        Output::Show(Show::Notice(Notice::Busy)),
        Output::Show(Show::BrokenOff(sentence.clone())),
        Output::Show(Show::Answer(WrittenAnswer {
            question: "And why?".into(),
            sentences: vec![sentence.clone(), sentence.clone()],
            broke_off: false,
        })),
        Output::Show(Show::Nothing),
        Output::Keep(turn),
        Output::Quiet(true),
        Output::End(Ending {
            reason: EndReason::Asked,
            questions: 1,
            lasted: Duration::from_secs(60),
            not_sent: Vec::new(),
            still_recognising: false,
        }),
    ];
    for output in outputs {
        let driver = desk.driver();
        driver.update(desk.cx, |driver, cx| driver.carry_out(output.clone(), cx));
        desk.wait_a_moment();
        let sessions = desk.sessions();
        let story = format!("{output:?}");
        match output {
            // Without speech there is nothing that could be done.
            Output::Listen(_) | Output::GoesOn | Output::Say { .. } | Output::StopSound => {}
            Output::Microphone(_) => assert_eq!(look(&mut desk), None, "{story}"),
            Output::Open => {
                // The next one gets the note with its first question.
                assert_eq!(sessions, desk.questions(), "{story}");
                assert!((0..sessions).all(|session| desk.is_dropped(session)));
            }
            Output::Ask { turn, question } => {
                let (asked, text) = desk.asked().pop().expect("it was asked");
                assert_eq!(asked, turn);
                assert!(text.ends_with(&question.text), "{text}");
            }
            Output::StopPartner => assert_eq!(desk.session().partner.stops(), 1),
            Output::MoveLine(_) => {
                desk.desk.update_view(desk.cx, |view, _, cx| {
                    view.set_look(Some(LineLook::Speaking), cx)
                });
                assert_eq!(desk.beside(), "The heat leaves through both faces.");
            }
            Output::Show(show) => {
                let (words, notice) = (desk.words(), desk.notice());
                let sentence = words.as_ref().map(|words| plain(&words.sentence));
                match show {
                    Show::Question(question) => {
                        assert_eq!(words.map(|words| plain(&words.said)), Some(question));
                    }
                    Show::Sentence(_) => {
                        assert_eq!(sentence.as_deref(), Some("It leaves there."));
                    }
                    Show::Cut(part) => {
                        let words = words.expect("the part is shown");
                        let dash = if part.pieces.is_empty() { "" } else { " —" };
                        assert!(words.cut);
                        assert_eq!(plain(&words.said), "Why?");
                        assert_eq!(sentence, Some(format!("{}{dash}", part.spoken())));
                    }
                    Show::BrokenOff(_) => {
                        let text = "It leaves there. — The answer broke off. Ask again.";
                        assert_eq!(sentence.as_deref(), Some(text));
                        assert!(!words.expect("the part is shown").stays);
                    }
                    Show::Answer(answer) => {
                        let both = "It leaves there. It leaves there.";
                        assert_eq!(sentence.as_deref(), Some(both));
                        let words = words.expect("the answer is shown");
                        assert_eq!(plain(&words.said), answer.question);
                        assert!(words.stays);
                    }
                    Show::Notice(_) => {
                        let busy = "Claude is busy. Ask again in a moment.";
                        assert_eq!(notice.as_deref(), Some(busy));
                    }
                    Show::Nothing => assert!(words.is_none() && notice.is_none()),
                }
            }
            Output::Keep(_) => {
                assert_eq!(questions(desk.stored("Cooling.md")), ["Why?"]);
            }
            Output::Quiet(quiet) => {
                assert_eq!(
                    crate::tests::stored_quiet(&desk.desk, desk.cx).await,
                    Some(quiet)
                );
            }
            Output::End(_) => {
                assert!(!desk.is_talking());
                let notice = desk.notice();
                assert_eq!(notice.as_deref(), Some("One question in one minute."));
            }
        }
    }
}

#[gpui::test]
async fn test_nothing_runs_after_the_end(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.write("Why?");
    desk.answer("Because.\n");
    desk.ask_for(UserRequest::End);
    assert!(desk.is_dropped(0));
    assert!(!desk.is_talking());
    let driver = desk.driver();
    assert!(driver.read_with(desk.cx, |driver, _| driver.running.is_none()));

    desk.wait(9);
    desk.wait_a_moment();
    assert_eq!(desk.notice(), None);
    assert_eq!(desk.cx.debug_bounds(view::PAGE), None);
    desk.cx.update(|window, cx| {
        window.simulate_next_frame(cx);
        window.draw(cx).clear(cx);
    });
    let frames = desk.cx.update(|window, cx| {
        let frames = window.simulate_next_frame(cx);
        window.draw(cx).clear(cx);
        frames
    });
    assert_eq!(frames, 0);
}

#[gpui::test]
async fn test_a_talk_ends_by_itself(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.write("Why?");
    desk.answer("Because.\n");
    desk.wait(599);
    assert!(desk.is_talking());
    desk.wait(1);
    assert!(!desk.is_talking());
    assert_eq!(
        desk.notice().as_deref(),
        Some("One question in ten minutes.")
    );
}

#[gpui::test]
async fn test_dropping_the_driver_ends_the_model(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.write("Why?");
    assert!(!desk.is_dropped(0));
    desk.cx.update(|_, cx| {
        cx.remove_global::<Voice>();
    });
    desk.cx.run_until_parked();
    assert!(desk.is_dropped(0));
}

#[gpui::test]
async fn test_an_unsaved_note_can_be_talked_about_and_is_not_kept(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let project = desk
        .desk
        .workspace
        .read_with(desk.cx, |workspace, _| workspace.project().clone());
    let buffer = project
        .update(desk.cx, |project, cx| {
            project.create_buffer(Some(language::markdown_lang()), false, cx)
        })
        .await
        .expect("a note without a file");
    buffer.update(desk.cx, |buffer, cx| {
        buffer.edit([(0..0, "The rod is long.")], None, cx)
    });
    let note = desk
        .desk
        .workspace
        .update_in(desk.cx, |workspace, window, cx| {
            let note = cx.new(|cx| Editor::for_buffer(buffer, Some(project), window, cx));
            workspace.add_item_to_active_pane(Box::new(note.clone()), None, true, window, cx);
            note
        });
    draw(desk.cx);
    desk.note = note;
    desk.write("How long?");
    let opening = text_of(&desk.session().opening.message);
    assert!(opening.contains("The rod is long."), "{opening}");
    desk.answer("Very long.\n");
    assert_eq!(desk.sentence().as_deref(), Some("Very long."));
    let count = desk.cx.read(|cx| {
        let database = TalksDb::try_global(cx).expect("there is a database");
        let mut count = database
            .select_row::<i64>("SELECT COUNT(*) FROM suzuri_talks")
            .expect("a statement");
        count().expect("the database can be read")
    });
    assert_eq!(count, Some(0));
}

#[gpui::test]
async fn test_deleting_all_talks_ends_the_one_going_on(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.write("Why?");
    desk.answer("Because.\n");
    assert!(desk.stored("Cooling.md").is_some());
    desk.write("Does it stop?");

    desk.cx.update(|_, cx| crate::delete_all_talks(cx));
    draw(desk.cx);
    assert!(!desk.is_talking());
    assert!(desk.is_dropped(0));
    assert_eq!(desk.stored("Cooling.md"), None);
    desk.write("Again?");
    let opening = text_of(&desk.session().opening.message);
    assert!(!opening.contains("Student:"), "{opening}");
}

#[gpui::test]
async fn test_a_talk_moves_to_another_note(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.write("Why?");
    desk.answer("Because.\n");
    desk.note = desk.desk.open("Other.md", desk.cx).await;
    desk.write("How long?");
    assert_eq!(desk.sessions(), 2);
    assert!(desk.is_dropped(0));
    let opening = text_of(&desk.session().opening.message);
    assert!(opening.contains("The rod is long."), "{opening}");
    assert!(!opening.contains("Because."), "{opening}");
    desk.answer("Very long.\n");
    assert_eq!(questions(desk.stored("Cooling.md")), ["Why?"]);
    assert_eq!(questions(desk.stored("Other.md")), ["How long?"]);
    let ids = ["Cooling.md", "Other.md"].map(|name| desk.stored(name).map(|talk| talk.id));
    assert_ne!(ids[0], ids[1], "both began in the same second");
}

#[gpui::test]
async fn test_a_session_that_failed_is_dropped(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.write("Why?");
    let turn = None;
    let problem = Problem::SignedOut;
    desk.event(PartnerEvent::Failed { turn, problem });
    let notice = desk.notice().expect("it is said");
    assert_eq!(notice, "Sign in to Claude to talk about this page.");
    assert!(desk.is_dropped(0));
    assert_eq!(look(&mut desk), None);

    // What is asked now opens another one, and nothing of the first is lost.
    desk.write("Does it stop?");
    assert_eq!(desk.sessions(), 2);
    let asked = desk.asked();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].1.ends_with("Why? Does it stop?"), "{asked:?}");

    // The same in the middle of a talk.
    desk.answer("Because.\n");
    desk.write("Really?");
    desk.fail(Problem::SignedOut);
    assert!(desk.is_dropped(1));
}

#[gpui::test]
async fn test_what_came_before_a_session_failed_has_its_place(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let failures = [
        (Problem::Stopped, 5, "The heat leaves through both faces."),
        (Problem::SignedOut, 11, "The air is still."),
    ];
    for (session, (problem, line, place)) in failures.into_iter().enumerate() {
        desk.write("Where does it go?");
        let (turn, _) = desk.asked().pop().expect("it was asked");
        let text = format!("@at {line}\nIt leaves there.\nThe air");
        desk.event(PartnerEvent::Text { turn, text });
        let turn = None;
        desk.event(PartnerEvent::Failed { turn, problem });
        assert!(desk.is_dropped(session));
        let stored = questions(desk.stored("Cooling.md"));
        assert_eq!(stored.len(), session + 1, "what came was the answer");
        // With a notice there is no line, but the place is known.
        desk.desk.update_view(desk.cx, |view, _, cx| {
            view.set_look(Some(LineLook::Speaking), cx)
        });
        assert_eq!(desk.beside(), place);
    }
}

#[gpui::test]
async fn test_nothing_of_an_old_session_arrives(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.write("Why?");
    let first = desk.session().partner;
    let (turn, _) = desk.asked().pop().expect("it was asked");
    // All of these are there before the first of them is looked at.
    let problem = Problem::Stopped;
    first.send(PartnerEvent::Failed {
        turn: None,
        problem,
    });
    for turn in [turn, TurnId(turn.0 + 1)] {
        let text = "From the grave.\n".to_string();
        first.send(PartnerEvent::Text { turn, text });
        first.send(PartnerEvent::Done { turn });
    }
    draw(desk.cx);
    assert_eq!(desk.sessions(), 2);
    let asked = desk.asked();
    assert_eq!(asked.len(), 1, "it was asked again by itself");
    assert_eq!(desk.sentence().as_deref(), Some(""));
    desk.answer("Because.\n");
    assert_eq!(desk.sentence().as_deref(), Some("Because."));
}

#[gpui::test]
async fn test_a_question_put_away_stays_away(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.write("Why?");
    assert!(desk.words().is_some());
    desk.escape();
    assert_eq!(desk.words(), None);
    let (turn, _) = desk.asked().pop().expect("it was asked");
    let problem = Problem::Busy;
    let turn = Some(turn);
    desk.event(PartnerEvent::Waiting { turn, problem });
    assert!(desk.notice().is_some());
    desk.event(PartnerEvent::Ready);
    desk.wait_a_moment();
    assert_eq!((desk.words(), desk.notice()), (None, None));
    desk.ask_for(UserRequest::Pause);
    desk.ask_for(UserRequest::Resume);
    assert_eq!(desk.words(), None);

    desk.answer("Because.\n");
    assert_eq!(desk.sentence().as_deref(), Some("Because."));
    desk.write("Why?");
    assert!(desk.words().is_some(), "it was asked anew");
    desk.ask_for(UserRequest::Pause);
    desk.wait_a_moment();
    assert!(desk.words().is_none());
    desk.ask_for(UserRequest::Resume);
    let words = desk.words().expect("the question comes back");
    assert_eq!(plain(&words.said), "Why?");
}

#[gpui::test]
async fn test_an_answer_put_away_stays_away(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.write("Why?");
    desk.answer("@write $q$\nBecause.\n");
    desk.ask_for(UserRequest::Quiet(true));
    let quiet = desk.notice();
    assert_eq!(quiet.as_deref(), Some("Quiet: writing, not speaking."));
    desk.wait(7);
    assert_eq!(desk.sentence().as_deref(), Some("Because."));

    desk.escape();
    assert_eq!(desk.words(), None);
    desk.ask_for(UserRequest::Quiet(false));
    desk.wait(7);
    assert_eq!(desk.words(), None);
}

#[gpui::test]
async fn test_the_line_leaves_with_an_answer_put_away(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.write("Why?");
    desk.answer("Because.\n");
    assert_eq!(look(&mut desk), Some(LineLook::Speaking));
    desk.escape();
    assert_eq!((desk.words(), look(&mut desk)), (None, None));
    assert!(desk.is_talking());

    // The talk shows the answer again, and the page does not.
    desk.ask_for(UserRequest::Pause);
    desk.ask_for(UserRequest::Resume);
    assert_eq!((desk.words(), look(&mut desk)), (None, None));

    desk.write("Why?");
    assert_eq!(look(&mut desk), Some(LineLook::Thinking));
    desk.answer("Because.\n");
    assert_eq!(desk.sentence().as_deref(), Some("Because."));
    assert_eq!(look(&mut desk), Some(LineLook::Speaking));
}

#[gpui::test]
async fn test_another_model_is_named_and_given_time(cx: &mut TestAppContext) {
    let mut desk = Desk::first(cx).await;
    desk.outside.borrow_mut().claude_is_there = false;
    set_user_settings(
        json!({ "cursor_blink": false, "voice": { "model": "ollama/qwen3:8b" } }),
        desk.cx,
    );
    desk.write("Why?");
    desk.press(NoticeAction::Agree);
    assert_eq!(desk.session().choice, ModelChoice::parse("ollama/qwen3:8b"));
    desk.wait(119);
    assert!(desk.words().is_some() && desk.notice().is_none());
    desk.wait(1);
    assert_eq!(desk.notice().as_deref(), Some("No answer came. Ask again."));
    assert_eq!(desk.session().partner.stops(), 1);
    desk.write("Why not?");
    desk.fail(Problem::Busy);
    let notice = desk.notice();
    assert_eq!(
        notice.as_deref(),
        Some("qwen3:8b is busy. Ask again in a moment.")
    );
}

#[gpui::test]
async fn test_the_talk_ends_with_its_note(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.write("Why?");
    let driver = desk.driver();
    let state = driver.read_with(desk.cx, |driver, _| {
        driver.running.as_ref().map(|running| running.talk.state())
    });
    assert_eq!(state, Some(State::Thinking));
    set_user_settings(json!({ "disable_ai": true }), desk.cx);
    assert!(desk.is_dropped(0));
    assert!(driver.read_with(desk.cx, |driver, _| driver.running.is_none()));
    assert_eq!((desk.words(), desk.notice()), (None, None));

    set_user_settings(json!({}), desk.cx);
    desk.write("Again?");
    assert!(!desk.is_dropped(1));
    let pane = desk.active_pane();
    desk.close_tab(&pane).await;
    assert!(desk.is_dropped(1));
}

/// Its first question is what an exam asks, and its step what a sheet covers.
const EXAM: &str = "\
# Beam

A beam rests on two walls.

## Question 1

What holds the beam up?

### Answer

The walls hold namely-1 it up.

## Question 2

How long is it?

**Step 1, measure it.** Take a rule.

It is namely-2 long.
";

/// A note that is being read, with a talk about it already going on.
async fn talk_about_the_beam(cx: &mut TestAppContext) -> Desk<'_> {
    let mut desk = Desk::new(cx).await;
    desk.cx.update(|_, cx| {
        let keys = settings::KeymapFile::load_asset_allow_partial_failure(
            settings::DEFAULT_KEYMAP_PATH,
            cx,
        );
        cx.bind_keys(keys.expect("the shipped keys are read"));
    });
    desk.note = desk.desk.open_text("Beam.md", EXAM, desk.cx).await;
    desk.cx
        .dispatch_action(markdown_live_preview::reading::ToggleReadingMode);
    for _ in 0..6 {
        draw(desk.cx);
    }
    desk.write("Why?");
    desk.answer("Because.\n");
    desk
}

/// The row that `text` stands on.
fn row_of(text: &str) -> u32 {
    let before = EXAM.split(text).next().expect("it is in the note");
    before.matches('\n').count() as u32
}

#[gpui::test]
async fn test_an_exam_keeps_the_question_from_the_partner(cx: &mut TestAppContext) {
    let mut desk = talk_about_the_beam(cx).await;
    desk.cx.dispatch_action(suzuri_clock::AnExam);
    draw(desk.cx);
    desk.cx.simulate_keystrokes("enter");
    for _ in 0..6 {
        draw(desk.cx);
    }
    let note = desk.note.clone();
    let kept = desk.cx.update(|_, cx| {
        note.update(cx, |note, cx| {
            crate::covers::rows_kept_from_view(note, cx.entity_id(), cx)
        })
    });
    let is_kept = |row: u32| kept.iter().any(|kept| kept.contains(&row));
    assert!(
        is_kept(row_of("namely-1")) && is_kept(row_of("namely-2")),
        "{kept:?}"
    );
    assert!(!is_kept(row_of("What holds")), "{kept:?}");
    let on_screen = desk.cx.update(|_, cx| {
        note.update(cx, |note, cx| {
            crate::gather::note_view(note, None, cx).situation.on_screen
        })
    });
    let on_screen = on_screen.expect("the question shows");
    assert!(
        !is_kept(*on_screen.start()) && !is_kept(*on_screen.end()),
        "{on_screen:?}"
    );
    desk.ask_for(UserRequest::End);
    desk.write("And now?");
    assert_eq!(desk.sessions(), 1);
    assert_eq!(desk.questions(), 1);
}

/// Asks, and returns what was sent. Then has the line pointed at what is kept, which it must not.
fn ask_about_what_is_kept(desk: &mut Desk, kept: &str) -> String {
    desk.write("And now?");
    let (_, message) = desk.asked().pop().expect("it was asked");
    let row = row_of(kept);
    desk.answer(&format!("@at {}\nIt is kept from you.\n", row + 1));
    let beside = desk.beside();
    assert!(!beside.contains(kept), "it points at {beside:?}");
    message
}

#[gpui::test]
async fn test_what_the_covers_of_a_sheet_keep_is_covered_for_the_partner(cx: &mut TestAppContext) {
    let mut desk = talk_about_the_beam(cx).await;
    desk.put_cursor("Step 1");
    desk.cx.dispatch_action(suzuri_paper::CoverThisStep);
    for _ in 0..6 {
        draw(desk.cx);
    }
    let note = desk.note.clone();
    assert!(
        note.read_with(
            desk.cx,
            |note, _| markdown_live_preview::is_partly_off_page(note)
        ),
        "a cover lies there"
    );
    let message = ask_about_what_is_kept(&mut desk, "namely-2");
    let step = row_of("Step 1") + 1;
    let covered = format!("Covered: lines {step} to {}.", row_of("namely-2") + 1);
    assert!(message.contains(&covered), "{message}");
    assert!(!message.contains("namely-2"), "{message}");
    assert_eq!((desk.sessions(), desk.questions()), (1, 2));
}

#[gpui::test]
async fn an_exam_blocks_an_existing_talk(cx: &mut TestAppContext) {
    let mut desk = talk_about_the_beam(cx).await;
    desk.cx.dispatch_action(suzuri_clock::AnExam);
    draw(desk.cx);
    desk.cx.simulate_keystrokes("enter");
    draw(desk.cx);
    assert!(
        desk.note
            .read_with(desk.cx, |note, _| suzuri_clock::is_under_way(note))
    );
    desk.write("What is the answer?");
    assert_eq!(desk.questions(), 1);
    assert_eq!(desk.sessions(), 1);
    assert_eq!(desk.notice().as_deref(), Some("No help during an exam."));
    assert_eq!(desk.draft(), "What is the answer?", "it is not lost");
    // Nor without a word when the next one is asked, or somebody wants to talk.
    desk.wait(60);
    assert_eq!(desk.notice(), None);
    desk.start(StartedBy::Voice);
    assert_eq!(desk.notice().as_deref(), Some("No help during an exam."));
    assert_eq!(desk.sessions(), 1);
}

#[gpui::test]
async fn a_voice_edit_is_filtered_before_the_next_question(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.write("Why?");
    desk.answer("Because.\n");
    desk.change("slowly", "quickly %%secret%% /srv/secret/a");
    desk.write("And now?");
    let (_, question) = desk.asked().pop().expect("another question");
    assert!(
        question.contains("quickly") && !question.contains("secret"),
        "{question}"
    );
}
