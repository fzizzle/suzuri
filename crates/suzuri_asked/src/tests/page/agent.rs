//! What the note does not say is asked of the agent. A stand-in answers here.

use std::{cell::RefCell, rc::Rc};

use futures::channel::oneshot;
use gpui::{App, Task, UpdateGlobal as _};
use pretty_assertions::assert_eq;
use suzuri_claude::{INSTALL_PAGE, Problem};
use suzuri_study::BEFORE_YES;

use super::*;
use crate::{
    About, AgentQuestion, AgentReply, Answerer,
    agent::CLOSED,
    asked::{AgentAnswer, ENTER_ASKS, OLD_NOTE, SILENT},
    set_answerer,
};

type Reply = Result<AgentReply, Problem>;

/// Answers when the test says so.
#[derive(Clone, Default)]
pub(super) struct StandIn {
    calls: Rc<RefCell<Vec<(AgentQuestion, oneshot::Sender<Reply>)>>>,
    count: Rc<RefCell<usize>>,
}

impl Answerer for StandIn {
    fn ask(&self, question: AgentQuestion, cx: &mut App) -> Task<Reply> {
        let (sender, reply) = oneshot::channel();
        self.calls.borrow_mut().push((question, sender));
        *self.count.borrow_mut() += 1;
        cx.spawn(async move |_| reply.await.unwrap_or(Err(Problem::Stopped)))
    }
}

impl StandIn {
    pub fn new(desk: &mut Desk) -> Self {
        let this = Self::default();
        let answerer = Rc::new(this.clone());
        desk.cx.update(|_, cx| set_answerer(answerer, cx));
        this
    }

    pub fn count(&self) -> usize {
        *self.count.borrow()
    }

    /// The question that waits, taken out with what sends its reply.
    pub fn waiting(&self) -> (AgentQuestion, oneshot::Sender<Reply>) {
        self.calls.borrow_mut().pop().expect("a question")
    }

    pub fn reply(&self, reply: Reply) {
        self.waiting().1.send(reply).expect("somebody waits");
    }
}

pub(super) fn says(name: &str, text: &str) -> Reply {
    Ok(AgentReply::Says {
        name: Some(name.into()),
        text: text.into(),
    })
}

impl Desk<'_> {
    pub(super) fn stage(&mut self) -> Option<Stage> {
        let asked = self.asked();
        self.cx.read(|cx| {
            let question = asked.read(cx).question.as_ref()?;
            Some(question.stage.clone())
        })
    }

    /// Asks about the second sign of the row, of which the note says nothing.
    pub(super) fn ask_the_note(&mut self) {
        let formula = self.formula();
        self.point_at(formula.center());
        self.keys("? tab enter");
    }

    /// The same, and says yes to asking Claude if that is offered.
    pub(super) fn ask_the_unsaid(&mut self) {
        self.ask_the_note();
        if self.stage() == Some(Stage::Offered) {
            self.say_yes();
        }
    }

    /// Enter, once the offer has stood.
    pub(super) fn say_yes(&mut self) {
        self.wait(BEFORE_YES);
        self.keys("enter");
    }

    pub(super) fn words_shown(&mut self) -> usize {
        let asked = self.asked();
        self.cx.read(|cx| {
            let question = asked.read(cx).question.as_ref().expect("a question");
            let answer = question.texts.answer.as_ref().expect("an answer");
            answer.word_count()
        })
    }
}

pub(super) fn agent(name: &str, text: &str) -> Option<Stage> {
    Some(Stage::Agent(AgentAnswer {
        name: Some(name.into()),
        text: text.into(),
        kept_on: None,
        is_just_kept: false,
    }))
}

#[gpui::test]
async fn the_note_answers_before_the_agent(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    let formula = desk.formula();
    desk.point_at(formula.center());
    desk.keys("? enter");
    desk.wait(BEFORE_YES * 3);
    assert_eq!(desk.answer(), answered("J", "is the inertia of the gate"));
    // The names that are kept with the note.
    desk.write("P");
    desk.keys("enter");
    desk.wait(BEFORE_YES * 3);
    assert_eq!(desk.answer(), answered("P", "push of the hand"));
    assert_eq!(claude.count(), 0);
    assert!(!desk.is_shown("asked-by-agent"));
}

