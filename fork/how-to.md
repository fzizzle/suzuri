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

To open the last kept version (`kept_versions::OpenLast`), hold Ctrl and press
K then V on Windows and Linux (`ctrl-k ctrl-v`). In Markdown, releasing Ctrl
before V opens the preview beside the note.
On macOS, `cmd-alt-v` opens the last kept version.

Versions that older releases kept under a link’s own name stay on disk but
are left out of the list because the link may have led to a different note.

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

## From a branch to the owner

Large work is cut into chunks, and each chunk goes this way.

**One chunk, step by step**

1. Set the tag `before-chunk-<n>` on `lane/next`, push it, and write down what
   `script/suzuri-check sizes` says. The branch `lane/c<n>-<word>` starts from the tag. At most two
   builders: two branches, never the same file, and only one of them in `markdown_live_preview`.
2. For each step: see the test of the rule fail, mend, make it green with `script/suzuri-check tests
   <name>`, then `script/suzuri-check`, commit, push. GitHub's run goes on while the next step begins;
   look at it before that step is committed.
3. A second branch of the same chunk takes in `lane/next` as soon as the first one is joined, and is
   green again.
4. After the last step, an agent that wrote none of it reviews, in the same working copy, once the
   builder has committed and stopped. That costs no new build. Trials such as undoing a mend go on a
   branch `proof/<word>` in that copy, which is never pushed and is deleted afterwards.
5. Green on GitHub, on exactly that commit.
6. `git push fork <branch>:study-tools`. The apps are built. Try the change.
7. A fault: mend it on the branch, green, forward again. Nothing is pushed over.
8. `git push fork <branch>:lane/next`, tag `after-chunk-<n>`, push the tag. Its message has the
   sizes, the times, what disappeared, and for each mend that was undone the test that turned red.
9. Give the owner the app.
10. Clean up what this chunk made: the branch here and on GitHub, its test files, any extra working
    copy with its build folder.

A chunk that stops at one of its places to stop does the same, with the tag
`chunk-<n>-<word>`.

**A chunk is finished when both halves are true.** The owner can count on something that they could
not count on before. And the rule has one home: the other places that decided it are gone, or the
report says why one stays. A step that is not right is not joined, however late it is.

**Which faults come first.** What the whole app stands on, then the everyday path on any note, then
faults of single features. Such a fault that is found on the way goes on the list, unless words are
lost.

**Trying a chunk.** Take the app of the run (`gh run download <run> -R fzizzle/suzuri -n
suzuri-study-linux-x86_64 -D <an empty folder>`) and try it with a throwaway profile and made-up
notes, never with the owner's. Look at each picture. Delete the folder afterwards.

Every time, go the everyday path first: start; open a note; scroll to its end and back; type in the
text, a table, a property and a formula; undo to the beginning; type again and save; close the tab and
open it; let another program change the file while something is unsaved; quit with unsaved words;
start again. Look at the file each time: no crash, no hang, no jump, no lost word. Then try what the
chunk changed.

**The owner's version.** On Linux each version is unpacked into a folder of its own that is named after
its commit. The links that start the app point there, and one more link, `suzuri-previous`, at the
version before. Change them while the app is closed. On a Mac it is installed as "Suzuri Preview
<date>" beside the app in use, with a data folder of its own, and its checksum is compared. Its tag is
`preview-<date>`. The message to the owner has three lines: what they can now count on, one thing to
try, how to go back. GitHub keeps an app for 14 days, so keep the folders of the last two chunks.

**Going back**

- The app: point the links at the folder of `suzuri-previous`.
- The code: never reset a pushed branch. On a branch from `lane/next`: `git read-tree -u --reset
  before-chunk-<n>`, then `git commit -m "Go back to before chunk <n>"`; `git diff before-chunk-<n>
  HEAD` must print nothing. Green, then forward as always. To take the chunk up again, revert that
  one commit.
- The data: an older app opens a newer database only if the later steps of its history add tables or
  columns (`is_additive_migration` in `crates/sqlez/src/migrations.rs`). So no chunk changes or drops
  a column, or writes a file that the version before cannot read. A chunk that must says so at its
  top, and the owner is asked.

**Branches, copies and builds**

- A new Zed version gets the branch `lane/zed-<version>`. New tags never begin with `v` or
  `suzuri-v`: those start releases.
- Keep the folder of a working copy and change only the branch in it. Cargo knows files by their full
  path, so a moved copy builds everything again.
- An order names the step, the working copy, the branch, the check to run, and where builds and test
  files go, with no keys or private notes among them. It ends with "report what you found but did not
  mend".
