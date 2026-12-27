# suzuri_recovery

Read this when you change this crate or when a merge from Zed touches it. It describes; the code decides.

## Crash recovery

The dev channel installs no crash handler (`should_install_crash_handler` is false), so
upstream's fallback prints a panic to stderr and exits. A Dock launch has no stderr, and
session restore then reopens whatever caused the panic, which is how one bad file turned
into an app that quit a fraction of a second after every launch (#56). `suzuri_recovery`
replaces that fallback: the panic and backtrace go into `Suzuri.log` (`~/Library/Logs/Suzuri/` on macOS), and a small
`suzuri-recovery.json` in the data dir records the file most recently activated in any
pane. A panic within 30 seconds of that activation blames the file. On the next launch a
blamed file opens with live preview off (strike one); after two consecutive crashing
launches it is left out of session restore (strike two). A launch that ends without a panic
clears all strikes. The suspect is recorded from a `Pane` observer, which subscribes ahead
of the workspace's own pane handler; that order is load-bearing, because the status bar
reads the newly active editor's display map inside that handler, which is exactly where
a layout panic fires. To reproduce a Dock-style crash and see the log line, run a
source build with `ZED_RELEASE_CHANNEL=nightly` beside the installed app.

## Crash recovery

Crash recovery: panic logging and quarantining the file blamed for a launch crash (see "Crash recovery")

Files: `crates/suzuri_recovery/`, `crates/zed/src/main.rs` (panic hook, init), `crates/editor/src/items.rs` (skip on restore), `crates/markdown_live_preview/src/markdown_live_preview.rs` (`register_editor`)
