//! How long things take on the page and between two keys.

use std::time::Duration;

/// Two taps of Shift further apart than this do not belong together.
pub const SHIFT_TWICE_WITHIN: Duration = Duration::from_millis(400);
