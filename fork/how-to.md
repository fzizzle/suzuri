# How to

## Traps when you write something new

Most of these fail without an error.

- It reads an SVG of the user: take `gpui::usvg_options_without_files`, or the SVG can read files.
- It shows several files in one editor: call `set_is_results_list`, or typing changes the notes.
- It writes other text into an open note: call `came_from_elsewhere`, or the reader's sheet lifts.
- It moves a page without scrolling it: call `leave_opened_place`.
- It hands the place of the mouse to `select`: use `current_point_for_position`.
- It acts on a row of a page: ask `row_meant`. Within `markdown_live_preview::reading`, use
  `behaviour::take_keys` to return focus to the note.
- It waits for a folder to be trusted: report the blocked operation inside the `project` crate
  with `TrustedWorktrees::hold_back` so the user is asked. Only that crate can call it.
- It adds a highlight to the preview: add it to `HighlightColors::paint`.
- It adds an action: users read and search its doc comment. A new group of actions goes into the
  list in `test_action_namespaces`.
- It has a key: put it into `assets/keymaps/default-*.json`; bindings that a crate makes are dropped.

## Pictures without a screen

Many of the fork's crates have programs that draw in a window that is never shown and save pictures:
`cargo run -p suzuri_study --example study_stills -- FOLDER`. `ls crates/*/examples` shows the others.

## Document menu

**Document is the only top-level menu Suzuri adds.** Separate Insert or Format menus,
Obsidian-style, were considered and rejected. A new writing command goes into Document
or its Format submenu.

**Grey out what cannot apply.** macOS enables a menu item when `cx.is_action_available`
finds a listener on the focused dispatch path, so a handler that is always registered
and checks applicability only when it runs leaves the item enabled and answers with a
toast. Register the listener per render, and only while the command can act:
`Editor::register_action_renderer` for editor commands (`markdown_writing::register`),
`Workspace::register_action_renderer` for workspace ones (`markdown_export::init`,
`citations`). Both are upstream APIs, so no vendor lines. The check runs every frame,
so keep it cheap: resolve a path, never copy the buffer's text.

Workspace action listeners are rendered by `MultiWorkspace`, not `Workspace`. A test
that roots its window at `Workspace::test_new` sees every workspace action as
unavailable; root it at `workspace::MultiWorkspace::test_new`, as
`citation_actions_are_available_only_where_they_apply` does. Call
`window.draw(cx).clear(cx)` before asserting on `is_action_available`.

**No `ctrl-alt` shortcuts on Windows.** Windows sends <kbd>AltGr</kbd> as Ctrl+Alt,
and AltGr+0 types `}` on German and similar layouts, so a `ctrl-alt-0` binding would
fire on every brace. The citation and heading shortcuts bind `cmd-alt-*` on macOS and
`ctrl-alt-*` on Linux only. Also taken: `cmd-1`…`cmd-9` (pane switching) and
`ctrl-1`…`ctrl-9` (tab switching), which is why headings use Google Docs'
`cmd-alt` digits rather than Typora's `cmd` digits. `cmd-b` and `ctrl-b` belong to
the left side bar, in a note too, so bold is `cmd-ctrl-b` on macOS (the branch
picker everywhere else) and `alt-b` on Linux and Windows.

One binding still breaks this rule: `ctrl-alt-v` (`kept_versions::OpenLast`) in
`default-windows.json`. It needs another key; do not take it as an example.

## Adding a setting

The chain is spread across crates and the compiler only catches part of it:

1. `crates/settings_content/src/settings_content.rs` — the `*SettingsContent` struct and its
   field on `SettingsContent`.
2. A `Settings` impl in the consuming crate (e.g. `MarkdownLivePreviewSettings`), reading
   from that content with defaults applied.
3. `crates/settings/src/vscode_import.rs` — constructs the content struct exhaustively, so a
   missing field is a compile error here.
4. `assets/settings/default.json` — the default value plus its user-facing comment.
5. `crates/settings_ui/src/suzuri_page.rs` if it should appear in the settings window. This is the
   fork's own page; do not add it to Zed's `page_data.rs`.

## Docs, screenshots and other checks

`cargo nextest` is strongly preferred over `cargo test` here — `.config/nextest.toml`
sets a 60s slow-timeout that terminates hung tests, serializes `db` tests, and grants
300s to specific known-slow tests. Plain `cargo test --workspace` also tends to fail on
macOS with `Too many open files (os error 24)`.

Other checks CI runs: `./script/prettier`, `./script/check-todos`, `./script/check-keymaps`.
`docs/` is upstream Zed's mdBook (vendor; must pass Prettier at 80 cols:
`cd docs && npx prettier --write src/`). **Suzuri's own user docs are not in this repo.**
They live in the suzuri.ai site repo ([suzuri.ai](https://github.com/harrywang/suzuri.ai),
cloned at `../suzuri.ai`; the original author's site, not on every computer) under `docs/`, MDX pages in `docs/content/docs/` (`writing/`,
`typesetting/`, `reading/`, `reference/keybindings.mdx`, `reference/settings.mdx`). The
separate suzuri-docs repo is archived and read-only. A user-facing fork feature documents
there, with its own PR in that repo.
The same site shows screenshots of the app. Take them from the vaults in
`../suzuri-testbed/screenshots/` with its `open.sh` and `capture.sh`, never from a
personal folder, so a retake after a UI change matches the rest; its README lists the traps.
Visual regression tests: `cargo run -p zed --bin zed-visual-test-runner --features visual-tests`
(prefix with `UPDATE_BASELINE=1` to re-record).

Gotcha: running Zed from `cargo run` and then opening *this* repo inside it leaks Cargo's
env vars into the inner rust-analyzer, causing it to fight the outer build for the target
dir. Open a different folder when dogfooding.

## Commands that are needed less often

```sh
cargo run                                # debug build
cargo run --profile release-fast         # the profile used day to day
cargo nextest run -E 'test(<name>)'      # one test by a filter expression
./script/clippy -p zed                   # as Zed does it: --release --all-targets --all-features
                                         # --deny warnings, plus cargo-shear, typos and buf lint when
                                         # they are installed. The chain stops at the first that is
                                         # missing, so without cargo-shear neither typos nor buf runs
```