#[gpui::test]
async fn the_agent_answers_when_the_note_is_silent(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    desk.ask_the_note();
    assert_eq!(desk.stage(), Some(Stage::Offered));
    assert!(desk.is_shown("asked-silent"));
    assert_eq!(ENTER_ASKS, "Enter asks Claude.");
    assert_eq!(desk.words_shown(), 3);
    desk.wait(BEFORE_YES);
    assert_eq!(claude.count(), 0);
    desk.keys("enter");
    assert_eq!(desk.stage(), Some(Stage::Waiting));
    assert_eq!(claude.count(), 1);
    let (question, reply) = claude.waiting();
    let tex = r"\ddot{\theta}".to_string();
    assert_eq!(question.about, About::Sign { tex });
    let row = r"$$J \ddot{\theta} + c \dot{\theta} = P b$$";
    assert_eq!(question.row, row);
    assert!(question.context.contains("A gate swings on its hinge"));

    // Enter does not ask twice.
    desk.keys("enter");
    desk.wait(BEFORE_YES * 2);
    assert_eq!(claude.count(), 1);
    let answer = says("angular acceleration", "How fast the swing gets faster.");
    reply.send(answer).expect("the page waits");
    desk.draw();
    assert_eq!(
        desk.stage(),
        agent("angular acceleration", "How fast the swing gets faster.")
    );
    assert!(desk.is_shown("asked-answer") && desk.is_shown("asked-by-agent"));
    assert!(!desk.is_shown("asked-from") && !desk.is_shown("asked-silent"));
    assert_eq!(desk.text(), NOTE);
    desk.keys("escape");
    assert!(!desk.is_asking() && desk.has_keys());
}

#[gpui::test]
async fn whatever_ends_the_question_stops_the_program(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    for ends in ["escape", "tab", "?", "x", "backspace", "leave"] {
        let before = claude.count();
        desk.ask_the_unsaid();
        assert_eq!(claude.count(), before + 1, "{ends}");
        let (_, reply) = claude.waiting();
        assert!(!reply.is_canceled());
        match ends {
            "x" => desk.write("x"),
            "leave" => {
                desk.cx.dispatch_action(ToggleReadingMode);
                desk.draw();
            }
            keys => desk.keys(keys),
        }
        assert!(reply.is_canceled(), "{ends}");
        desk.keys("escape");
    }
}

#[gpui::test]
async fn an_answer_that_comes_late_is_dropped(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    desk.ask_the_unsaid();
    let (_, late) = claude.waiting();
    desk.keys("tab tab enter");
    desk.say_yes();
    assert_eq!(claude.count(), 2);
    late.send(says("old", "The old one.")).ok();
    desk.draw();
    assert_eq!(desk.stage(), Some(Stage::Waiting));
    // Also one that was already on its way to the page.
    let asked = desk.asked();
    asked.update_in(desk.cx, |asked, window, cx| {
        asked.agent_replied(1, says("old", "The old one."), window, cx);
    });
    desk.draw();
    assert_eq!(desk.stage(), Some(Stage::Waiting));
    claude.reply(says("swing", "How fast it swings."));
    desk.draw();
    assert_eq!(desk.stage(), agent("swing", "How fast it swings."));
}

#[gpui::test]
async fn nothing_covered_is_sent_or_shown(cx: &mut TestAppContext) {
    // The step is part of the answer to the question, which an exam keeps from view.
    let note = NOTE
        .replace("## Question", "## Question 1\n\nState how it moves.")
        .replace("## Step 1", "### Step 1: Moments");
    let mut desk = Desk::open(cx, &note).await;
    let claude = StandIn::new(&mut desk);

    // Before it was sent.
    desk.ask_the_note();
    desk.wait(BEFORE_YES);
    desk.cx.dispatch_action(suzuri_paper::CoverThisStep);
    desk.keys("enter");
    assert_eq!(claude.count(), 0);
    assert!(!desk.is_asking());
    desk.keys("?");
    assert!(!desk.is_asking());
}

#[gpui::test]
async fn what_is_remembered_stays_hidden_too(cx: &mut TestAppContext) {
    let note = NOTE
        .replace("## Question", "## Question 1\n\nState how it moves.")
        .replace("## Step 1", "### Step 1: Moments");
    let mut desk = Desk::open(cx, &note).await;
    let claude = StandIn::new(&mut desk);
    desk.ask_the_unsaid();
    claude.reply(says("swing", "How fast it swings."));
    desk.draw();
    assert!(desk.is_shown("asked-answer"));
    desk.keys("escape");
    desk.keys("? tab");
    desk.cx.dispatch_action(suzuri_paper::CoverThisStep);
    desk.keys("enter");
    assert!(!desk.is_shown("asked-answer") && !desk.is_asking());
    assert_eq!(claude.count(), 1);
}

