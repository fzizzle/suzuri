//! Space on a row that nothing is noted about, and Enter: the agent says why it follows.

use gpui::UpdateGlobal as _;
use markdown_live_preview::{LayerOwner, has_page_layer};
use pretty_assertions::assert_eq;

use super::{agent::StandIn, *};
use crate::{
    About, AgentReply, ChatAbout,
    asked::{AGENT_AFTER, AgentAnswer},
    keep::entries,
};

const ROWS: &str = indoc! {r"
    # Spring

    A load pulls on it.

    $$
    \begin{aligned}
    k u &= F \\
    u &= F / k \\
    2 u &= 4 \\
    u &= 2
    \end{aligned}
    $$

    $$
    \begin{aligned}
    a &= b \\
    2 u &= 4 \\
    c &= d
    \end{aligned}
    $$

    That is all.
"};
pub(super) const NOTHING: &str = r#"{"study": 1}"#;
const WHY: &str = "Both sides are divided by $k$, which is not zero.";

pub(super) fn second_file() -> &'static Path {
    Path::new(path!("/notes/Swing.study"))
}

fn why(text: &str) -> Result<AgentReply, suzuri_claude::Problem> {
    Ok(AgentReply::Says {
        name: None,
        text: text.into(),
    })
}

impl Desk<'_> {
    /// Holds Space on a row of the first formula.
    fn hold_on(&mut self, row: usize) {
        let formula = self.formula();
        let height = formula.size.height / 4.;
        let y = formula.top() + height * (row as f32 + 0.5);
        self.click(point(formula.center().x, y));
        self.space(true);
        self.wait(Duration::from_secs(1));
    }

    /// Asks why the row follows.
    fn ask_why(&mut self, row: usize) {
        self.hold_on(row);
        assert!(self.is_shown("study-ask"), "the agent is offered");
        self.keys("enter");
        self.space(false);
    }

    fn let_go(&mut self) {
        self.space(false);
        self.wait(Duration::from_secs(1));
    }

    pub(super) fn kept_answer(&mut self) -> Option<(Option<String>, bool)> {
        match self.stage() {
            Some(Stage::Agent(answer)) => Some((answer.kept_on, answer.is_just_kept)),
            _ => None,
        }
    }
}

#[gpui::test]
async fn a_kept_reason_is_shown_by_space_as_the_agents(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(cx, ROWS, NOTHING).await;
    desk.hold_on(1);
    assert!(desk.is_shown("study-nothing") && !desk.is_shown("study-ask"));
    desk.let_go();

    let claude = StandIn::new(&mut desk);
    desk.ask_why(1);
    // Whoever pressed Enter has asked, so that nothing is waited for.
    assert_eq!((desk.stage(), claude.count()), (Some(Stage::Waiting), 1));
    assert!(desk.is_shown("asked-question") && !desk.is_shown("study-nothing"));
    let (question, reply) = claude.waiting();
    assert_eq!(question.about, About::Row);
    assert_eq!(question.row, r"$$u &= F / k$$");
    assert!(question.context.contains("A load pulls on it."));
    reply.send(why(WHY)).expect("the page waits");
    desk.draw();
    let answer = AgentAnswer {
        name: None,
        text: WHY.into(),
        kept_on: None,
        is_just_kept: false,
    };
    assert_eq!(desk.stage(), Some(Stage::Agent(answer)));
    assert!(desk.is_shown("asked-answer") && desk.is_shown("asked-by-agent"));

    // It is kept without a sign, and the note does not change.
    desk.keys("enter");
    assert_eq!(desk.kept_answer(), Some((None, true)));
    let file = desk.fs.load(second_file()).await.expect("the second file");
    assert!(
        file.contains("\n {\"row\": \"u &= F / k\", \"says\": "),
        "{file}"
    );
    assert_eq!(desk.text(), ROWS);
    desk.keys("escape");
    assert!(!desk.is_asking() && desk.has_keys());
    desk.wait(Duration::from_secs(1));

    // Space says it now, with whose word it is, and Enter has the look stay.
    desk.hold_on(1);
    assert!(desk.is_shown("study-by-agent") && !desk.is_shown("study-nothing"));
    desk.keys("enter");
    desk.let_go();
    assert!(desk.is_shown("study-by-agent") && !desk.is_asking());
    desk.keys("escape");
    desk.wait(Duration::from_secs(1));

    // Undo takes it back.
    desk.cx.dispatch_action(Undo);
    desk.draw();
    let file = desk.fs.load(second_file()).await.expect("the second file");
    assert_eq!(file, NOTHING);
    desk.wait(Duration::from_secs(1));
    // What the agent said is still remembered.
    desk.ask_why(1);
    assert_eq!(
        (desk.kept_answer(), claude.count()),
        (Some((None, false)), 1)
    );
}

#[gpui::test]
async fn of_two_rows_that_read_the_same_one_is_kept(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(cx, ROWS, NOTHING).await;
    let claude = StandIn::new(&mut desk);
    for text in ["Old.", "Twice both sides."] {
        desk.ask_why(2);
        if desk.stage() == Some(Stage::Waiting) {
            claude.reply(why(text));
            desk.draw();
        }
        desk.keys("enter");
        assert_eq!(desk.kept_answer(), Some((None, true)), "{text}");
        desk.keys("escape");
        desk.wait(Duration::from_secs(1));
        let file = desk.fs.load(second_file()).await.expect("the second file");
        let kept = entries(&file);
        assert_eq!(kept.len(), 1, "{file}");
        assert_eq!((&kept[0].sign, kept[0].nth), (&None, Some([1, 2])));
        desk.hold_on(2);
        assert!(desk.is_shown("study-by-agent"));
        desk.let_go();
        // The other one has nothing.
        let note = desk.note.clone();
        let other = desk
            .cx
            .update(|_, cx| formulas_on_page(&note, cx).remove(1).picture);
        desk.click(other.center());
        desk.space(true);
        desk.wait(Duration::from_secs(1));
        assert!(desk.is_shown("study-ask") && !desk.is_shown("study-by-agent"));
        desk.let_go();
        // Without the entry, as another one is to take its place.
        desk.fs
            .insert_file(second_file(), NOTHING.as_bytes().to_vec())
            .await;
        desk.wait(Duration::from_secs(1));
    }
}

