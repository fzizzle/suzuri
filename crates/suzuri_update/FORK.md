# suzuri_update

Read this when you change this crate or when a merge from Zed touches it. It describes; the code decides.

## In-app updates from GitHub releases

In-app updates from GitHub releases (see "Cutting a release")

Files: `crates/suzuri_update/`, `crates/auto_update/src/auto_update.rs` (`init`, `get_release_asset`, `release_notes_url`, the macOS and Linux installers), `crates/auto_update_ui/src/auto_update_ui.rs` (app name), `crates/release_channel/src/lib.rs` (`poll_for_updates`)
