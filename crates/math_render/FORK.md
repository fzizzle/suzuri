# math_render

Read this when you change this crate or when a merge from Zed touches it. It describes; the code decides.

## LaTeX math rendering for live preview

LaTeX math rendering for live preview. A formula that RaTeX refuses is read once more with `_ ^ & # %` drawn as they are in `\text{…}`, common commands defined on demand (`more_commands.rs`), and unknown commands drawn alone in code letters (`literal_text.rs`, `RenderedMath::unknown`)

Files: `crates/math_render/`

## Room around operators inside a font command (`\mathrm{A + B \to C}`)

Room around operators inside a font command (`\mathrm{A + B \to C}`), which RaTeX leaves out

Files: `crates/math_render/src/font_spacing.rs`

## Where the rows of a drawn derivation are

Where the rows of a drawn derivation are, so that the voice's line can lie beside one of them

Files: `crates/math_render/src/row_places.rs`, `crates/math_render/src/cover_rows.rs` (`blank_rows_of_only_environment`), `crates/math_render/src/math_render.rs` (`RenderedMath::rows`)
