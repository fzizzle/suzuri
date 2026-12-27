# Taking over a new Zed version, and Zed's own files

## Upstream merges

A merge is a piece of work of its own: never beside another one, and between two others.
Zed lands roughly 15 commits a day, and conflict pain grows faster than
linearly with drift: reconciling three separate refactors of the same function at once is
far worse than three merges of one refactor each. Treat a month as the hard ceiling.

Ask the owner first whether to take Zed directly or through `origin/main`, the original Suzuri, which
merges Zed itself. Taking both means resolving the same conflicts twice.

Run `git fetch upstream main` before anything else, or the name `upstream/main` is unknown. Compare
with the branch you work on, not with `main`: the local `main` is the original Suzuri of 12 December
2026 and has none of the study tools.

The steps on a Mac are in `.claude/skills/sync-upstream/SKILL.md`. Where it and this file differ,
this file counts.

Merge on a branch (`git checkout -b merge-upstream-YYYY-MM-DD`), never straight onto the common branch.
The conflict-free case is the dangerous one — a 41-commit merge landed clean and still failed
to compile because `image_resolver` had gained an `&App` parameter. Dependency *removals*
drift the same way: an upstream dep-cleanup can delete a shared crate's dependency that
only fork code uses — also conflict-free, caught only by `cargo check`. Restore the dep
with a `SUZURI:` tag so the next merge keeps it. Order the checks so drift surfaces early:

1. `cargo check --tests` for every crate of the fork (the table in `fork/README.md`) first
   — signature drift in `editor`/`markdown`/`gpui`/`workspace` surfaces in the fork's own
   crates and nowhere earlier.
2. `cargo check -p zed --all-targets` — the app and the shared files the fork patches.
3. `cargo nextest run` for the same crates — the contract tests of `markdown_live_preview` catch
   semantic drift a clean compile hides.
4. `cargo nextest run -p project_panel -p languages`.
5. Set `FORK_BEGAN` in `script/suzuri-check` to the Zed commit you merged, or a run of everything
   takes every crate that Zed changed. Push a branch `lane/zed-<version>`, for GitHub to run.
6. Look at it. Run the programs that save pictures (`fork/how-to.md`) before and after the merge and
   compare; then open the app: live preview, a PDF, a Typst preview, the panel's refresh button. On a
   Mac, `VisualTestAppContext` (see `crates/zed/src/visual_test_runner.rs`) also renders offscreen
   with real Metal and captures screenshots without Screen Recording permission.

### Tests the fork breaks permanently

A full `cargo nextest run --workspace` fails in the same places on every merge. (GitHub does not
run it for the fork: see "Commands" in `CLAUDE.md`.) None of
them mean the merge is broken, and those in this table are the fork's own doing, so do not spend a
merge chasing them.

The lists that count are in `script/suzuri-check`; change the script and this text together.

`FAIL_ANYWAY` holds two tests, which fail with the fork's settings and with Zed's.
`language`'s `test_markdown_injections_with_same_start_and_different_ends` expects the LaTeX colors
between dollars that the fork took out of `crates/grammars/src/markdown-inline/injections.scm`, so
that prices are not colored as formulas. `workspace`'s `test_failed_close_window_resets_removing`
does not answer what the fork asks when a save fails while a window closes, whether to close all the
same (`ask_to_lose` in `crates/workspace/src/pane.rs`), so the window is still closing when it looks.
The script runs both with either settings and ends red if one passes: then it leaves the list, or
moves to `WITH_ZED_DEFAULTS`. One test of `language`,
`test_bracket_colorization_indices_remain_stable_across_row_chunks`, failed only on a busy computer:
it read the colors after the 10 ms that a buffer of a test waits for its parser. It now waits longer
(marked `SUZURI:`).

`WITH_ZED_DEFAULTS` holds 22 tests that load the shipped `assets/settings/default.json` and expect
it as Zed has it. The script runs them with Zed's values, so they have to pass:

