//! What goes to a model and what comes back.

use std::sync::Arc;
#[cfg(any(test, feature = "test-support"))]
use std::{cell::RefCell, rc::Rc};

use futures::channel::mpsc;
use util::ResultExt as _;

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
    /// The program is there, and does not know yet what we need of it.
    TooOld,
    /// The program is there, and does not run.
    Unusable,
    Other(String),
}

pub type PartnerEvents = mpsc::UnboundedReceiver<PartnerEvent>;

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