#[gpui::test]
async fn a_question_about_a_row_turns_into_one_about_a_sign(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(cx, ROWS, NOTHING).await;
    let claude = StandIn::new(&mut desk);
    for key in ["tab", "?", "escape"] {
        desk.ask_why(1);
        let (question, reply) = claude.waiting();
        assert_eq!(question.about, About::Row);
        desk.keys(key);
        assert!(reply.is_canceled(), "{key}");
        assert_eq!(desk.is_asking(), key != "escape");
        if key != "escape" {
            desk.keys("enter");
            desk.wait(AGENT_AFTER);
            let about = claude.waiting().0.about;
            assert!(matches!(about, About::Sign { .. }), "{key}: {about:?}");
            desk.keys("escape");
        }
        desk.wait(Duration::from_secs(1));
    }
}

#[gpui::test]
async fn nobody_is_offered_who_may_not_be_asked(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(cx, ROWS, NOTHING).await;
    let claude = StandIn::new(&mut desk);
    desk.cx.update(|_, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            let settings = json!({ "disable_ai": true }).to_string();
            let result = store.set_user_settings(&settings, cx).result();
            result.expect("it is a setting");
        });
    });
    desk.hold_on(1);
    assert!(desk.is_shown("study-nothing") && !desk.is_shown("study-ask"));
    desk.keys("enter");
    desk.let_go();
    assert_eq!((desk.is_asking(), claude.count()), (false, 0));
}

#[test]
fn a_chat_about_a_row_begins_with_the_question() {
    let about = ChatAbout {
        note: "Swing.md".into(),
        sign: None,
        row: "$$u = F / k$$".into(),
        answer: Some("Divide.".into()),
    };
    assert_eq!(
        about.message(),
        "The row: $$u = F / k$$\nThe question: why does this row follow from the one above?\n\
         What an agent said about it: Divide.\n\n"
    );
}

#[gpui::test]
async fn a_kept_sign_is_never_quoted_as_the_notes(cx: &mut TestAppContext) {
    let sign = r"\ddot{\theta}";
    let row = r"J \ddot{\theta} + c \dot{\theta} = P b";
    let entry = json!({"sign": sign, "row": row, "name": "swing up", "says": "It speeds up.", "by": "agent", "on": "2026-12-25"});
    let study = json!({"study": 1, "list": ["b  arm of the push"], "asked": [entry]}).to_string();
    let mut desk = Desk::open_with(cx, NOTE, &study).await;
    let claude = StandIn::new(&mut desk);
    desk.ask_the_unsaid();
    let Some(Stage::Agent(answer)) = desk.stage() else {
        panic!("{:?}", desk.stage());
    };
    assert_eq!(
        (answer.text.as_str(), answer.kept_on.as_deref()),
        ("It speeds up.", Some("2026-12-25"))
    );
    assert!(desk.is_shown("asked-by-agent") && !desk.is_shown("asked-from"));
    // Nor is it sent as a name of the note.
    desk.keys("tab enter");
    desk.write("P");
    desk.keys("enter enter");
    desk.wait(AGENT_AFTER);
    let context = claude.waiting().0.context;
    assert!(context.contains("arm of the push"), "{context}");
    assert!(
        !context.contains("swing up") && !context.contains("speeds up"),
        "{context}"
    );
    desk.keys("escape");

    // Space has it among the names. The row is still the chosen one.
    assert_eq!(desk.stage(), None);
    desk.space(true);
    desk.wait(Duration::from_secs(3));
    let is_open = desk
        .note
        .read_with(desk.cx, |note, _| has_page_layer(note, LayerOwner::Study));
    assert!(is_open && !desk.is_shown("study-nothing"));
}

#[gpui::test]
async fn space_and_question_mark_mean_the_same_row_without_a_choice(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(cx, ROWS, NOTHING).await;
    let claude = StandIn::new(&mut desk);
    assert_eq!(desk.chosen(), None);
    desk.space(true);
    desk.wait(Duration::from_secs(1));
    assert!(desk.is_shown("study-ask"));
    desk.keys("enter");
    desk.space(false);
    let (question, _reply) = claude.waiting();
    desk.keys("escape");
    if desk.chosen().is_some() {
        desk.keys("escape");
    }
    assert_eq!(desk.chosen(), None);
    desk.keys("?");
    assert_eq!(
        desk.chosen().as_deref(),
        Some(question.row.trim_matches('$'))
    );
}

#[gpui::test]
async fn tab_chooses_a_row_with_the_keys_of_the_tools(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(cx, ROWS, NOTHING).await;
    desk.keys("tab");
    assert_eq!(desk.chosen().as_deref(), Some(r"k u &= F \\"));
    desk.keys("? right left tab");
    assert!(desk.stage().is_some());
    desk.keys("escape escape shift-tab");
    assert_eq!(desk.chosen().as_deref(), Some("c &= d"));
}
