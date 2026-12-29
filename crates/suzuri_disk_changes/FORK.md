# suzuri_disk_changes

Read the entry you need, not the whole file. It describes; the code decides.

## Notes changed or deleted somewhere else while open

Notes changed or deleted somewhere else while open: autosave, saving by hand and closing a tab look at the file before writing (also when the file is older than the last save here); changes in different blocks of a Markdown note are joined by themselves, unless the other version takes out what was written here or can be a file that was not written to its end; for anything else saving waits and a line between the page and the status bar says so for as long as it lasts, also after a restart, about the note in front (it is no notification, which would lie over what is being written; `the_notice_covers_nothing` fails if a merge drops it), with "Keep both" / "Take the other one" (other files: "Keep this one"), "Keep it" for a deleted note and "Try again" when saving fails; Ctrl+S on such a note keeps both, and closing its tab offers that first (`KeepsBoth`, which each pane is told of); a named note without a file gets one by itself; quitting and closing a window write what was typed last to the file, where Zed keeps it to itself until the next start (the tables in `src/tests/rules/written.rs` fail if a merge drops it); notebooks follow their file (upstream's never noticed a change, and were dirty from the moment they opened, so closing one overwrote it)

Files: `crates/suzuri_disk_changes/`, `crates/suzuri_kept/` (`join.rs` joins whole blocks), `crates/editor/src/items.rs` (`look_at_files`, `save`, `restore_serialized_buffer_contents`), `crates/workspace/src/item.rs` (`look_at_files`), `crates/workspace/src/workspace.rs` (`notice_strip`, `autosave_before_closing`), `crates/language/src/buffer.rs` (`reload_impl`: a file rewritten in another encoding), `crates/workspace/src/pane.rs` (`KeepsBoth`, `save_item`, words of the two dialogs, and one word each in the tests of `workspace.rs` and `crates/zed/src/zed.rs`), `crates/repl/src/notebook/notebook_ui/disk_sync.rs`, `crates/repl/src/notebook/notebook_ui.rs` (tagged hunks), `crates/repl/src/notebook/cell.rs` (`CodeCell::new`), `crates/repl/Cargo.toml`

## Cancel at Quit keeps every window open

Cancel in any window keeps all the windows open, even a page where the student chose “Don’t Save”. Files already saved stay saved. “Take the other one” replaces the page at once, and one Undo brings back its previous words. If a project loses its connection, closing a tab or window and Quit ask before giving up unsaved words. A second Quit opens no second question. A question names the note and covers every view of the same text, also a copy with the same words in another window. After the last question and the last write, Quit looks at every window again. It asks again if words typed since then or a note deleted elsewhere would be lost. Zed closes the windows that answered first.

Files: `crates/workspace/src/workspace.rs` (`prepare_window_to_close`, `save_all_with_answers`), `crates/workspace/src/quitting.rs` (`prepare_windows_to_quit`, `at_risk`), `crates/workspace/src/pane.rs` (`file_names_for_prompt`, `save_or_discard`), `crates/workspace/src/texts_then.rs` (`TextsThen`), `crates/suzuri_disk_changes/src/tests/rules/closing.rs` (`of_quitting_with_several_windows_or_tabs`, `of_quitting_while_a_question_stands`, `of_a_note_changed_or_deleted`, `of_pages_without_a_file_full_disks_and_second_tabs`)

## What came into an open note from elsewhere has a thin stroke beside it until it was read

What came into an open note from elsewhere has a thin stroke beside it until it was read, and one of the strokes says since when (idea 17, "two pens"). It only shows: how a change is joined and kept is not its business. The time is that of the commit for what git brought (blame), else that of the file; which computer it was is not known, as the commits of auto sync do not name it. More than a third of the paragraphs new: no strokes, also for the savings of the next ten minutes; after that the rewrite is forgotten. Nothing while a part of the note is off the page. What was not read is in the `.seen` folder of the kept versions (`.unread`)

Files: `crates/suzuri_disk_changes/src/arrivals.rs` (what came in), `crates/suzuri_disk_changes/src/strokes.rs` (drawing, and when it counts as read), `crates/suzuri_disk_changes/src/ago.rs`, `crates/suzuri_kept/src/unread.rs`, `crates/markdown_live_preview/src/page_layer.rs` (`LayerOwner::Elsewhere`)

## A rename keeps the links of notes

A note or folder that is renamed or moved takes its links along: every link that led somewhere leads to the same file afterwards. `project::on_rename` is the one way in, so the file list, a drag and undo all pass it. `suzuri_note_text` decides what is refused, asked and written; `suzuri_disk_changes` reads the files, asks, and writes each note once the move is made, after checking it again. The Markdown language server is not asked to edit links itself: there is one writer.

Files: `crates/suzuri_disk_changes/src/rename_links.rs`, `crates/suzuri_note_text/src/rename.rs`, `rename_decision.rs`, `crates/project/src/project.rs` (`rename_entry`), `lsp_store.rs` (`will_rename_entry`)
