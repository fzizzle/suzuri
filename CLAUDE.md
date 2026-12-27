# CLAUDE.md

Rules for every agent that works in this repository. Keep this file short: at most 9,000 bytes,
which `suzuri-checks.yml` checks. The Rust and GPUI rules are in Zed's own file, which we leave as
it is:

@AGENTS.md

## What this is

Suzuri is a fork of [Zed](https://github.com/zed-industries/zed) for writing and studying notes in
Markdown with formulas. Most of `crates/` is Zed's code. The fork's part is large as well: over
300,000 lines, most of them in crates of its own.

| Crates of the fork | What for |
| --- | --- |
| `markdown_live_preview` | The page: a note shown and edited as it will look, and the reading view |
| `markdown_writing`, `markdown_export`, `citations` | Writing commands, export, references |
| `math_render`, `suzuri_ink` | Formulas and SVG drawings |
| `suzuri_kept`, `suzuri_disk_changes`, `suzuri_sync` | Safe saving, changes from elsewhere, git sync |
| `suzuri_study`, `suzuri_asked`, `suzuri_lines` | Looks at a formula, asking what a sign is, your own line first |
| `suzuri_clock`, `suzuri_stand`, `suzuri_paper` | Practice exam, one step in large type, sheet to print |
| `suzuri_line`, `suzuri_notes`, `suzuri_recent_files`, `note_graph` | Finding notes, exercises and commands |
| `suzuri_voice`, `suzuri_voice_ui`, `suzuri_voice_helper`, `suzuri_claude` | Talking with Claude about a note |
| `suzuri_lamp`, `suzuri_evening` | Light of the page, Good Night |
| `pdf_viewer`, `typeset_preview`, `json_canvas` | Other files beside a note |
| `suzuri_update`, `suzuri_recovery`, `suzuri_migration` | Updates, crashes, own folders |

**Before you change a feature,** find it in `fork/README.md` and read that one entry. The entries are
in a `FORK.md` beside the code, or in `fork/zed-files.md` for changes in Zed's crates. Do not read
them all.

## How a change gets in

1. **One thing at a time.** Finish it before you begin another. What you find on the way goes on a
   list, not into the change.
2. **Name the rule first.** A fault breaks something the user counts on, such as "what I type is in
   the note". Say which rule it is and find the one place in the code that decides it.
3. **Mend that place, not the spot where the fault showed.** If several places decide it, or none,
   stop and say so. A second mend of the same rule means that it needs one home.
4. **Test the rule as the user sees it.** Make the rule's test wider, for example by a line in its
   table. Do not add a test for the one fault. See the test fail without your change. Remove old
   tests that it makes needless, and say which.
5. **Let somebody else look.** An agent that did not write the change reviews it, and it is tried in
   the running app.
6. **Commit after each finished part** and push. Never rewrite a branch that was pushed. Join into
   the common branch soon, in small pieces, and only when the tests are green.

A note's words come before everything else: never drop, change or overwrite what somebody wrote
without asking, and never show or send what they keep covered.

Two differences from `AGENTS.md`:

- It prefers existing files. Here a part with a job of its own gets its own file. Do not make
  `markdown_live_preview.rs` (about 17,000 lines) longer.
- It asks for `./script/clippy`. That builds everything again in release mode. For daily work use
  the Clippy command below, which is the one that GitHub uses.

## Commands

```sh
cargo nextest run -p <crate> [part of a test's name]               # not `cargo test`
cargo clippy --locked -p <crate> --all-targets -- -D warnings      # before every push
cargo fmt --all -- --check
cargo run ~/path/to/a/folder                                       # not this repository itself
```

Also test the fork's crates that use the one you changed; the compiler does not find everything.

`suzuri-checks.yml` runs on GitHub for the branch `checks`: tests and Clippy of the crates changed
since the fork began. It does not run Zed's whole test suite, and some of Zed's tests always fail
here (`fork/merging.md`).

Reuse the working copy and build folder that you were given. Each new one costs tens of gigabytes
and a build from nothing.

## Changing one of Zed's files

Every line there can become a conflict when a new Zed version comes. In this order:

1. Do it from our own crate, with an action listener or an `Addon`.
2. If that cannot work, add the smallest general hook to Zed's file and keep the reasons in our crate.
3. Only then put logic into Zed's file, in one block.

Mark it with `// SUZURI: <why>`, or `// SUZURI: begin. <why>` and `// SUZURI: end` around several
lines, and describe it in `fork/zed-files.md`. A fix carried from a pull request to Zed gets no
mark; it is listed in `fork/merging.md`.

## Where to read more

| When you | Read |
| --- | --- |
| look for a feature or what a merge must keep | `fork/README.md`, then one entry |
| take over a new Zed version, or offer Zed a fix | `fork/merging.md` |
| cut a release | `fork/release.md` |
| add a menu item, a shortcut or a setting; look for the user docs | `fork/how-to.md` |

## What may go into this file

Only a rule that every agent needs for every change, and that somebody would get wrong without it.
A new rule replaces or shortens an old one.

- What a feature does goes into the crate's `FORK.md`. Change the entry that is there: say how it is
  now, in a few sentences, without its history.
- Do not write "a test fails if a merge drops it" into new entries. Name a test only for a change in
  one of Zed's files.
- Take out what is no longer true when you see it.