#[gpui::test]
async fn an_answer_does_not_come_into_an_exam(cx: &mut TestAppContext) {
    let note = NOTE
        .replace("## Question", "## Question 1\n\nState how it moves.")
        .replace("## Step 1", "### Step 1: Moments");
    let mut desk = Desk::open(cx, &note).await;
    let claude = StandIn::new(&mut desk);
    desk.ask_the_unsaid();
    let (_, reply) = claude.waiting();
    desk.cx.dispatch_action(suzuri_clock::AnExam);
    desk.draw();
    desk.keys("enter");
    reply.send(says("late", "It comes too late.")).ok();
    desk.draw();
    assert!(!desk.is_shown("asked-answer") && !desk.is_shown("asked-by-agent"));
    assert_eq!(claude.count(), 1);
}

#[gpui::test]
async fn trouble_stands_in_the_answers_place(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    desk.ask_the_unsaid();
    claude.reply(Err(Problem::Offline));
    desk.draw();
    assert_eq!(desk.stage(), Some(Stage::Trouble(Problem::Offline)));
    assert!(desk.is_shown("asked-silent") && !desk.is_shown("asked-by-agent"));
    // Enter tries again.
    desk.say_yes();
    assert_eq!((desk.stage(), claude.count()), (Some(Stage::Waiting), 2));
    claude.reply(Ok(AgentReply::Unsure));
    desk.draw();
    assert_eq!(desk.stage(), Some(Stage::Unsure));
    desk.keys("enter");
    assert_eq!(claude.count(), 2);

    // That it cannot tell is remembered, so this is about another sign.
    desk.keys("? tab tab tab enter");
    desk.say_yes();
    claude.reply(Err(Problem::NotInstalled));
    desk.draw();
    assert_eq!(desk.cx.opened_url(), None);
    desk.say_yes();
    assert_eq!(desk.cx.opened_url().as_deref(), Some(INSTALL_PAGE));
}

#[gpui::test]
async fn enter_asks_where_the_note_has_only_half_an_answer(cx: &mut TestAppContext) {
    // The gate is told of in another part, and the derivative is only known in general.
    let note = indoc! {r"
        # Gate

        ## Step 1

        Here $J$ is the inertia of the gate.

        ## Step 2

        Turn it on:

        $$
        J + \frac{dL}{dt} = 0
        $$
    "};
    let mut desk = Desk::open_with(cx, note, "{}").await;
    let claude = StandIn::new(&mut desk);
    let formula = desk.formula();
    desk.point_at(formula.center());
    desk.keys("? enter");
    assert!(matches!(desk.stage(), Some(Stage::Elsewhere(_))));
    desk.wait(BEFORE_YES * 2);
    assert_eq!(claude.count(), 0, "nobody asked for it");
    desk.keys("enter");
    assert_eq!(claude.count(), 1);
    claude.reply(says("inertia", "How hard it is to turn."));
    desk.draw();
    assert_eq!(desk.stage(), agent("inertia", "How hard it is to turn."));

    desk.keys("tab tab enter");
    assert_eq!(desk.stage(), Some(Stage::General));
    desk.wait(BEFORE_YES * 2);
    desk.keys("enter");
    assert_eq!(claude.count(), 2);
    let (question, _reply) = claude.waiting();
    let tex = r"\frac{dL}{dt}".to_string();
    assert_eq!(question.about, About::Sign { tex });

    // What the note does not have at all is asked only when it is meant.
    desk.keys("?");
    desk.write("Q");
    desk.keys("enter");
    desk.wait(BEFORE_YES * 2);
    assert_eq!((desk.stage(), claude.count()), (Some(Stage::Offered), 2));
    desk.keys("enter");
    let about = claude.waiting().0.about;
    assert_eq!(about, About::Sign { tex: "Q".into() });
}

#[gpui::test]
async fn an_edit_stops_the_question(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    desk.ask_the_unsaid();
    let (_, reply) = claude.waiting();
    let path = Path::new(path!("/notes/Swing.md"));
    let other = NOTE.replace("Balance", "Weigh");
    desk.fs.insert_file(path, other.clone().into_bytes()).await;
    desk.draw();
    assert_eq!(desk.text(), other);
    assert!(reply.is_canceled());
    assert_eq!(desk.stage(), Some(Stage::Silent));
    // The old text is not sent, and a new question reads the new one.
    desk.keys("enter");
    desk.wait(BEFORE_YES);
    assert_eq!(claude.count(), 1);
    desk.keys("? tab enter");
    desk.say_yes();
    assert!(claude.waiting().0.context.contains("Weigh the moments"));
}

#[gpui::test]
async fn without_an_answerer_all_is_as_before(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let old_words = SILENT.split_whitespace().count();
    desk.ask_the_unsaid();
    assert_eq!(desk.stage(), Some(Stage::Silent));
    assert_eq!(desk.words_shown(), old_words);
    desk.keys("enter");
    desk.wait(BEFORE_YES * 2);
    assert_eq!(desk.stage(), Some(Stage::Silent));
    desk.keys("escape");

    // The same with one that may not be asked.
    let claude = StandIn::new(&mut desk);
    desk.cx.update(|_, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            let settings = json!({ "disable_ai": true }).to_string();
            let result = store.set_user_settings(&settings, cx).result();
            result.expect("it is a setting");
        });
    });
    desk.ask_the_unsaid();
    desk.keys("enter");
    desk.wait(BEFORE_YES * 2);
    assert_eq!(desk.stage(), Some(Stage::Silent));
    assert_eq!((desk.words_shown(), claude.count()), (old_words, 0));
}

