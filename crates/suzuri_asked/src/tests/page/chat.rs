//! Once there is an answer, A offers a chat about it. A stand-in for the panel notes what it gets.

use std::{cell::RefCell, rc::Rc};

use gpui::UpdateGlobal as _;
use pretty_assertions::assert_eq;
use suzuri_claude::Problem;

use super::{
    agent::{StandIn, agent, says},
    *,
};
use crate::{ChatAbout, agent::AgentReply, asked::OLD_NOTE, chat::NO_FOLDER, on_open_chat};

const ROW: &str = r"$$J \ddot{\theta} + c \dot{\theta} = P b$$";

#[derive(Clone, Default)]
pub(super) struct Chats(Rc<RefCell<Vec<ChatAbout>>>);

impl Chats {
    pub(super) fn new(desk: &mut Desk) -> Self {
        let this = Self::default();
        let chats = this.0.clone();
        desk.cx.update(|_, cx| {
            on_open_chat(
                cx,
                Rc::new(move |about, _, _| chats.borrow_mut().push(about)),
            );
        });
        this
    }

    pub(super) fn take(&self) -> Vec<ChatAbout> {
        self.0.take()
    }
}

fn about(sign: &str, answer: Option<&str>) -> Vec<ChatAbout> {
    vec![ChatAbout {
        note: Default::default(),
        name: Some("Swing.md".into()),
        sign: Some(sign.into()),
        row: ROW.into(),
        answer: answer.map(Into::into),
    }]
}

impl Desk<'_> {
    fn typed(&mut self) -> Option<String> {
        let asked = self.asked();
        self.cx.read(|cx| {
            let question = asked.read(cx).question.as_ref()?;
            Some(question.typed.clone())
        })
    }

    fn notice(&mut self) -> Option<String> {
        let asked = self.asked();
        self.cx.read(|cx| {
            let notice = asked.read(cx).question.as_ref()?.notice.clone();
            notice.map(|notice| notice.to_string())
        })
    }
}

#[gpui::test]
async fn an_a_can_still_be_asked(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    let chats = Chats::new(&mut desk);
    let formula = desk.formula();
    desk.point_at(formula.center());
    desk.keys("?");
    desk.write("a");
    assert_eq!(desk.typed().as_deref(), Some("a"));
    desk.write("a");
    assert_eq!(desk.typed().as_deref(), Some("aa"));
    desk.keys("escape");

    // While the agent is asked it is a new question too.
    desk.ask_the_unsaid();
    assert_eq!(desk.stage(), Some(Stage::Waiting));
    desk.write("a");
    assert_eq!(desk.typed().as_deref(), Some("a"));
    assert_eq!(desk.stage(), Some(Stage::Asking));
    desk.keys("escape");
    assert_eq!(chats.take(), []);

    desk.ask_the_unsaid();
    claude.reply(says("swing", "How fast it swings."));
    desk.draw();
    assert_eq!(desk.stage(), agent("swing", "How fast it swings."));
    desk.write("a");
    desk.say_yes();
    let expected = about(r"\ddot{\theta}", Some("How fast it swings."));
    assert_eq!(chats.take(), expected);
    assert!(!desk.is_asking());
    assert_eq!(desk.text(), NOTE);

    // To ask about a next.
    desk.ask_the_unsaid();
    assert_eq!(desk.stage(), agent("swing", "How fast it swings."));
    desk.keys("?");
    desk.write("a");
    assert_eq!(desk.typed().as_deref(), Some("a"));
    assert_eq!(chats.take(), []);
}

#[gpui::test]
async fn a_chat_opens_from_every_answer(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    let chats = Chats::new(&mut desk);
    // The note's own answer stays here.
    let formula = desk.formula();
    desk.point_at(formula.center());
    desk.keys("? enter");
    assert_eq!(desk.answer(), answered("J", "is the inertia of the gate"));
    // Not while the place of it is looked at.
    desk.space(true);
    desk.wait(HOLD);
    desk.write("a");
    assert_eq!(chats.take(), []);
    desk.space(false);
    desk.write("a");
    desk.say_yes();
    assert_eq!(chats.take(), about("J", None));

    desk.ask_the_unsaid();
    claude.reply(Err(Problem::Offline));
    desk.draw();
    desk.write("a");
    desk.say_yes();
    assert_eq!(chats.take(), about(r"\ddot{\theta}", None));

    desk.ask_the_unsaid();
    claude.reply(Ok(AgentReply::Unsure));
    desk.draw();
    desk.write("a");
    desk.say_yes();
    assert_eq!(chats.take(), about(r"\ddot{\theta}", None));
}

