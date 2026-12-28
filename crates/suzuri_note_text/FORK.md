# suzuri_note_text

Read the entry you need, not the whole file. It describes; the code decides.

## Properties at the head of a note

One reader of how a note is written: text in, plain data out, with no editor and no window. `properties` tells whether a note begins with a block of properties (`---` or `+++`) and where it begins and ends in bytes, agreeing with Zed's markdown parser (`tree-sitter-md`) after an optional UTF-8 byte-order mark. `blank_properties` replaces that block with spaces while keeping line breaks and every byte offset in the body the same, so markdown parsers do not read properties as text or mistake two `---` rules in the middle of a note for properties. `without_properties` returns the body after the block.

Files: `crates/suzuri_note_text/`
