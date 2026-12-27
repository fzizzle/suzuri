# CLAUDE.md

Rules for every agent that works in this repository. Keep this file short: at most 7,000 bytes,
which `script/check-rules` checks. The Rust and GPUI rules are in Zed's own file, which we leave as
it is:

@AGENTS.md

Where the two differ, this file counts.

## What this is

Suzuri is a fork of [Zed](https://github.com/zed-industries/zed) for writing and studying notes in
Markdown with formulas. The fork's own crates are listed at the top of `fork/README.md`; every other
crate is Zed's.

**A note's words come before everything else.** The app never drops, changes or overwrites what
somebody wrote unless that person said so in the app, and it never shows or sends what they keep
covered. If it cannot write the words where they belong, it keeps them and says so.

**Before you change something,** find it in `fork/README.md` and read that one entry, not the whole
file it stands in. For one of Zed's files, search its name:
`grep -rn 'wrap_map.rs' fork crates/*/FORK.md`.

## How a change gets in

1. **One thing at a time.** Finish it before you begin another. What you find on the way goes into
   your report, not into the change.
2. **Name the rule first.** What can the user count on, such as "what I type is in the note"? For a
   fault: which rule is broken. For a change: which rule is new or different. Find the one place in
   the code that decides it.
3. **Change that place, not the spot where the fault showed.** If several places decide it, or none,
   change nothing yet: say which places, and propose one home for the rule. Many callers of one
   deciding place are fine.
4. **Test the rule as the user sees it.** Look for the test that already goes through the ways to
   break this rule, and add your way to it. If there is none, write one for the rule with the ways
   you know, not for the one fault. See it fail without your mend. Words, tidying and pure looks
   need no new test. Remove tests that yours makes needless, and say which.
5. **Look at it, then let somebody else look.** Try it in the app, or save pictures of it
   (`fork/how-to.md`) and look at them. Then an agent that did not write it reviews it. If you cannot
   start one, say that the review is still to be done.
6. **Commit after each finished part** and push it to the remote `fork`. Never push or open a pull
   request to `origin` (the original Suzuri) or `upstream` (Zed) unless the owner asks for it. Never
   rewrite a branch that was pushed. Join into the branch that your order names soon, in small
   pieces, when no test fails that did not fail before.

Three differences from `AGENTS.md`:

- It prefers existing files. Here a part with a job of its own gets its own file.
  `markdown_live_preview.rs` holds only the state, what is registered, and the order in which a note
  is read and drawn. A new function goes into the file of its subject.
- It asks for `./script/clippy`. That builds everything again in release mode. For daily work use
  the Clippy command below, which is the one that GitHub uses.
- What it says about pull requests and about new rules is for work offered to Zed.

## Commands

```sh
cargo nextest run -p <crate> [part of a test's name]               # not `cargo test`
cargo clippy --locked -p <crate> --all-targets -- -D warnings      # before every push
cargo fmt --all -- --check
script/check-rules                                                 # after a change in these files
cargo run ~/path/to/a/folder                                       # not this repository itself
```

Also test the fork's crates that use the one you changed: `grep -l '^<crate>\b' crates/*/Cargo.toml`.
For `editor`, `gpui` and others that nearly all use, test `markdown_live_preview` and the crate your
change is for, and leave the rest to GitHub.

`suzuri-checks.yml` runs on GitHub for the branch `checks`: tests and Clippy of every crate changed
since the commit `BASE` in that file. Green means that nothing fails but the tests listed there,
which fail for known reasons (`fork/merging.md`).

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
| write something new, add a menu item, a shortcut or a setting, take pictures | `fork/how-to.md` |
| take over a new Zed version, or offer Zed a fix | `fork/merging.md` |
| cut a release | `fork/release.md` |

## What may go into this file

Only a rule that every agent needs for every change, and that somebody would get wrong without it.
Only the owner's wish or a fault that came up twice brings in a new one, and it takes the place of
an old one.

What a feature does goes into the crate's `FORK.md`: say how it is now, in a few sentences, without
its history and without a list of its tests. When your change makes a sentence here or in an entry
untrue, correct it in the same change.
