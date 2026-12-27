# json_canvas

Read this when you change this crate or when a merge from Zed touches it. It describes; the code decides.

## Read-only JSON Canvas viewer

Read-only JSON Canvas viewer (`.canvas`; agents write the file, the view follows it)

Files: `crates/json_canvas/`, `crates/zed/src/main.rs` (`init` after `editor::init`, so it wins over the text editor)
