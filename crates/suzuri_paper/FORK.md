# suzuri_paper

Read this when you change this crate or when a merge from Zed touches it. It describes; the code decides.

## A sheet of an exercise to print

A sheet of an exercise to print: a PDF with the working of the covered steps as empty lines (action `paper::Print`; `paper::CoverThisStep` covers one; both only while a note is read). Afterwards the steps are uncovered one at a time beside it, with keys in the context `markdown_paper`, and what went wrong is empty again on the next sheet, kept in the database. Pandoc and Typst make it, as for an export. `cargo run -p suzuri_paper --example sheet_stills -- FOLDER` draws it without a window

Files: `crates/suzuri_paper/`, `crates/markdown_export/src/page.rs` (a page of another crate's making), `crates/math_render/` (`render_for_paper`), `crates/markdown_live_preview/src/page_layer.rs` (one more owner of a layer), `Cargo.toml` (one member, one path), `crates/zed/Cargo.toml` (one dependency), `crates/zed/src/main.rs` (`init`, after `suzuri_clock::init`), `crates/zed/src/zed.rs` (its namespace in a test), `assets/keymaps/default-*.json`