#[gpui::test]
async fn a_changed_note_does_not_answer_with_its_old_words(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let formula = desk.formula();
    desk.point_at(formula.center());
    desk.keys("?");
    let changed = NOTE.replace("is the inertia of the gate", "is the weight of the hand");
    let path = Path::new(path!("/notes/Swing.md"));
    desk.fs
        .insert_file(path, changed.clone().into_bytes())
        .await;
    desk.draw();
    assert_eq!(desk.text(), changed);
    assert!(desk.is_asking(), "the question is still open");
    desk.keys("enter");
    let old = answered("J", "is the inertia of the gate");
    assert_ne!(desk.answer(), old, "the note no longer says this");
    assert_eq!(desk.stage(), Some(Stage::Silent));
    assert_eq!(desk.words_shown(), OLD_NOTE.split(' ').count());
    desk.keys("escape ? enter");
    let new = answered("J", "is the weight of the hand");
    assert_eq!(desk.answer(), new, "asked again, it is read anew");
}

#[gpui::test]
async fn asking_does_not_deny_a_sign_in_the_next_row(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, "$$\nM + x = 4\n$$\n\n$$\nM = 2\n$$\n").await;
    let _claude = StandIn::new(&mut desk);
    let formula = desk.formula();
    desk.point_at(formula.center());
    desk.keys("? enter");
    assert_eq!(desk.stage(), Some(Stage::Offered));
    desk.say_yes();
    assert_eq!(desk.stage(), Some(Stage::Waiting));
    assert_eq!(crate::asked::ASKING, "Asking Claude…");
    assert_eq!(desk.words_shown(), 2);
}

#[gpui::test]
async fn a_box_closed_on_the_page_is_marked_for_the_agent_until_it_is_opened(
    cx: &mut TestAppContext,
) {
    let note = NOTE.replace(
        "Now $b$ and $P$ stay.  ",
        "Now $b$ and $P$ stay.\n\n> [!solution]- Answer\n> The drag $c$ is the answer.\n",
    );
    let mut desk = Desk::open(cx, &note).await;
    let claude = StandIn::new(&mut desk);
    desk.ask_the_unsaid();
    let (question, _reply) = claude.waiting();
    assert!(
        question
            .context
            .contains("[closed] > The drag $c$ is the answer."),
        "{}",
        question.context
    );
    assert!(!question.row.contains(CLOSED), "{}", question.row);

    // Opened on the page, the same question is asked anew, with no mark.
    let opened = note.replace("[!solution]-", "[!solution]");
    desk.fs
        .insert_file(
            Path::new(path!("/notes/Swing.md")),
            opened.clone().into_bytes(),
        )
        .await;
    desk.draw();
    assert_eq!(desk.text(), opened);
    desk.ask_the_unsaid();
    let (question, _reply) = claude.waiting();
    assert!(question.context.contains("> The drag $c$ is the answer."));
    assert!(!question.context.contains(CLOSED), "{}", question.context);
}
