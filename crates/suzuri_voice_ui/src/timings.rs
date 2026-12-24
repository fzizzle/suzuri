//! How long things take on the page and between two keys.

use std::time::Duration;

/// Two taps of Shift further apart than this do not belong together.
pub const SHIFT_TWICE_WITHIN: Duration = Duration::from_millis(400);

/// The line grows from its top or left end.
pub const LINE_APPEARS: Duration = Duration::from_millis(260);
/// Both of its ends travel to another thing.
pub const LINE_MOVES: Duration = Duration::from_millis(300);
/// It shrinks to its middle and fades.
pub const LINE_LEAVES: Duration = Duration::from_millis(200);
/// While Claude thinks, a bright piece goes along the line once in this time.
pub const THINKING_PASS: Duration = Duration::from_millis(1100);
/// After so many passes the line stays dim and still.
pub const THINKING_PASSES: u32 = 8;
/// The line follows the microphone no more often than this.
pub const LEVEL_EVERY: Duration = Duration::from_millis(33);
/// The page counts as standing still so long after it was last scrolled.
pub const SCROLL_SETTLES: Duration = Duration::from_millis(250);

/// The words at the foot of the page fade in.
pub const WORDS_APPEAR: Duration = Duration::from_millis(160);
pub const WORDS_LEAVE: Duration = Duration::from_millis(220);
/// They stay so long after the last of them, so that silence looks like
/// silence.
pub const WORDS_STAY: Duration = Duration::from_secs(6);

/// What was read as the talk began, unless the student speaks before.
pub const START_STAYS: Duration = Duration::from_secs(4);
/// How the talk was, after its end.
pub const ENDING_STAYS: Duration = Duration::from_secs(8);
/// Other sentences that wait for nothing. The talk itself puts a written answer
/// back after the same time.
pub const NOTICE_STAYS: Duration = Duration::from_secs(6);
