# suzuri_lamp

Read this when you change this crate or when a merge from Zed touches it. It describes; the code decides.

## The lamp

The lamp (`lamp::TheLamp`, "the lamp" in the command palette): a line at the foot of the page on which the light goes from noon to night, with the arrows or the mouse. Enter leaves it so, Escape takes it back to how it was, Space held shows sheets and figures as printed. The colours are worked out from the user's light and dark theme, and are exactly those at the two usual places. Between a light and a dark ground nothing rests: a horizon crosses the page. What was kept is in the key-value store, never in the settings, and choosing another theme puts the lamp out. The stills, in windows that are never shown: `cargo run -p suzuri_lamp --example lamp_stills -- DIRECTORY`. The tests of the crate press the keys of the real default keymap, so those fail if a merge drops the `Lamp` context

Files: `crates/suzuri_lamp/` (`color.rs` the contrasts, `lamp.rs` how it moves and what it keeps, `ui.rs` the line and the horizon), `Cargo.toml` (a member, a path), `crates/zed/Cargo.toml` (one dependency), `crates/zed/src/main.rs` (`init`), `assets/keymaps/default-*.json` (context `Lamp`)