| Tests | The fork's setting |
| --- | --- |
| 10 tests in `workspace` and `zed`, `project_panel tests::undo::undo_create_dirty_file`, `agent_ui` `test_accepted_assist_releases_buffer` | `autosave`: notes save themselves, so the prompt these tests wait for never comes, and what was changed is held until it is saved. |
| `project_panel project_panel_tests::test_focus_follows_mouse_into_blank_area`, `zed tests::test_open_paths_action` (one of the 10, it needs both), 2 tests of `agent_settings`, 1 of `sidebar`, 2 of `git_ui` | `dock`: the fork has the panels of files, outline, git and collaboration at the left and the agent at the right (#146), Zed the other way round. |
| 3 tests in `client telemetry`, `remote_server` `test_remote_telemetry_event_forwarding` | `telemetry.metrics` is off, so no event is ever queued. |

`NEEDS` holds the tests that need what not every computer has. Where it is missing the script leaves
them out and says so: a graphics card (`gpui_wgpu`), a Postgres database on localhost (`collab`,
`*_postgres`), and for one test of `sandbox` a system other than Linux, where Bubblewrap would have
to start the test program inside the sandbox. GitHub's computers have neither card nor database, so
nothing there tests these.

Anything *else* that fails is worth investigating. Before blaming the merge, check whether
the fork has any delta on the files involved: `git diff $(git merge-base upstream/main HEAD) HEAD -- <path>`.
A failure in a file with no fork delta is upstream's, and `undo_create_dirty_file` is the
cautionary tale — it was recorded here as "fails on clean upstream too", which was wrong
and sent a later session looking in the wrong place.

Conflicts recur in the same handful of registration points (`Cargo.toml` members and paths,
`crates/zed/src/main.rs` init calls, `crates/zed/src/zed.rs` toolbar block,
`quick_action_bar/preview.rs`). `git rerere` is enabled, so a resolution once recorded
replays itself. `README.md` carries `merge=ours` in `.gitattributes` and never conflicts —
that driver needs `git config merge.ours.driver true` once per clone.

### The two files with rules

`AGENTS.md` is Zed's (it replaced `.rules` in zed#66716). The fork's one change there is the removal
of upstream's README review-banner rule (`7b71f9e3c5e`); a merge that brings it back resolves by
dropping it again. Upstream deleted its `CLAUDE.md`, so every merge that touches it is a
modify/delete conflict: keep ours.

## Keeping the vendor surface small

When live preview needs the editor to behave differently, reach for these in order, and
stop at the first that works:

1. **Intercept from the addon.** `Editor::register_action` is upstream's own public API, and
   a listener registered through it runs *before* the editor's built-in handler; calling
   `cx.propagate()` passes the action on. Live preview already does this for `Paste`,
   `Backspace`, `Delete`, `Newline`, and the vertical motions (`MoveUp`, `MoveDown`,
   `SelectUp`, `SelectDown`). Zero vendor lines. `test_quote_arrow_navigation_uses_source_rows`
   fails if that ordering ever changes upstream.
2. **A hook, not the logic.** If no action exists to intercept (Vim's motions bypass editor
   actions entirely), add the smallest generic hook to the vendor file, a trait method with a
   default body plus a thin dispatcher, and keep the reasoning in the fork-owned crate.
   `RowMotion` / `Addon::blocks_to_reveal_before` in `editor.rs` is the model: the addon
   decides which blocks to reveal, the editor only removes them.
3. **Logic in a vendor file** only when neither works, in one contiguous block.

Prefer one contiguous `SUZURI: begin` ... `SUZURI: end` block over call sites sprinkled
through a function Zed edits often: every separate hunk is a separate conflict.

## `SUZURI:` markers

A `SUZURI:` comment marks a deliberate fork change in one of Zed's files and says why, so
that whoever resolves an upstream merge conflict there (Claude does these merges) knows the
lines are intentional and what they are for.

- A marker on its own covers **the next line or the next whole item** (a function, a struct,
  a match arm in braces). That is unambiguous and needs no end marker.
- When the change is **a run of lines inside a larger list that Zed owns** (dependencies in a
  `Cargo.toml`, the settings sections list, struct fields, struct-literal fields), bracket it:
  `// SUZURI: begin. <why>` ... `// SUZURI: end`. Without the end, nothing says where the
  fork's part stops and Zed's resumes.
- Do not tag a fix carried from an upstream PR; see "Carrying a fix locally" below.
- Markers are an aid, not the record. Many older hunks carry none, and adding one to every
  hunk would itself be conflict surface. The exact fork delta for any file is always
  `git diff $(git merge-base upstream/main HEAD) HEAD -- <path>`; use it whenever a conflict
  region has no marker to explain it.

## Contributing fixes upstream

Bugs found while working here are usually *upstream Zed* bugs in vendor files, not
Suzuri bugs. Fixing them in the fork converts someone else's bug into a permanent merge
conflict surface; fixing them upstream means the patch returns as ordinary vendor code on
the next merge, at zero fork delta. So fix them upstream — but do the work in this
repo, which already has `upstream` wired, rather than a second clone. Add the PR remote
once:

```sh
git remote add zed-fork https://github.com/harrywang/zed.git
```

Two guardrails matter, and both are easy to get wrong.

**1. Always branch from `upstream/main`, never from Suzuri's `main`.** This is the single
way the workflow goes wrong: branching off `main` drags the fork's entire history into the
pull request.

```sh
git fetch upstream
git worktree add -b <branch-name> ../suzuri-upstream upstream/main
```

**2. Use a separate worktree; never switch branches in place.** Suzuri's target dir is
~63G and a feature worktree's is ~68G. Checking out an upstream branch in the main
checkout invalidates that incremental build, and checking back invalidates it again — two
near-full rebuilds per fix. A worktree gets its own target dir. Reuse **one** long-lived
upstream worktree across fixes, resetting it to a fresh `upstream/main` each time, rather
than spawning one per bug: the disk cost is per-worktree and it adds up fast.

**Carrying a fix locally.** An upstream PR can sit in review for weeks, so you may also
cherry-pick it onto a topic branch based on the fork's common branch.
Merge the fix into the common branch after review. The local change to a vendor file
can cause a conflict when the same patch arrives from upstream. So carry only when waiting actually hurts — data loss, or an
error message so misleading it costs debugging time. Cosmetic fixes should just come back
through the merge.

When carrying one:

- Cherry-pick the upstream commit **unchanged**, so a later merge can recognize it.
- Do **not** tag it `SUZURI:`. That marker means deliberate fork behavior and tells a
  future merge to *preserve* the hunk — the opposite of what you want. A carried fix is
  meant to be deleted the moment upstream's version lands.
- Add a row to the "Pending upstream" table below, with the PR link, so a later merge
  knows to drop the local copy instead of keeping it.
- If review reshapes the patch, the merge conflicts against your local copy — resolve by
  taking upstream's.

## External contributions

The vendor-hygiene rule applies to incoming PRs too: functional changes belong in
fork-owned crates. Ask contributors to drop commits that touch vendor files or offer
them upstream instead, recording anything worth keeping in the PR description.

### Pending upstream

Fixes carried locally while their pull request is in review, per the rule above. Drop
the local copy once a merge brings the patch back as vendor code, and clear the row.

| Fix | Files | PR |
| --- | --- | --- |
| Notebook save destroyed rich outputs (`display_data` images, HTML tables, JSON) and rewrote `execute_result` as `display_data`; cell source also gained a trailing newline, churning every cell | `crates/repl/src/notebook/cell.rs`, `crates/repl/src/outputs.rs` | [zed#63064](https://github.com/zed-industries/zed/pull/63064) |
| Kernel picker offered an `ipykernel` install for externally managed interpreters, where no installer can succeed, and the failure toast showed uv's trailing `hint:` instead of the reason | `crates/repl/src/kernels/mod.rs`, `crates/repl/src/repl_editor.rs`, `crates/repl/src/components/kernel_options.rs` | [zed#63086](https://github.com/zed-industries/zed/pull/63086) (closed by us to fit the three-PR cap; to resubmit) |
| Kernel picker showed a stale Python environment list: it was scanned once when the notebook opened, so a `.venv` created afterwards never appeared until the tab was reopened. The picker now rescans on open and updates in place. Since the 2026-12-08 merge the store observer lives inside upstream's lazily built picker ([zed#67825](https://github.com/zed-industries/zed/pull/67825)), so the local copy is no longer the PR's diff: rebuild a resubmission on #67825 | `crates/repl/src/components/kernel_options.rs`, `crates/repl/src/notebook/notebook_ui.rs`, `crates/zed/src/zed/quick_action_bar/repl_menu.rs` | [zed#64170](https://github.com/zed-industries/zed/pull/64170) (closed by us to fit the three-PR cap; to resubmit) |
| Kernel picker buried the project's own `.venv` among global interpreters (sorted by ipykernel presence, then name). Environments inside the worktree now sort first. The cherry-pick's test fixture gained `can_install_ipykernel` to compile against the #63086 carry; take upstream's version when either lands | `crates/repl/src/kernels/mod.rs`, `crates/repl/src/components/kernel_options.rs` | [zed#64187](https://github.com/zed-industries/zed/pull/64187) (closed by us to fit the three-PR cap; to resubmit) |
| Notebook and REPL image outputs (matplotlib charts) kept their pixel width, capped only by `repl.max_columns`, so a pane narrower than the image clipped it on the right instead of scaling it down. Carried as suzuri#74, the same diff squash-merged | `crates/repl/src/outputs/image.rs` | [zed#64349](https://github.com/zed-industries/zed/pull/64349) |
| The app ended ("window not found") when a window closed before the `observe_new` observers of an entity it made had run. Now they get no window. Only this part of the upstream change: it also tells observers of reserved entities, which is left to the new Zed version. `entity_creation_survives_window_close_before_delivery` (gpui) fails without it | `crates/gpui/src/app.rs` | [gpui#890](https://github.com/zed-industries/gpui/pull/890), merged in GPUI's own repository |
| Running a notebook cell while its kernel was still starting failed with "the kernel is still starting" and the request was dropped, so the cell never ran even once the kernel came up. The notebook now queues the request behind the launch task, a second copy of what `Session::execute` already does. **The PR was closed** (per-contributor PR limit), and the copy is exactly the duplication the redesign below removes, so it stays fork-local until then | `crates/repl/src/notebook/notebook_ui.rs` | [zed#64274](https://github.com/zed-industries/zed/pull/64274) (closed) |
| Notebook kernels outlived their notebook: `start_kernel_tasks` held the session strongly from a detached task, so closing the tab could not drop the editor and the kernel's `Drop` never killed the process, and nothing killed it on quit either. **The PR was closed**: upstream wants kernel lifetime handled in one place rather than a second quit path bolted onto the notebook. The intended redesign moves the kernel lifecycle out of both `Session` and `NotebookEditor` into one UI-free entity that `ReplStore` tracks, to be proposed as a Zed Discussion before any code. When it lands, drop this row and #64274's and take upstream's files wholesale. The weak-handle half (`kernels/*.rs`) is design-neutral and can go upstream on its own | `crates/repl/src/kernels/mod.rs`, `native_kernel.rs`, `remote_kernels.rs`, `ssh_kernel.rs`, `wsl_kernel.rs`, `crates/repl/src/notebook/notebook_ui.rs` | [zed#64275](https://github.com/zed-industries/zed/pull/64275) (closed) |

## Jupyter notebooks (temporary fork delta)

Upstream builds the `.ipynb` notebook editor but gates it behind the unreleased
`notebooks` feature flag. That flag cannot be turned on in a shipped build — staff rules
do not apply and `settings.json` overrides are themselves staff-gated
(`FeatureFlagStore::overrides_enabled`) — so `.ipynb` opens as a language-less JSON
buffer. **The whole fork delta exists only to bridge the gap until upstream ships this,
and is designed to be deleted, not maintained.** All three hunks are tagged `SUZURI:`.

1. `crates/feature_flags/src/flags.rs` — `NotebookFeatureFlag::enabled_for_all() -> true`.
   This is deliberately the only lever used to turn the feature on, so registration still
   flows through upstream's own `notebook::init`. Do **not** call
   `register_project_item::<NotebookEditor>` from Suzuri code instead:
   `ProjectItemRegistry::register` *pushes* onto `build_project_item_for_path_fns`, so
   that would leave a duplicate opener the moment upstream flips the flag.
2. `crates/repl/src/repl_editor.rs` — `install_ipykernel_and_assign` split into a
   reusable `install_ipykernel_with(.., on_ready)`. Pure refactor, no behavior change.
3. `crates/repl/src/notebook/notebook_ui.rs` — the notebook's kernel picker now installs
   `ipykernel` when the chosen environment lacks it, matching the toolbar REPL menu.
   Needed because that toolbar menu is hidden for `.ipynb` (no language on the buffer
   means `SessionSupport::Unsupported`), leaving notebooks with no way to recover.

`suzuri_notebooks_are_enabled_without_a_feature_flag` in `notebook_ui.rs` pins item 1, so
a merge that drops the override fails loudly instead of silently reverting to raw JSON.

**When upstream enables notebooks by default**, delete item 1 and its contract test and
take upstream's `flags.rs` wholesale — nothing else is required, because the notebook
editor itself was never forked. Items 2 and 3 are worth upstreaming as a PR; until they
land, they are the only part of this that needs conflict resolution, and
`notebook_ui.rs` is actively developed upstream, so expect to redo hunk 3 occasionally.

**Cell undo and redo (permanent, not part of the bridge above).** Moving, inserting
and deleting cells can be undone (`notebook_ui/cell_history.rs`). Each cell operation
calls `begin_cells_change` on its first line, and the notebook takes undo and redo from
the cell editors with capture-phase listeners in `render`
(`suzuri_capture_listeners_run_before_the_focused_child` pins that ordering). A new
upstream operation that adds, removes or reorders cells needs the same one-line call,
or it cannot be undone.

**Markdown cells render through live preview (permanent, not part of the bridge above).**
Upstream draws a rendered markdown cell with the `markdown` crate, which has no math,
and swaps in the cell's editor only while editing. In Suzuri the cell's editor is both
states: `MarkdownCell::render` in `crates/repl/src/notebook/cell.rs` shows it whenever
live preview is enabled, and `markdown_live_preview::reveal_source_only_while_focused`
keeps all source concealed until the editor has focus. Focusing the editor is what sets
`editing`. With live preview off (the setting, the toggle, or a quarantined file) the
cell falls back to upstream's renderer untouched. The delta is two `SUZURI:` hunks in
`cell.rs` and one dependency in `crates/repl/Cargo.toml`; keep them through a merge, and
`suzuri_markdown_cell_renders_through_live_preview_until_focused` fails if they are lost.
An unfocused cell also joins each paragraph's soft line breaks for display (a
concealment drawn as a space, `MarkerSet::soft_breaks`), so a hard-wrapped notebook
reflows as it does in Jupyter; the source is never rewritten, and the lines return while
the cell is being edited. Notes do not do this.

**Notebook UX is built in the fork (permanent).** Upstream's notebook editor moves
slowly, so Suzuri fills its gaps itself instead of waiting on Zed (#236): the logic
goes in fork-owned modules beside `notebook_ui.rs` (as `notebook_ui/disk_sync.rs`
does), with thin `SUZURI:` hunks in `notebook_ui.rs`. The cell list's scrollbar is
one such hunk. [zed#65469](https://github.com/zed-industries/zed/pull/65469) proposes
the same scrollbar upstream; if a merge brings it in, take upstream's version and
drop ours.
