# suzuri_sync

Read this when you change this crate or when a merge from Zed touches it. It describes; the code decides.

## Auto sync with a git remote, SoloMD-style

Auto sync with a git remote, SoloMD-style: commit, pull (merge) and push a few seconds after changes, pull every 5 minutes; opted into per repository with `suzuri.autosync` in its `.git/config` (Document → Sync). Turn On always targets the opened folder; a plain folder is connected through GitHub's device flow (Suzuri OAuth app owned by the datamonet org, client id in `github.rs`, no secret), which creates the private repository. Timings are the `auto_sync` settings (`sync_delay_seconds`, `pull_interval_minutes`), shown on the settings window's Suzuri page, which is where a fork setting that needs UI goes. Notes that changed on both sides are not joined by git's lines but by the rule for pages; a few paragraphs that both changed stay as they are here and are asked about in the note, and what is left gets conflict marks round both versions. This is set for the one pull through its environment, and nothing stays in the repository's settings

Files: `crates/suzuri_sync/` (`suzuri_sync.rs`, `notes.rs`, `connect.rs`, `github.rs`), `crates/project/src/git_store.rs` (`pull_with`), `crates/zed/src/main.rs` (`init`), `crates/zed/src/zed/app_menus/document_menu.rs`, `crates/settings_ui/src/suzuri_page.rs`, `crates/settings_ui/src/settings_ui.rs` and `page_data.rs` (one tagged line each)
