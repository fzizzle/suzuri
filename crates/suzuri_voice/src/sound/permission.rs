//! Whether the Mac lets the app use the microphone. An app that may not still
//! opens it, and gets silence.

use std::sync::mpsc;

use block2::RcBlock;
use objc2::{
    class, msg_send,
    runtime::{AnyObject, Bool},
};

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {
    static AVMediaTypeAudio: *const AnyObject;
}

const NOT_ASKED_YET: isize = 0;
const AUTHORIZED: isize = 3;

/// Asks the student the first time, and returns when they have answered. The
/// question itself comes from the system, with the words in `Permissions.plist`.
pub(super) fn may_use_microphone() -> bool {
    // SAFETY: the framework is linked above, so the class and the constant
    // exist. The method takes that constant and returns an `NSInteger`.
    let status: isize = unsafe {
        msg_send![class!(AVCaptureDevice), authorizationStatusForMediaType: AVMediaTypeAudio]
    };
    match status {
        AUTHORIZED => true,
        NOT_ASKED_YET => ask(),
        _ => false,
    }
}

fn ask() -> bool {
    let (sender, answer) = mpsc::channel();
    let answered = RcBlock::new(move |is_allowed: Bool| {
        // Fails only when nobody waits any more.
        sender.send(is_allowed.as_bool()).ok();
    });
    // SAFETY: as above. The system copies the block and calls it once, on a
    // thread of its own, with one `BOOL`.
    unsafe {
        let _: () = msg_send![
            class!(AVCaptureDevice),
            requestAccessForMediaType: AVMediaTypeAudio,
            completionHandler: &*answered,
        ];
    }
    answer.recv().unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use block2::Block;
    use objc2::sel;

    use super::*;

    /// Reading is all it does: nothing is asked and nothing is opened. A build
    /// with debug assertions ends the app at a call that does not fit the system,
    /// and a build without them does something unknown.
    #[test]
    fn test_the_calls_fit_the_system() {
        // SAFETY: as in `may_use_microphone`.
        let status: isize = unsafe {
            msg_send![class!(AVCaptureDevice), authorizationStatusForMediaType: AVMediaTypeAudio]
        };
        assert!((NOT_ASKED_YET..=AUTHORIZED).contains(&status), "{status}");

        class!(AVCaptureDevice)
            .metaclass()
            .verify_sel::<(*const AnyObject, &Block<dyn Fn(Bool)>), ()>(sel!(
                requestAccessForMediaType:completionHandler:
            ))
            .expect("the question for the microphone");
    }
}
