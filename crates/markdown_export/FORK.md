# markdown_export

Read the entry you need, not the whole file. It describes; the code decides.

## Export: when it may replace a file

An export replaces only what an earlier export of the same note wrote and nobody has changed since (path, note and checksum are kept in the key-value store), the drawings beside a LaTeX document included. For anything else it asks, and Keep both writes `L05 2.pdf`

The document is made in a temporary folder and put beside the note only when it is whole, so a failed export leaves the last good one. Just before that each place is looked at again (`output::put`): what came or changed there since the export was agreed to stays, and the export says so. A link stays one, and the file it leads to is written, with the rights it had. A folder, and a link that leads to no file, stay as they are, and the export says why it cannot write there.

Code and formulas reach Pandoc as they are written: `preprocess/literals.rs` sets aside everything that `note.rs` reads as one before the first rewrite, and puts it back after the last. Between HTML tags `note.rs` reads as Pandoc does, which reads markdown there; comments and `<pre>` stay raw. The name of a file in an embed is read with its dollar signs in place.

The tests that need Pandoc, Typst or pdftotext say "not tried" when a tool is missing, and fail when `SUZURI_NEEDS_TOOLS` is set.

Files: `crates/markdown_export/src/output.rs`, `crates/markdown_export/src/markdown_export.rs` (`run`)
