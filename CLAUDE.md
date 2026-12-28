# CLAUDE.md

Rules for every agent that works in this repository. The Rust and GPUI rules are in Zed's own file:

@AGENTS.md

Where the two differ, this file counts.

Suzuri is a fork of [Zed](https://github.com/zed-industries/zed) for writing and studying notes in
Markdown with formulas. `fork/README.md` lists the fork's own crates; the others are Zed's.

**A note's words come before everything else.** The app never drops, changes or overwrites what
somebody wrote unless that person said so in the app, and it never shows or sends what they keep
covered. If it cannot write the words where they belong, it keeps them and says so.

## How a change gets in

1. **Read the entry.** Find what you change in `fork/README.md` and read that one entry. For one of
   Zed's files, search its name: `grep -rn 'wrap_map.rs' fork crates/*/FORK.md`.
2. **One thing at a time.** What you find on the way goes into your report, not into the change.
3. **Name the rule.** What can the user count on, such as "what I type is in the note"? Find the one
   place in the code that decides it, and change that place, not the spot where the fault showed. If
   several places decide it, or none, change nothing yet: say which, and propose one home. Afterwards
   the other places that decided it are gone.
4. **Test the rule as the user sees it.** Add your case to the test that already tries the ways to
   break this rule; write a new one only if there is none. See it fail without your mend. Words,
   tidying and pure looks need no new test. Remove the tests that yours makes needless, and say which.
5. **Look at it, then let somebody else look.** Try it in the app or in saved pictures
   (`fork/how-to.md`). Then an agent that did not write it reviews it. If you cannot start one, say
   that the review is still to be done.
6. **Commit and push each finished part** to the remote `fork`, on the branch that your order names,
   or on `lane/c0-<word>` from `lane/next`. Never rewrite a pushed branch. Never push or open a pull
   request to `origin` (the original Suzuri) or `upstream` (Zed) unless the owner asks for it.

**The repository is public:** no names of people, no paths of somebody's computer and no text from
somebody's notes, in the code, the tests or a commit message.

Two differences from `AGENTS.md`. A part with a job of its own gets its own file;
`markdown_live_preview.rs` holds only the state, what is registered, and the order in which a note is
read and drawn. And what it says about pull requests, `./script/clippy`, Sentry and new
rules is for work offered to Zed.

## Commands

```sh
script/suzuri-check tests <part of a test's name>   # while you work
script/suzuri-check                                 # before a push: formatting, Clippy, tests
script/check-rules                                  # after a change here, in fork/ or in a FORK.md
gh run list -R fzizzle/suzuri -b <branch>           # GitHub's run after a push
cargo run ~/path/to/a/folder                        # not this repository itself
```

The check covers the crates that you changed and those of the fork that use them. It can take longer
than a tool call waits: start it in the background. All is well only if it ends with `Nothing is
wrong`; what it leaves to GitHub, such as `zed`, is only well when GitHub is green. Where a computer
has its own rule for cargo, `CARGO` names that program.

GitHub runs the same script for each pushed branch `lane/c<number>-<word>` or `lane/zed-<version>`.
Green means that nothing fails. A new push stops the run before it. A change of words alone, here, in
`fork/` or in a `FORK.md`, needs only `script/check-rules` and no try in the app.

Reuse the working copy and build folder that you were given. Each new one costs tens of gigabytes.

## Changing one of Zed's files

Every line there can become a conflict when a new Zed version comes. So, in this order:

1. Do it from our own crate, with an action listener or an `Addon`.
2. Or add the smallest general hook to Zed's file and keep the reasons in our crate.
3. Only then put logic into Zed's file, in one block.

Mark it with `// SUZURI: <why>`, or `// SUZURI: begin. <why>` and `// SUZURI: end`, and describe it in
`fork/zed-files.md`. A fix carried from a pull request to Zed gets no mark, but a line in
`fork/merging.md`.

## Where to read more

- Something new, a menu item, a shortcut, a setting, pictures; when a chunk is finished: `fork/how-to.md`
- A new Zed version, a fix for Zed: `fork/merging.md`
- A release: `fork/release.md`

## What may go into this file

Only what every agent needs for every change and would get wrong without it. A new rule comes from the
owner or from a fault that came up twice, and takes the place of an old one. What a feature does goes
into the crate's `FORK.md`: how it is now, in a few sentences, without its history. When your change
makes a sentence here or there untrue, correct it in the same change.
