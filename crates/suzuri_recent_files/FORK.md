# suzuri_recent_files

Read this when you change this crate or when a merge from Zed touches it. It describes; the code decides.

## Open Recent File

Open Recent File: the files opened lately in any window, with Clear Recent Files in the palette (#243, adapted from Zeo). Its list is a database domain of its own, since Zed's `recent_navigation_history` is per workspace

Files: `crates/suzuri_recent_files/`, `crates/zed/src/main.rs` (`init`), `crates/zed/src/zed/app_menus.rs` (menu entries)
