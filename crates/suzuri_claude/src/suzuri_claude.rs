//! Claude Code, the program of the student, asked by the app: a whole talk through
//! `partner::Partner`, or one question through `ask_once`. This crate stays small,
//! so that asking brings no sound along.

pub mod claude_code;
pub mod partner;
pub mod program;

pub use claude_code::{Answered, INSTALL_PAGE, OneQuestion, ask_once, find, sign_in_task};
#[cfg(any(test, feature = "test-support"))]
pub use partner::FakePartner;
pub use partner::{Partner, PartnerEvent, PartnerEvents, Problem};
