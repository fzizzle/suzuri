# suzuri_clock

Read this when you change this crate or when a merge from Zed touches it. It describes; the code decides.

## A practice exam with the questions of a note

A practice exam with the questions of a note: one at a time, the answers covered, a thread that burns down beside them (action `clock::AnExam`, only while a note is read). Its keys are bound in the context `markdown_exam`, after those of reading, which they stand over. The clock is the time of day, so sleep and a restart count. `cargo run -p suzuri_clock --example exam_stills -- FOLDER` draws it without a window

Files: `crates/suzuri_clock/`, `Cargo.toml` (one member, one path), `crates/zed/Cargo.toml` (one dependency), `crates/zed/src/main.rs` (`init`, after `markdown_live_preview::init`), `crates/zed/src/zed.rs` (its namespace in a test), `assets/keymaps/default-*.json`
