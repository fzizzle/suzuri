# suzuri_migration

Read this when you change this crate or when a merge from Zed touches it. It describes; the code decides.

## Own folders

Suzuri's `paths::APP_NAME` is "Suzuri", so its settings live in `~/.config/suzuri`,
its data in `~/Library/Application Support/Suzuri` (XDG `suzuri` on Linux,
`%APPDATA%`/`%LOCALAPPDATA%\Suzuri` on Windows), and its log in
`~/Library/Logs/Suzuri/Suzuri.log`. Until 0.5.8 it shared all of Zed's, which is
why upstream's binary-name assert in `main.rs` is gone: the binary stays `zed`.
Project `.zed/` folders and `~/.zed_server` on SSH hosts are deliberately shared.

`suzuri_migration::migrate_from_zed` runs before `init_paths` and copies a Suzuri
user's state (the whole config folder, plus `db/0-dev`, `db/0-global`, `threads`,
`extensions`, `typeset_compilers`, `prompts`, `suzuri-recovery.json`) when Suzuri's
config folder does not exist yet and Zed's data folder shows Suzuri used it
(`db/0-dev` or the recovery file). Zed's folders are never modified. A Zed-only user
gets a clean start and the welcome page's **Zed** import button.

Shipped builds (dev channel with `ZED_BUNDLE`) replace Zed's dev-only
plain-text `development_credentials` provider with the keychain, moving the file's
entries in at startup. Keychain items are named `suzuri:<url>` so they never collide
with Zed's bare-URL items, which also spares macOS permission prompts. A `cargo run`
build keeps the file provider.

Suzuri registers the `suzuri://` URL scheme, not `zed://`, so links on the web keep
opening Zed (`crates/zed/Cargo.toml` bundle metadata, `script/bundle-linux`, `zed.iss`
via `bundle-windows.ps1`, and `cli: register zed scheme`). `OpenListener` rewrites an
incoming `suzuri://` to `zed://`, so every upstream handler applies unchanged. A
`zed://` link clicked in a note stays in Suzuri, but other in-app links that go through
`cx.open_url` (terminal, plain markdown) reach whichever app owns `zed://`.

## Own config and data folders, separate from Zed's

Own config and data folders, separate from Zed's (`APP_NAME = "Suzuri"`, binary still `zed`): one-time copy of an existing user's state, Import from Zed, keychain credentials in shipped builds (see "Own folders")

Files: `crates/suzuri_migration/`, `crates/paths/src/paths.rs` (`APP_NAME`), `crates/zed/src/main.rs` (assert removed, two calls), `crates/onboarding/src/basics_page.rs` and `Cargo.toml` (Zed import button)
