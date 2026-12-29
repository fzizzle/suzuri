# json_canvas

Read the entry you need, not the whole file. It describes; the code decides.

## Read-only JSON Canvas viewer

Read-only JSON Canvas viewer (`.canvas`; agents write the file, the view follows it)

Files: `crates/json_canvas/`, `crates/zed/src/main.rs` (`init` after `editor::init`, so it wins over the text editor)

Text and note cards draw their words as a page does: `[[Link]]` as its name, not clickable; a paragraph that is only `$$…$$` as a formula with the paragraph space around it. Code, quotes, tables, pictures and formulas inside a sentence stay as text. The card text is cut at each such formula, so a reference link whose definition sits below the formula shows its brackets above it. `PieceFormulas` typesets through a hidden editor, which the canvas keeps subscribed to, since a formula is ready only when that editor says so.