#[gpui::test]
async fn a_chat_needs_a_folder_and_the_note_as_it_was_read(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let chats = Chats::new(&mut desk);
    desk.ask_the_unsaid();
    assert_eq!(desk.stage(), Some(Stage::Silent));
    let path = Path::new(path!("/notes/Swing.md"));
    let other = NOTE.replace("Balance", "Weigh");
    desk.fs.insert_file(path, other.into_bytes()).await;
    desk.draw();
    desk.write("a");
    assert_eq!(desk.notice().as_deref(), Some(OLD_NOTE));

    let project = desk
        .note
        .read_with(desk.cx, |note, _| note.project().cloned());
    let project = project.expect("the note is in one");
    project.update(desk.cx, |project, cx| {
        let folders = project.visible_worktrees(cx);
        let folders = folders.map(|folder| folder.read(cx).id());
        for folder in folders.collect::<Vec<_>>() {
            project.remove_worktree(folder, cx);
        }
    });
    desk.draw();
    desk.write("a");
    assert_eq!(desk.notice().as_deref(), Some(NO_FOLDER));
    assert!(desk.is_asking());
    assert_eq!(chats.take(), []);
}

#[gpui::test]
async fn without_a_chat_an_a_is_a_sign(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    desk.ask_the_unsaid();
    assert_eq!(desk.stage(), Some(Stage::Silent));
    desk.write("a");
    assert_eq!(desk.typed().as_deref(), Some("a"));
    desk.keys("escape");

    // The same with one that may not be opened.
    let chats = Chats::new(&mut desk);
    desk.cx.update(|_, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            let settings = json!({ "disable_ai": true }).to_string();
            let result = store.set_user_settings(&settings, cx).result();
            result.expect("it is a setting");
        });
    });
    desk.ask_the_unsaid();
    desk.write("a");
    assert_eq!(desk.typed().as_deref(), Some("a"));
    assert_eq!(chats.take(), []);
}

#[test]
fn the_message_holds_what_was_asked() {
    let mut about = about("u_2", Some("The displacement of node 2.")).remove(0);
    assert_eq!(
        about.message(),
        format!(
            "The note: Swing.md\nThe row: {ROW}\nThe sign: $u_2$\n\
             What an agent said about it: The displacement of node 2.\n\n"
        )
    );
    about.answer = None;
    about.name = None;
    about.row.clear();
    assert_eq!(about.message(), "The sign: $u_2$\n\n");
}

#[gpui::test]
async fn chat_waits_for_permission_before_opening_a_session(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let chats = Chats::new(&mut desk);
    let at = desk.formula().center();
    desk.point_at(at);
    desk.keys("? enter");
    desk.write("a");
    desk.wait(Duration::from_secs(2));
    desk.write("a");
    assert_eq!(chats.take(), []);
    desk.keys("enter");
    let opened = chats.take();
    assert_eq!(opened.len(), 1);
    assert!(opened[0].note.as_os_str().is_empty());
    assert_eq!(opened[0].row, ROW);
}

/// The note is not attached, since a part of it may be covered. The chat still has to know
/// which one it is about.
#[gpui::test]
async fn the_chat_says_which_note_it_is_about(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let chats = Chats::new(&mut desk);
    let at = desk.formula().center();
    desk.point_at(at);
    desk.keys("? enter");
    desk.write("a");
    desk.say_yes();
    let about = chats.take().remove(0);
    assert!(about.note.as_os_str().is_empty());
    let message = about.message();
    assert!(message.starts_with("The note: Swing.md\n"), "{message}");
}

#[gpui::test]
async fn a_quick_enter_after_the_a_is_not_silent(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let chats = Chats::new(&mut desk);
    let at = desk.formula().center();
    desk.point_at(at);
    desk.keys("? enter");
    desk.write("a");
    let offer = desk.words_shown();
    desk.keys("enter");
    assert_eq!(chats.take(), []);
    assert_ne!(desk.words_shown(), offer, "it asks for another press");
    desk.say_yes();
    assert_eq!(chats.take().len(), 1);
}

#[gpui::test]
async fn study_keys_keep_the_typed_sign(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let formula = desk.formula();
    desk.click(formula.center());
    desk.keys("? a b");
    for system in ["linux", "windows", "macos"] {
        desk.cx.update(|_, cx| {
            let path = format!("keymaps/default-{system}.json");
            let keys = settings::KeymapFile::load_asset_allow_partial_failure(&path, cx)
                .expect("the shipped keys");
            cx.clear_key_bindings();
            cx.bind_keys(keys);
        });
        let keys = if system == "macos" {
            "cmd-e cmd-n cmd-w ctrl-tab f9 cmd-p"
        } else {
            "ctrl-e ctrl-n ctrl-w ctrl-tab f9 ctrl-p"
        };
        desk.keys(keys);
        assert_eq!(desk.typed().as_deref(), Some("ab"), "{system}");
    }
}
