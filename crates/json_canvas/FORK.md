# json_canvas

Read the entry you need, not the whole file. It describes; the code decides.

## Read-only JSON Canvas viewer

Read-only JSON Canvas viewer (`.canvas`; agents write the file, the view follows it)

Files: `crates/json_canvas/`, `crates/zed/src/main.rs` (`init` after `editor::init`, so it wins over the text editor)

Text and note cards draw their words as a page does: `[[Link]]` as its name, not clickable; a paragraph that is only `$$…$$` as a formula, one paragraph space from the blocks around it. A formula inside a sentence, a list, a quote or a table stays as it is written. The card text is cut at each such formula, so a reference link whose definition sits below the formula shows its brackets above it. `PieceFormulas` typesets through a hidden editor, which the canvas keeps subscribed to, since a formula is ready only when that editor says so.
