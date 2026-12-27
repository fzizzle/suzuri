# simplecss

## A deep style rule in a deep drawing comes to an end

The renderer of SVG (usvg) and `suzuri_ink` both ask simplecss which elements a style rule is for. In the published 0.2.2 a rule such as `g g g … {}` that did not fit was tried again from every ancestor of every ancestor, so a small drawing with 35 groups inside each other never came to an end. Now each part of a rule takes the nearest ancestor that fits and keeps it, which finds the same elements

This folder is simplecss 0.2.2 as published on crates.io, but for `Selector::matches` in `src/selector.rs` and the two tests at the end of that file, one of which compares it with the published matching. Left out are the examples, and the test that starts one of them. `[patch.crates-io]` in `Cargo.toml` puts it in the place of the published crate for everybody, so there is only one in `Cargo.lock`. Mend nothing else here

It is not marked `publish = false`: the list of licences that the app shows leaves out what is marked so

It can go when a published simplecss has the mend and usvg takes that version: delete this folder and both places that name it in `Cargo.toml`, then run `cargo update -p simplecss`. `a_deep_or_a_large_drawing_is_drawn` (suzuri_ink) says whether that was right

Files: `crates/simplecss/src/selector.rs`, `Cargo.toml`
