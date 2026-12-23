//! All that goes to the model and comes back.

use std::sync::Arc;
#[cfg(any(test, feature = "test-support"))]
use std::{cell::RefCell, rc::Rc};

use futures::channel::mpsc;
use gpui::App;
use util::ResultExt as _;

use crate::claude_code;

/// The most text that goes to Opus. A longer note goes to Sonnet.
pub const FULL_TEXT_LIMIT: usize = 40 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TurnId(pub u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MessagePart {
    Text(String),
    Picture(Arc<Picture>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub parts: Vec<MessagePart>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opening {
    pub instructions: String,
    /// Ends with "Just say: ok".
    pub message: Message,
    /// The open note and the linked notes as sent, without pictures.
    pub note_bytes: usize,
}

/// What the student asked and how. The wording for the model is made in `context`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub text: String,
    pub typed: bool,
    /// It replaces the question before it, of whose answer nothing was heard.
    pub replaces: bool,
    /// What was heard of the last answer before it was interrupted.
    pub heard: Option<String>,
}

/// A session with a model. Dropping it ends its program.
pub trait Partner {
    /// Waits by itself for the turn before it.
    fn ask(&mut self, turn: TurnId, message: Message);
    /// Stops the running turn and forgets a waiting one.
    fn stop(&mut self);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PartnerEvent {
    Ready,
    Text {
        turn: TurnId,
        text: String,
    },
    Done {
        turn: TurnId,
    },
    /// It is trying again by itself.
    Waiting {
        turn: Option<TurnId>,
        problem: Problem,
    },
    /// Without a turn, the opening failed or the session is gone.
    Failed {
        turn: Option<TurnId>,
        problem: Problem,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    NotInstalled,
    SignedOut,
    Unavailable(String),
    Offline,
    Busy,
    Limit {
        /// In seconds since the start of 1970.
        until: Option<i64>,
    },
    TooLong,
    Stopped,
    Other(String),
}

pub type PartnerEvents = mpsc::UnboundedReceiver<PartnerEvent>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelChoice {
    ClaudeByLength,
    Claude(String),
    App { provider: String, model: String },
}

impl ModelChoice {
    /// Reads the `voice.model` setting.
    pub fn parse(setting: &str) -> Self {
        let setting = setting.trim();
        if setting.is_empty() || setting == "auto" {
            return Self::ClaudeByLength;
        }
        match setting.split_once('/') {
            Some((provider, model)) => Self::App {
                provider: provider.to_string(),
                model: model.to_string(),
            },
            None => Self::Claude(setting.to_string()),
        }
    }

    /// The model to give to Claude Code, or `None` for a model of the app.
    pub fn claude_model(&self, note_bytes: usize) -> Option<&str> {
        match self {
            Self::ClaudeByLength if note_bytes <= FULL_TEXT_LIMIT => Some("opus"),
            Self::ClaudeByLength => Some("sonnet"),
            Self::Claude(model) => Some(model),
            Self::App { .. } => None,
        }
    }
}

/// Starts a session and sends the opening. Whatever goes wrong comes as an event.
pub fn open(
    choice: &ModelChoice,
    opening: Opening,
    cx: &mut App,
) -> (Box<dyn Partner>, PartnerEvents) {
    let Some(model) = choice.claude_model(opening.note_bytes) else {
        let sentence = "Suzuri can only talk with Claude so far.";
        return failed(Problem::Unavailable(sentence.to_string()));
    };
    claude_code::open(model, opening, cx)
}

/// A session that never came to be.
pub(crate) fn failed(problem: Problem) -> (Box<dyn Partner>, PartnerEvents) {
    let (events, receiver) = mpsc::unbounded();
    let event = PartnerEvent::Failed {
        turn: None,
        problem,
    };
    events.unbounded_send(event).log_err();
    (Box::new(NoPartner), receiver)
}

struct NoPartner;

impl Partner for NoPartner {
    fn ask(&mut self, _turn: TurnId, _message: Message) {}
    fn stop(&mut self) {}
}

/// Stands in for a model in tests. A clone is a handle to the same one, so a
/// test can keep it after giving the partner away.
#[cfg(any(test, feature = "test-support"))]
#[derive(Clone, Debug)]
pub struct FakePartner {
    calls: Rc<RefCell<FakePartnerCalls>>,
    events: mpsc::UnboundedSender<PartnerEvent>,
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Default)]
struct FakePartnerCalls {
    asked: Vec<(TurnId, Message)>,
    stops: usize,
}

#[cfg(any(test, feature = "test-support"))]
impl FakePartner {
    pub fn new() -> (Self, PartnerEvents) {
        let (events, receiver) = mpsc::unbounded();
        let partner = Self {
            calls: Rc::default(),
            events,
        };
        (partner, receiver)
    }

    pub fn asked(&self) -> Vec<(TurnId, Message)> {
        self.calls.borrow().asked.clone()
    }

    pub fn stops(&self) -> usize {
        self.calls.borrow().stops
    }

    /// Whether every other handle was dropped, the partner given away among them.
    pub fn is_only_handle(&self) -> bool {
        Rc::strong_count(&self.calls) == 1
    }

    pub fn send(&self, event: PartnerEvent) {
        self.events.unbounded_send(event).log_err();
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Partner for FakePartner {
    fn ask(&mut self, turn: TurnId, message: Message) {
        self.calls.borrow_mut().asked.push((turn, message));
    }

    fn stop(&mut self) {
        self.calls.borrow_mut().stops += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_setting_is_read() {
        let app = |provider: &str, model: &str| ModelChoice::App {
            provider: provider.into(),
            model: model.into(),
        };
        for (setting, choice) in [
            ("", ModelChoice::ClaudeByLength),
            ("auto", ModelChoice::ClaudeByLength),
            (" auto ", ModelChoice::ClaudeByLength),
            ("opus", ModelChoice::Claude("opus".into())),
            (
                "claude-opus-5-5",
                ModelChoice::Claude("claude-opus-5-5".into()),
            ),
            ("ollama/qwen3:8b", app("ollama", "qwen3:8b")),
            (
                "openrouter/anthropic/claude-x",
                app("openrouter", "anthropic/claude-x"),
            ),
        ] {
            assert_eq!(ModelChoice::parse(setting), choice, "{setting:?}");
        }
    }

    #[test]
    fn the_model_follows_the_size() {
        let by_length = ModelChoice::ClaudeByLength;
        assert_eq!(by_length.claude_model(0), Some("opus"));
        assert_eq!(by_length.claude_model(40 * 1024), Some("opus"));
        assert_eq!(by_length.claude_model(40 * 1024 + 1), Some("sonnet"));

        let fixed = ModelChoice::Claude("haiku".into());
        assert_eq!(fixed.claude_model(0), Some("haiku"));
        assert_eq!(fixed.claude_model(40 * 1024 + 1), Some("haiku"));

        let app = ModelChoice::parse("ollama/qwen3:8b");
        assert_eq!(app.claude_model(0), None);
    }

    #[gpui::test]
    fn a_model_of_the_app_is_unavailable(cx: &mut gpui::TestAppContext) {
        for setting in ["ollama/qwen3:8b", "ollama/"] {
            let opening = Opening {
                instructions: String::new(),
                message: Message { parts: Vec::new() },
                note_bytes: 0,
            };
            let (_partner, mut events) =
                cx.update(|cx| open(&ModelChoice::parse(setting), opening, cx));
            assert!(
                matches!(
                    events.try_recv(),
                    Ok(PartnerEvent::Failed {
                        turn: None,
                        problem: Problem::Unavailable(_),
                    })
                ),
                "{setting}"
            );
        }
    }

    #[test]
    fn fake_partner_records_and_answers() {
        let (partner, mut events) = FakePartner::new();
        let message = Message {
            parts: vec![
                MessagePart::Text("Why is that zero?".into()),
                MessagePart::Picture(Arc::new(Picture {
                    png: vec![1, 2, 3],
                    width: 1,
                    height: 1,
                })),
            ],
        };

        let mut given_away: Box<dyn Partner> = Box::new(partner.clone());
        given_away.ask(TurnId(7), message.clone());
        assert_eq!(partner.asked(), [(TurnId(7), message)]);

        assert_eq!(partner.stops(), 0);
        given_away.stop();
        given_away.stop();
        assert_eq!(partner.stops(), 2);

        assert!(!partner.is_only_handle());
        drop(given_away);
        assert!(partner.is_only_handle());

        let event = PartnerEvent::Text {
            turn: TurnId(7),
            text: "Both sides cancel.".into(),
        };
        partner.send(event.clone());
        assert_eq!(events.try_recv().expect("an event was sent"), event);
    }
}
