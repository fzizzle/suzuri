# json_canvas

Read the entry you need, not the whole file. It describes; the code decides.

## Read-only JSON Canvas viewer

Read-only JSON Canvas viewer (`.canvas`; agents write the file, the view follows it)

Files: `crates/json_canvas/`, `crates/zed/src/main.rs` (`init` after `editor::init`, so it wins over the text editor)

Text and note cards draw their words as a page does: `[[Link]]` as its name, not clickable; a paragraph that is only `$$…$$` as a formula, one paragraph space from the blocks around it. A paragraph of words with formulas in it is drawn with the formulas in the line; its words are written from the events of the one parser that read the whole card. A picture, a link, a footnote, HTML, a bare address, a `$` that closes before a digit (a price), or a formula that does not read stays as it is written. Lists, quotes, tables and headings stay as they are written, formulas included. `PieceFormulas` typesets through a hidden editor, which the canvas keeps subscribed to, since a formula is ready only when that editor says so.
