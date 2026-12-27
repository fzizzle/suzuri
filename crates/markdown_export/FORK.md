# markdown_export

Read this when you change this crate or when a merge from Zed touches it. It describes; the code decides.

## An export replaces only what an earlier export of the same note wrote and nobody has

An export replaces only what an earlier export of the same note wrote and nobody has changed since (path, note and checksum are kept in the key-value store), the drawings beside a LaTeX document included. For anything else it asks, and Keep both writes `L05 2.pdf`

Files: `crates/markdown_export/src/output.rs`, `crates/markdown_export/src/markdown_export.rs` (`run`)
