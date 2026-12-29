# Releases

After renaming notes, avoid going back to Preview c. It looks up history and questions by the old name and can attach them to a different note or replace the last text kept there.

For a note opened through a link, versions kept before this app are no longer in its list. Their files are still in the folder of kept versions. Newer ones are kept for the file that the link leads to.

In Preview d, "Replace in all notes" also changes words that lie under the sheet or are covered by an exam. It says nothing about it, and the sheet is gone afterwards. Lift the sheet or end the exam first.

Below a table that has a row without a word, Enter does not go on with a quote or a box, and the outline shows no headings. Take the empty row away first.

In a note that shows another note inside it, Undo can move the page by many lines when that other note was out of sight. Nothing in the text changes by it.

Rename a note in the file list and not with F2 in its text: F2 leaves its names of signs behind. Links to it in other notes have to be changed by hand.

## Cutting a release

This is how the original Suzuri (harrywang/suzuri) publishes. The apps of this fork are built on
GitHub from the branch `study-tools` by `suzuri-study-linux.yml` and `suzuri-study-mac.yml`, as
artifacts of the run; nothing is published. **Never push a `suzuri-v…` tag unless the owner asks for
a release.**

Suzuri ships on the **dev** release channel, which is what makes
`[package.metadata.bundle]` — the block carrying Suzuri's branding — the one
`script/bundle-mac` selects, and what tells Zed's updater to update from Suzuri's
GitHub releases (see "In-app updates" below). Do not switch the channel casually:
`bundle-stable` is still Zed's own metadata, so a stable build would install itself
as `Zed.app`, and on any other channel the updater asks Zed's release server.

To release:

1. Bump `SUZURI_VERSION` in `crates/suzuri_update/src/suzuri_update.rs`.
2. Tag `suzuri-v<that same version>` and push the tag.
3. Once the release publishes, run `/update-log` in `../suzuri.ai`, and check that every
   user-facing feature since the previous tag has a page in `../suzuri.ai/docs`.

The two must agree: `SUZURI_VERSION` is what a running build compares against the
newest GitHub release, so a tag ahead of the constant ships a build that never
learns it is out of date. The `check-version` job in
`.github/workflows/suzuri-release.yml` fails the release early rather than letting
that happen.

**Suzuri's version is not the `version` in `crates/zed/Cargo.toml`.** That one is
upstream Zed's own (`Bump Zed to v1.17.0`), which upstream bumps on its own cadence
and every merge brings along — it tracks the Zed base this fork is built on, not
Suzuri's releases, and the two number lines are unrelated. `SUZURI_VERSION` lives in
a fork-owned file precisely so no merge can move it.

**Remote development rides on the release assets.** A shipped build copies
`zed-remote-server-<os>-<arch>` onto an SSH host, and fetches it from the GitHub
release for `SUZURI_VERSION` (`suzuri_update::remote_server_download_url`). Upstream's
`dev` channel refuses to download a server at all and names it `...-dev-build`, so the
fork patches `ensure_server_binary` in the SSH/Docker/WSL transports and
`AutoUpdater::get_release_asset` (all tagged `SUZURI:`) to treat `dev` like a release.
Three consequences: every bundle job must publish its remote server (the workflow's
upload steps do, with `if-no-files-found: error`); client and server must come from the
same commit, so never replace a release's assets by hand; and a locally bundled,
untagged build will look for a release that does not exist — dogfood remoting from a
debug build, which compiles the server from source instead.

**In-app updates.** Zed's own updater (`auto_update`) downloads, installs and
restarts; the fork only points it at Suzuri. On the dev channel it takes its running
version from `SUZURI_VERSION`, resolves the `zed` asset through
`suzuri_update::latest_app_release` (the DMG, installer `.exe` or tarball of the
newest `suzuri-v*` GitHub release), and opens that release's page as the release
notes; Zed's release server is never asked. `ReleaseChannel::poll_for_updates` is
true for a dev build only when `ZED_BUNDLE` was set at compile time, which every
bundle script does, so a `cargo run` build never rsyncs a release over its target
dir. Two installer details are fork-owned: the DMG mounts at an explicit
`-mountpoint` because `bundle-mac` names the volume Suzuri, and the Linux tarball's
folder is `suzuri.app`. All hunks are tagged `SUZURI:`. The macOS install rsyncs
over the running bundle with no rollback, exactly as Zed does; the DMGs are
Developer ID signed and notarized, so the result passes Gatekeeper.

**Single instance.** Upstream skips the single-instance check on the Dev channel, so a
shipped Suzuri on Windows and Linux opened a second process for every file opened from
the desktop (#229). The `SUZURI:` hunk in `crates/zed/src/main.rs` runs it when
`ZED_BUNDLE` is set, except on macOS, where Launch Services already routes opens and a
test bundle must be able to run beside the installed app. The Windows installer's Dev
`$appMutex` in `script/bundle-windows.ps1` is the runtime name,
`Zed-Editor-Dev-Instance-Mutex`. Upstream's names for the other channels do not match
their runtime names, so do not copy theirs back in a merge.
