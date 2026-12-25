# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

The shared agent rules (Rust conventions, GPUI primer, PR hygiene) live in
`AGENTS.md`, upstream Zed's file (it replaced `.rules` in zed#66716). They apply here too:

@AGENTS.md

Per `AGENTS.md`, do not edit it inline during feature work — propose additions in
the PR description instead. The fork's one delta there is the removal of upstream's
README review-banner rule (`7b71f9e3c5e`); a merge that brings it back resolves by
dropping it again. Upstream deleted its `CLAUDE.md`, so every merge that touches it
is a modify/delete conflict: keep ours. This file (`CLAUDE.md`) is the Suzuri-specific
layer and is safe to edit.

## What this repository is

Suzuri is a **fork of [Zed](https://github.com/zed-industries/zed)** that turns it into
a research writing environment: an Obsidian-style live-preview markdown editor. It tracks
Zed's `main` and merges upstream. Almost everything in `crates/` (243 crates) is upstream
Zed and should be treated as vendor code.

The fork's own changes are small and additive:

| Area | Files |
| --- | --- |
| Live preview (the feature) | `crates/markdown_live_preview/` |
| Mermaid's `layered` layout, the stand-in for ELK, whose EPL-2.0 port a GPL build cannot ship (#227). `test_mermaid_layered_layout_is_available` fails if a merge drops it | `crates/mermaid_render/Cargo.toml` (one feature) |
| LaTeX math rendering for live preview. A formula that RaTeX refuses is read once more with `_ ^ & # %` drawn as they are in `\text{…}`, common commands defined on demand (`more_commands.rs`), and unknown commands drawn alone in code letters (`literal_text.rs`, `RenderedMath::unknown`) | `crates/math_render/` |
| `<br>` in a note begins a new line, also in a list item or a box; the mark shows only on the line being edited, where its `>` ends the row (`FoldPlaceholder::breaks_line`, wrapped part by part) | `crates/markdown_live_preview/src/line_break.rs`, `crates/editor/src/broken_lines.rs`, `wrap_map.rs`, `fold_map.rs` |
| Diagrams with a slider in a note: a page that holds one finished SVG for each setting (`<script id="frames">`) is read, never run, and drawn as shapes, without a texture; the slider below it can play, at five speeds (`diagram_speed`, or `0.5x` in the line), and by itself where the line says `autoplay`. Named by an iframe, an embed or the picture beside it; an export gets the start setting as a picture | `crates/markdown_live_preview/src/frames_page.rs` and `frames_page/` (reading, drawing, the block, the slider, playing, the words in a line), `crates/markdown_live_preview/src/markdown_live_preview.rs` (`BlockRenderKind::SliderPage`), `crates/markdown_export/src/preprocess.rs` (`place_drawing`) |
| PDF viewer (adopted from zed#51040) | `crates/pdf_viewer/` |
| Live Typst/LaTeX preview | `crates/typeset_preview/` |
| Read-only JSON Canvas viewer (`.canvas`; agents write the file, the view follows it) | `crates/json_canvas/`, `crates/zed/src/main.rs` (`init` after `editor::init`, so it wins over the text editor) |
| Local graph: the notes linked to and from the active note, in a split that follows it (Document → Show Local Graph). Links are read from disk and resolved with live preview's `WikilinkTarget`, so a wikilink is drawn to the note that clicking it opens (markdown-link paths are matched as written, without the filesystem's case folding) | `crates/note_graph/`, `crates/markdown_live_preview/src/markdown_live_preview.rs` (`WikilinkTarget`), `crates/zed/src/main.rs` (`init`) |
| Lists of results are for looking: a folder search, references, diagnostics, bookmarks, git changes and an agent's changes show the files themselves, and typing over them changed notes unnoticed. They are read only unless `edit_in_results` is on (Settings → Suzuri). Typing or pasting over a folder search starts the next search, Enter opens the note with one cursor and nothing selected, and the replace row, undo and restoring a git change work as before because they ask `is_locked` instead of `read_only` (saving asks `capability`, as for a page of reading mode, which `is_locked` counts as locked). A quick fix chosen from its menu works there too. Undo in a list takes back only the list's own last change, not what was written in the notes since. The inline assistant does not open in a read-only editor. Enter held down stays with what had the focus when it was pressed, because its repeats put line breaks into the note it had opened. Dragging selected text, `editor::InsertSnippet` and composing a completion now respect a read-only editor, which upstream's do not. A new view of several files calls `set_is_results_list` | `crates/editor/src/editor.rs` (`set_is_results_list`, `is_locked`, `replace_ranges`, `undo`, `start_transaction_at`, `move_selection_on_drop`, `insert_snippet_with_autoindent`), `completions.rs`, `code_actions.rs`, `split.rs`, `element.rs` (`register_actions`), `items.rs`, `git.rs`, `navigation.rs`, `bookmarks.rs`, `editor_settings.rs`, `results_list_tests.rs`, `crates/search/src/project_search/`, `crates/search/src/project_search.rs` (one line each for the mark, the subscription and the paste), `crates/diagnostics/`, `crates/git_ui/src/diff_multibuffer.rs`, `conflict_view.rs`, `crates/agent_ui/src/agent_diff.rs`, `inline_assistant.rs`, `crates/gpui/src/window.rs` (`focus_at_key_press`), `crates/settings_ui/src/suzuri_page.rs` |
| Concealment + highlight hooks live preview needs | `crates/editor/src/display_map.rs`, `display_map/fold_map.rs`, `fold.rs`, `crates/editor/src/selections_collection.rs` |
| Native per-line typography and visual row geometry | `crates/editor/src/display_map.rs`, `crates/editor/src/display_map/wrap_map.rs`, `crates/editor/src/editor.rs`, `crates/editor/src/element.rs`, `crates/editor/src/element/header.rs` (sticky scroll keeps base typography), `crates/editor/src/scroll.rs`, `crates/editor/src/scroll/autoscroll.rs`, `crates/terminal_view/src/terminal_element.rs` |
| Inline code in its own font (`markdown_preview.code_font_family`) within a line of prose: a highlight can name a font family, and soft wrap measures that text in it. `test_inline_code_is_drawn_and_wrapped_in_the_code_font` fails if a merge drops either half | `crates/gpui/src/style.rs` (`HighlightStyle::font_family`), `crates/editor/src/display_map/wrap_map.rs`, `crates/editor/src/display_map.rs` (`refresh_wrap_font_highlight`), `crates/editor/src/editor.rs`, `crates/terminal_view/src/terminal_element.rs` (one initializer) |
| Bold, italic and heading text in a note wraps at the width it is drawn in. Without it a row of bold words ends past the edge of the column, and the page can be moved sideways. A row is measured again only when what is bold in it changes. `test_bold_words_wrap_at_their_own_width` fails if a merge drops it | `crates/editor/src/display_map/wrap_faces.rs`, `crates/editor/src/display_map/wrap_map.rs` (`Face`), `crates/editor/src/display_map.rs`, `crates/markdown_live_preview/src/markdown_live_preview.rs` (`apply_heading_line_styles`) |
| Native heading search reveal and Vim integration regressions | `crates/editor/src/editor.rs` (`selection_is_from_search`), `crates/vim/src/test.rs`, `crates/vim/src/test/native_markdown.rs`, `crates/vim/Cargo.toml` (test-only live-preview dependency) |
| Optional plain block quote geometry | `crates/markdown/src/markdown.rs` (style overrides preserve shared renderer defaults) |
| Rows of any height: room above and below a line's text, and blocks drawn at their own height instead of rounded up to whole rows. The row heights are kept until the text, the blocks or the styles change. `test_room_around_lines_and_blocks_at_their_own_height` fails if a merge drops it | `crates/editor/src/display_map/row_layout.rs`, `crates/editor/src/display_map.rs` (`VisualRowMap::new`, the two snapshots), `crates/editor/src/display_map/block_map.rs` (`version`), `crates/editor/src/element.rs` (`text_viewport_y`, `measured_blocks`, `paint_highlighted_range`) |
| Blocks are measured before they are drawn, a few milliseconds a frame while the page is still, so that the places of what is further down are right from the start. A formula tells its height as soon as it is typeset, which begins with the ones nearest to the window. What is on the screen stays, because the scroll position goes with its line. `test_formulas_count_with_their_height_before_they_are_drawn`, `test_callouts_and_tables_are_measured_before_they_are_drawn` and `test_the_screen_stays_when_heights_above_become_known` fail if a merge drops it | `crates/editor/src/blocks_ahead.rs`, `crates/editor/src/element.rs` (the tagged part at the end of `render_blocks`), `crates/editor/src/display_map/row_layout.rs` (`set_block_heights_ahead`), `block_map.rs` (`custom_block_rows`), `fold_map.rs` and `wrap_map.rs` (widths of formulas in a line, told by an owner), `crates/markdown_live_preview/src/heights.rs` (what is measured how) |
| On a page the keys go on by whole screens, the same ones in both directions, and while the page moves its right edge shows the chapters and what is in the window. Let go near a chapter the page comes to it, for which the Wayland client tells when the fingers leave the touchpad; a wheel never settles. What of the window belongs to another screen is covered, and a cursor that is put there uncovers it. What lies on the foot, like a question in a narrow window, covers and moves nothing (`test_a_question_at_the_foot_of_a_turned_page_moves_nothing`). `test_the_same_screens_forward_and_back`, `test_a_page_that_is_let_go_settles` and `test_the_edge_is_there_while_the_page_moves` fail if a merge drops it, but none sees the Wayland part | `crates/markdown_live_preview/src/reading/` (`screens.rs`: where the note is cut; `journey.rs`: the page on its way, and the covers; `edge.rs`, `names.rs`: what is drawn, and the mouse; `settling.rs`: the rule), `crates/editor/src/display_map/row_layout.rs` (`RowsId`), `crates/gpui_linux/src/linux/wayland/client.rs` (`scroll_has_ended`) |
| One baseline for a row: words in another face or font (bold, code) and characters from a fallback font stand level with the row's own text font, though a hidden mark cuts the row into pieces. `test_a_row_of_several_fonts_has_one_baseline` fails if a merge drops it | `crates/editor/src/element/row_baseline.rs`, `crates/editor/src/element.rs` (`from_chunks`, the letter in a block cursor); `crates/markdown_live_preview/src/level_text.rs` does the same for pieces that are elements (titles of callouts, cells of tables, the pinned question) |
| Lists that hang while writing: a wrapped item goes on under its words. The space after the mark is a placeholder that ends at a whole number of spaces, and the wrapped rows stand in by as many. `test_a_wrapped_item_goes_on_under_its_words` fails if a merge drops it | `crates/editor/src/hanging_lines.rs`, `crates/editor/src/display_map/fold_map.rs` (`hangs_line`), `crates/editor/src/display_map/wrap_map.rs`, `crates/editor/src/element.rs` (`from_chunks`), `crates/markdown_live_preview/src/list_hang.rs` |
| Derivations set like a page of a book, in reading view only: the equals signs of all steps under each other, the reason beside its formula in quieter ink, a formula that is too wide cut at its signs, a boxed result larger and without its box. What counts as a step is written at the top of `book.rs`. A reason written over several lines stands in on each of them (`test_no_line_of_a_reason_is_under_its_formula`). The mark of a kept answer does not count there (`test_a_kept_answer_leaves_the_page_set_as_it_was`). `markdown_live_preview.reading.set_like_a_book` turns it off. A numbered formula keeps its number at the edge of the column in every form, a cut one beside its last row (`test_a_number_is_at_the_edge_whatever_the_form_is`). What the page draws is then not what the note says, so `FormulaOnPage` has both (`source`, `written`) and `redrawn` leads from a place of the note to those drawn; a cut formula has no `rows`, for it is one row of the note (`test_a_cut_formula_is_one_row_of_the_note`). The study finds its signs through it (`places_in` in `look.rs`; `names_are_those_of_the_note_where_the_page_cuts_a_row`). The reason stays text of the editor and the formula its block, so a merge must keep two things in the shared editor. Lines stand in without a space being written (`set_line_indents`, `test_a_line_stands_in_and_stays_as_it_is_written`), also when one of them is at the top of a page (`text_at_top`). And a page lays out a few rows below the window (`rows_below` in `element.rs`), or a formula is missing as long as only the first line of its reason is in view (`test_a_formula_is_drawn_when_its_reason_begins_at_the_bottom`) | `crates/markdown_live_preview/src/reading/book.rs`, `reading/place.rs` (`hold_page`), `heights.rs`, `crates/math_render/src/relations.rs`, `crates/editor/src/line_indents.rs`, `crates/editor/src/element.rs`, `crates/editor/src/scroll.rs`, `crates/editor/src/display_map/inlay_map.rs`, `crates/settings_content/`, `assets/settings/default.json` |
| Room around operators inside a font command (`\mathrm{A + B \to C}`), which RaTeX leaves out | `crates/math_render/src/font_spacing.rs` |
| Reading mode (Ctrl+E, Cmd+E on the Mac): the notes of a window as finished pages, without source or cursor, and without gutter, toolbar and status bar around them. The page has measures of its own (Obsidian's), a column in the middle, the room of its parts instead of blank lines, and boxes for callouts. The text stays where it is on the screen when switching, but for what the cursor needs to be in view when writing goes on, the keys scroll (one that goes on never turns a page back, also where a sheet or a cover ends it: `test_a_key_that_goes_on_never_turns_back`), a click opens a link, and only the tick of a task can be changed. `test_every_note_of_the_window_follows`, `test_the_place_stays_when_switching` and `test_parts_stand_as_far_apart_as_they_should` fail if a merge drops it, and `test_a_page_is_read_not_written` and `test_a_page_is_in_the_middle_and_can_be_clicked` if one drops the editor's part. The tests in `tests/reading_slider.rs` hold it together with the diagrams: whatever gives the note the keys goes through `take_keys`, or a diagram takes them back. What lies under a pinned question counts as not seen: `test_nothing_is_missed_under_a_pinned_question` fails if a merge drops it. No cursor shows where a list of results has led, so that text is marked until the next key or click, and a callout around it is unfolded: `test_a_result_is_marked_until_the_next_key_or_click`, `test_a_result_in_a_callout_is_brought_into_view` and, in search, `test_a_page_is_told_what_was_found` fail if a merge drops it. A window that was reading reads again after a start, written down for each workspace in a table whose rows go with the workspace (`test_a_window_reads_again_after_a_start` and its neighbours in `tests/reading.rs` fail if a merge drops it) | `crates/markdown_live_preview/src/reading.rs` and `reading/` (state; `behaviour.rs`, `place.rs`, `links.rs`, `search.rs`: what it does; `measures.rs`; `page.rs`: `Look`, which everything drawn asks for its font, sizes and colours, and `Plan`, the room and the indentation; `marks.rs`, `callout.rs`, `table.rs`, `kept.rs`: which windows read, over a restart), `crates/markdown_live_preview/src/markdown_live_preview.rs` (`look`, `is_read`), `crates/editor/src/page.rs` (what an editor that is a page leaves out; `is_page` in the crates below asks it; `show_result`, called by `open_buffers_in_workspace` and `crates/search/src/text_finder/delegate.rs`) and `page_column.rs`, `crates/editor/src/element.rs` (`page_margin`, `text_origin`), `crates/editor/src/display_map/wrap_map.rs` (`is_indentation`), `crates/editor/src/editor.rs` (`hide_local_cursors`), `crates/workspace/src/` (`item.rs`, `pane.rs`, `toolbar.rs`, `workspace.rs`), `crates/title_bar/src/application_menu.rs` and `crates/zed/src/zed/app_menus/document_menu.rs` (the tick in the menu), `crates/settings_content/src/settings_content.rs`, `assets/settings/default.json`, `assets/keymaps/default-*.json` |
| A note is written in the column it is read in, and pictures, diagrams, formulas and tables stand in its middle, in both modes. `markdown_live_preview.column` turns the column off for writing. Anything shown in the gutter, line numbers for example, does so as well, and other files never have one. The menu of the mouse and the box for a question count from the text of the column. The rows of a column are wrapped to fit it, so the width the page can be scrolled sideways is at most the column: a paragraph of formulas that was never on the screen is measured much wider (a formula has its width only once it was drawn), and typing in the note slid the page by one sign. `test_a_note_is_written_where_it_is_read`, `test_figures_formulas_and_tables_stand_in_the_middle`, `test_the_centred_layout_adds_nothing_to_a_column` and `test_typing_never_moves_the_column_sideways` fail if a merge drops it | `crates/markdown_live_preview/src/column.rs` (who has a column; `TextRoom`, which every block asks where the text beside it begins and ends), `crates/markdown_live_preview/src/reading/measures.rs` (`column`), `crates/editor/src/page_column.rs` (`page_column`, `shows_gutter`), `crates/editor/src/mouse_context_menu.rs` and `element.rs` (`text_left`, and the tagged limit of the scroll range), `crates/workspace/src/item.rs` and `workspace.rs` (`is_in_column`), `crates/markdown/src/markdown.rs` and `mermaid.rs` (`centered_diagrams`), `crates/settings_content/src/settings_content.rs`, `assets/settings/default.json` |
| The bar with the open files can be there only while it is needed: `tab_bar.show` takes `"when_several"` besides `true` and `false`. Each pane decides for itself, a pinned tab or a file dragged over the pane brings the bar too, and reading mode keeps it. What stands in for the bar (the icon and the unsaved name in the path) and Toggle Tab Bar ask whether it is seen, not the setting. `test_the_bar_is_there_while_several_files_are_open`, `test_what_goes_by_the_bar_asks_whether_it_is_seen` and `test_older_settings_files_stay_valid` fail if a merge drops it | `crates/settings_content/src/tab_bar.rs` (`TabBarVisibility`), `crates/workspace/src/pane/tab_bar_visibility.rs`, `crates/workspace/src/pane.rs`, `crates/editor/src/tab_bar.rs`, `crates/editor/src/items.rs` and `element.rs`, `crates/settings/src/vscode_import.rs`, `crates/settings_ui/src/`, `assets/settings/default.json`, `docs/src/` |
| An element drawn over the top of an editor's text, moving none of it: the question kept in view while it is solved, and the line and the words of the voice mode. It is also told where each row of the text is drawn (`Editor::drawn_text`), which has to agree with `element.rs`; `test_the_text_is_where_the_editor_says` in `markdown_live_preview` fails if it does not | `crates/editor/src/text_overlay.rs` (`TextOverlay`, `DrawnText`), `crates/editor/src/editor.rs` (field and exports), `crates/editor/src/element.rs` (one call in `prepaint`, one in `paint`); the strip itself is `crates/markdown_live_preview/src/question_strip.rs`, and what it shows, the asking sentences of a question or of the part being worked on, is found in `question_strip/asked.rs` |
| A search starts with what the reader sees selected, not with the source of the widget the cursor is in. `test_a_search_starts_with_what_is_selected` fails if a merge drops it | `crates/editor/src/items.rs` (`query_suggestion`), `page.rs` (`selection_to_search`), `editor.rs` (`Addon::selected_on_page`) |
| Changes of the settings and the keymap go on being noticed after the file was replaced, as every atomic write does. `test_watch_config_file_goes_on_after_the_file_was_replaced` fails if a merge drops it | `crates/settings/src/settings_file.rs` (`watch_config_file`) |
| Voice mode: talking with Claude about the open note, aloud or in writing (see "Voice mode") | `crates/suzuri_voice/` (the talk, what Claude is sent, the sound), `crates/suzuri_voice_ui/` (what is drawn and the keys), `crates/suzuri_voice_helper/` (the speech program), `Cargo.toml` (three members, three paths), `crates/zed/Cargo.toml` (one dependency), `crates/zed/src/main.rs` (`init`, after `markdown_live_preview::init`), `crates/zed/src/zed/app_menus/document_menu.rs` (two entries) |
| A practice exam with the questions of a note: one at a time, the answers covered, a thread that burns down beside them (action `clock::AnExam`, only while a note is read). Its keys are bound in the context `markdown_exam`, after those of reading, which they stand over. The clock is the time of day, so sleep and a restart count. `cargo run -p suzuri_clock --example exam_stills -- FOLDER` draws it without a window | `crates/suzuri_clock/`, `Cargo.toml` (one member, one path), `crates/zed/Cargo.toml` (one dependency), `crates/zed/src/main.rs` (`init`, after `markdown_live_preview::init`), `crates/zed/src/zed.rs` (its namespace in a test), `assets/keymaps/default-*.json` |
| A sheet of an exercise to print: a PDF with the working of the covered steps as empty lines (action `paper::Print`; `paper::CoverThisStep` covers one; both only while a note is read). Afterwards the steps are uncovered one at a time beside it, with keys in the context `markdown_paper`, and what went wrong is empty again on the next sheet, kept in the database. Pandoc and Typst make it, as for an export. `cargo run -p suzuri_paper --example sheet_stills -- FOLDER` draws it without a window | `crates/suzuri_paper/`, `crates/markdown_export/src/page.rs` (a page of another crate's making), `crates/math_render/` (`render_for_paper`), `crates/markdown_live_preview/src/page_layer.rs` (one more owner of a layer), `Cargo.toml` (one member, one path), `crates/zed/Cargo.toml` (one dependency), `crates/zed/src/main.rs` (`init`, after `suzuri_clock::init`), `crates/zed/src/zed.rs` (its namespace in a test), `assets/keymaps/default-*.json` |
| What the exam asks live preview: to keep a part of a note off the page, also inside a callout, while the text and what is saved stay as they are, and how the question strip reads a note. `test_a_layer_can_keep_a_part_of_the_note_off_the_page` fails if a merge drops it. The reader's own sheet that an exam or the covers of a paper lift is put aside, stays remembered with the note and is laid again when they end (`put_sheet_aside`, `lay_sheet_again` in `sheet.rs`); `test_a_note_left_during_an_exam_keeps_the_readers_sheet` (suzuri_clock) fails if a merge drops it | `crates/markdown_live_preview/src/page_layer.rs` (`hide_on_page`, `OffPage`), `markdown_live_preview.rs` (`question_text`; `apply_decorations` and `apply_heading_line_styles` ask `OffPage`), `reading/page.rs` (`Plan::new`), `sheet.rs` (`show_and_cover_below`), `ask_again.rs` (`LineMark`), `reading.rs` (`read`) |
| Text from elsewhere uncovers nothing: when a file is read again, or another version is joined into the page, the reader's sheet stays at the same line (also one that is aside or remembered), and the covers of a paper and of an exam stay; where the text around a boundary was rewritten more is covered, not less. What the reader changes lifts the sheet as before. A text that is empty leaves the sheet as it was laid and remembered, all covered until text is there again (`test_a_note_emptied_for_a_moment_keeps_the_sheet`). The cursor is put back before the edit is heard of, and is no jump of the reader's until the sheet has been carried over (`is_behind`, `test_a_sheet_stays_when_the_note_is_emptied_and_written_again`). A reload is told by the buffer being as saved, a joining has to say so (`came_from_elsewhere`), which new code that writes other text into an open note does too. An exam finds its question again by what it asks itself, without its number and without what is given above it, and keeps all of the note covered while the questions cannot be told apart (`test_a_list_keeps_the_question_that_is_asked`, suzuri_clock). The stand is put away by any change. `test_text_from_elsewhere_leaves_the_sheet` and `a_sheet_stays_over_what_it_covers` fail if a merge drops it | `crates/markdown_live_preview/src/sheet.rs` (`is_text_from_elsewhere`, `boundary_in`), `crates/suzuri_disk_changes/src/suzuri_disk_changes.rs` (`put_on_page`), `crates/suzuri_paper/src/cover.rs` (`cover_anew`), `crates/suzuri_clock/src/exam.rs` |
| What the voice mode asks live preview: which paragraph, formula, row of a derivation or picture is where on the page (`page.rs`), where the sheet begins, which file a link leads to, and room for another crate to draw over a note (`page_layer.rs`). That crate goes through the layer because the editor has room for one overlay, and Escape has to reach the topmost thing first | `crates/markdown_live_preview/src/page.rs`, `page_layer.rs`, `formula_text.rs`, `sheet.rs` (`covered_from`), `note_files.rs` (`find_linked_file`), `question_strip.rs` (hands its strip to the layer), `markdown_live_preview.rs` (exports, fields of the addon, `page::placed_block` and `placed_ink` around drawn blocks) |
| The line: one line that opens in the page (action `the_line::Open`; Ctrl+P, Cmd+P on the Mac, and again to close it), finds an exercise from its question or a formula from a piece of it, and grants a wish in ordinary words ("wider", "cover the rest"). A wish for something of another crate goes by the name of the action and is offered only where that action can be done, so a renamed action loses its wish without an error: the list is `wishes.rs`. A command is meant only by its words as they are or a beginning of them, never by another form ("closed" does not close: `test_enter_does_no_command_for_another_form_of_its_word`). Beside the notes it finds every other file by its name alone (`files.rs`): recent ones first, `name:12`, a way with slashes, a `.study` file only by its ending, and ten or more files of a folder that differ only in their numbers as one row, PDFs never. Ctrl+Enter opens it beside the note: that is `menu::SecondaryConfirm`, which the keymaps have for everything. The key is the file finder's, so it is bound after it in the default keymaps with `only_around_notes`: in a folder of code with no note in front the line lets it go on to the finder, the command opens the line anywhere, and the other base keymaps unbind it and keep their key. `TheLine > Editor` binds it again, or `menu::SelectPrevious` would move up in the line. `keys_tests.rs` presses these keys over the real keymaps and fails if a merge drops one. What the file finder can do and the line cannot, by choice: letters left out of a word, several files at once, places outside the open folders, hidden and ignored files, a file with another ending or in a folder that is typed, and a preview. The notes are read anew at each start, at low priority; only which files were open is kept, in `line/` of the data folder, beside `other-words.json`, which the user may write. `cargo run -p suzuri_line --example the_line -- FOLDER` draws it without a window. A number typed by itself finds itself before the end of a name (`B3`), and a heading that says all that was typed brings its exercise first (`test_a_typed_number_and_heading_bring_their_exercise_first`) Room that was open in the page already, as under a paragraph in two versions, is lent to the line and not taken: it is noted when the line first opens its own, and put back as it was, unless the text changed (`test_escape_gives_back_the_room_that_was_open`, `the_line_gives_the_room_back` in suzuri_disk_changes, which fail if a merge drops it). "sheet" (`markdown::ToggleSheet`) and "good night" (`study::GoodNight`) are wishes in `wishes.rs`, and `help.rs` groups the wishes and page-row hints with the keys bound on this computer. Typing `?` (or `help`, `commands`, `aide`) in the line shows that list without applying wishes while browsing, narrows as words are typed, runs possible wishes on Enter, explains why unavailable ones cannot run, and stacks sentences under words when the column is narrow (`test_help_opens_narrows_and_goes`, `test_help_tells_the_keys_that_are_set`, `test_help_fits_a_narrow_window`). | `crates/suzuri_line/`, `Cargo.toml` (one member, one path), `crates/zed/Cargo.toml` (one dependency), `crates/zed/src/main.rs` (`init`), `crates/zed/src/zed.rs` (its namespace in a test) |
| What the line asks of shared crates, which a merge must not drop: room that opens between two rows of a note while the text stays as it is (`set_opening`; `test_an_opening_comes_on_top_of_the_room_of_its_line` fails without it), a found piece drawn with its formulas and lights, with headings, the column of a page also where no note is open and the size of its formulas and headings, and the cover below a line, set and taken away | `crates/editor/src/display_map/row_layout.rs` (`DisplayMap::set_opening`, `Editor::set_opening`), `crates/markdown_live_preview/src/found_piece.rs`, `page_layer.rs` (`drawn_column`, `empty_column`, `TextColumn`), `sheet.rs` (`cover_below`, `uncover_below`), `question_strip.rs` (`draw_piece`), `markdown_live_preview.rs` (exports), `crates/theme_settings/src/theme_settings.rs` (exports `adjust_buffer_font_size`) |
| Within reach: the question of a line, its formula in the formula book and its exercise on the sheet (a PDF), each laid beside that line at the right place while Space is held, after what the note's own file says, one Tab after the other. Enter goes there, and Escape comes back. What is not ready when the key goes down does not come in that hold. `cargo run -p suzuri_line --example within_reach -- FOLDER` draws it with real keys and counts the pixels that differ after the key was let go. The second file of the note speaks first (`beside`), then the links in the note, then the formula itself, and only where one place fits; `test_the_same_formula_in_another_hand` holds what counts as the same. Nothing of the note moves: what is beside a page is a second drawing of its blocks. PDF pages are read and drawn away from the window, and their pictures are kept up to `MOST_PICTURES` | `crates/suzuri_line/src/reach.rs` and `reach/` (finding, preparing, `hold.rs` for the keys, `moving.rs`, `draw.rs` and `draw/`), `crates/suzuri_study/src/look/elsewhere.rs` (`look_elsewhere`, `Elsewhere`: how another crate hangs its things after the note's own; its stage in `look.rs`), `crates/markdown_live_preview/src/reading/callout.rs` (`callout_look`), `signs.rs` (`is_same_as`), `crates/pdf_viewer/src/page_image.rs` (`page_glyphs`), `Cargo.toml` (one path) |
| The stand: one step of an exercise at a time in large type, to be read from the paper on the desk ("the stand" in the command palette or F9, for a note; one that is being written goes to reading view first, onto the step with the cursor, and stays there after). The clock keeps it away during an exam (`keep_away_while`): an exam leaves the page while the note is written, and without that the two turn each other's page for ever. The step comes without its result, and Space brings the clue, the result and the next step. No letters are smaller than those of the page: what does not fit at that size is left out, and a quiet "…" stands where it was. The last formula of the result is the answer and stays (`test_a_long_step_keeps_letters_that_can_be_read`, `test_what_is_left_out_of_a_step_is_marked_and_the_answer_stays`). A drawing before the result is not on the step: it is what Space held looks at. No footnote mark of the note is shown, also not of a kept answer (`test_a_footnote_mark_is_not_among_the_words`). What a step needs is shown only when the note's `.study` file says so, never guessed, and what would give the result away comes with it. That includes what its lines take from an earlier step by the file's `uses`, under the words the reading view calls it by; it comes with the result when it says what the step ends with or boxes (`test_what_a_step_takes_over_is_shown_as_the_reading_view_calls_it`, `test_what_says_the_result_does_not_walk_over_before_it`). It changes nothing in the note, and Escape gives the page back with the sheet after what was uncovered. Its keys are in the default keymaps because the app drops the bindings a crate makes by itself. F9 works from a cell of a table as from the table's line, which needs bindings of its own for the editor of the cell (`test_f9_in_a_cell_of_a_table_opens_the_stand`). In a note F9 never sets a breakpoint: `editor::ToggleBreakpoint` is unbound there, also while the stand has nothing to show (`suzuri_line/src/keys_tests.rs`). `test_no_two_things_are_in_one_place_while_they_move` and `test_escape_gives_the_page_back_from_anywhere` fail if a merge breaks the movement or the way back | `crates/suzuri_stand/` (`steps.rs` finds the steps, `needs.rs` what they need), `Cargo.toml` (one member, two paths), `crates/markdown_live_preview/src/page_layer.rs` (`LayerOwner::Stand`, and two lines in `draw` that hide a question strip pinned to the top while the stand is there), `formula_text.rs` (text from Markdown, `cached_display_formula`), `question_strip.rs` and `sheet.rs` (made public), `markdown_live_preview.rs` (`leave_table_cell`), `assets/keymaps/default-*.json` (context `SuzuriStand`), `crates/zed/Cargo.toml` (one dependency), `crates/zed/src/main.rs` (`init`), `crates/zed/src/zed.rs` (the list of action groups) |
| Asking what a sign is ("?" on a line of a note in reading view, or a click on the sign). The answer is the name in the note's `.study` file or a clause of the note, with its place. It only quotes and never guesses: without a plain sentence, with two meanings, or with a meaning from another exercise it says so. Enter keeps the answer as a footnote `[^sz-ask-n]`, in the same form as the Obsidian plugin, and writes only while the file is still as it was read. `a_second_meaning_in_other_words_silences_the_first` and `an_answer_is_kept_and_taken_back_byte_for_byte` fail if a merge breaks either. Keys that come back to a closed question, from the command palette or the lamp, go on to the note. What study has beside the page (`PageLayer::drawn_beside`, told before a reason comes) keeps its place: a question stands below or above it, and a kept answer fades until it has gone. `tests/page/margin.rs` fails if a merge drops that (`the_note_has_its_keys_after_the_command_palette`). A question stands clear of what study carries in the margin (`PageLayer::drawn_beside`; `a_click_asks_while_a_result_is_carried`). On a page the footnote at the end has the short name too (`test_a_kept_answer_has_its_short_name_at_its_footnote`), also where two stand side by side, which the grammar reads as one link (`test_footnotes_beside_each_other_both_have_their_mark`) | `crates/suzuri_asked/` (`signs.rs` what counts as one sign, `read.rs` what the note says, `footnote.rs` and `write.rs` what is kept), `Cargo.toml` (one member, one path), `crates/markdown_live_preview/src/page_layer.rs` (`LayerOwner::Asked`, `light_formulas`, `formula_color`), `markdown_live_preview.rs` (a field, the colour of formulas in the text, the short name of these footnotes), `crates/editor/src/text_overlay.rs` (`is_hovered`), `assets/keymaps/default-*.json` (`?` and the context `SuzuriAsked`), `crates/zed/Cargo.toml` (one dependency), `crates/zed/src/main.rs` (`init`), `crates/zed/src/zed.rs` (the list of action groups) |
| Study looks: over a note that has a `.study` file beside it, Space held shows how a row of a formula comes from the one above (its pieces travel) and, under a formula, names its signs, with the part of an SVG figure that a sign speaks of lit and a callout grown to hold the names. A reason whose words stand on the page lights up where it is; only one that is out of sight is written beside or under the row (`look/reason.rs`, held by the tests in `tests/reason.rs`). Tab goes on, Enter keeps the look, a tap turns the page as before. All is drawn over the note in a layer under the voice's: the note's text never changes and nothing runs while nothing moves. It needs of live preview a layer of its own (`LayerOwner::Study` in `page_layer.rs`), where formulas, SVG figures and tinted boxes are on the page (`formulas_on_page`, `figures_on_page`, `tinted_boxes` in `page.rs`) and words with formulas (`FormulaText`, `formula_text.rs`); of `math_render` the cut of a formula into its named pieces (`cut`), which laid over each other are its picture. A merge must keep these, `Window::drop_svgs` and the study's `SUZURI` lines in `crates/zed`; `the_pieces_together_are_the_picture_of_the_formula` (math_render), `test_the_formulas_of_a_page_are_told_with_the_paper_under_them`, `test_the_figures_of_a_page_are_the_svg_pictures`, `test_two_layers_lie_in_the_order_of_their_owners` (live preview) and `test_dropped_svg_goes_after_the_frame_that_no_longer_shows_it` (gpui) fail if one does | `crates/suzuri_study/` (`read/` the second file, `look.rs` the look and its keys, `moves.rs`, `names.rs`, `figure.rs`, `paint.rs`), `crates/math_render/src/pieces.rs`, `sign_places.rs`, `crates/markdown_live_preview/src/page.rs`, `page_layer.rs`, `formula_text.rs`, `crates/gpui/src/window.rs`, `scene.rs`, `crates/zed/src/main.rs` (`init`), `crates/zed/Cargo.toml` (one dependency), `crates/zed/src/zed.rs` (the `study` actions in `test_action_namespaces`), `assets/keymaps/default-{linux,macos,windows}.json`, `Cargo.toml` |
| What a line leans on: at the reader's line, Space held brings the earlier places of the note that it uses, and what a later section needs crosses over when that section begins; over a row with several struck terms the row opens and every reason hangs at its own term. It is all in the study's crate, and needs of live preview the words of a line where they were drawn, to paint them again in another colour (`text_on_page`), the part of the window in which the note is seen (`page_in_sight`), a paragraph of a note as words with formulas (`FormulaText::from_markdown`), and the way to an earlier place and back (`show_text`, `WayBack`), and whether a turned page is still on its way (`is_page_on_its_way`), for what is carried waits for its end; lines under the covers of other screens are not in sight for any of these; of the editor the letters of a part of a row (`DrawnText::words`, `DrawnWords`). `test_words_are_told_where_they_were_drawn` (live preview) fails if a merge drops the words, `enter_goes_there_and_escape_comes_back` (suzuri_study) if it drops the way back. The tests in `tests/leans.rs`, `tests/carried.rs` and `tests/struck.rs` of `suzuri_study` hold the rest | `crates/suzuri_study/src/read/uses.rs` (`uses` of the second file), `crates/suzuri_study/src/look/leans.rs`, `look/carried.rs`, `look/struck.rs`, `crates/markdown_live_preview/src/page.rs`, `formula_text.rs`, `reading/place.rs`, `reading.rs` and `markdown_live_preview.rs` (exports), `crates/editor/src/text_overlay.rs`, `crates/editor/src/element.rs` (`drawn_words`, `text_y_for_row`), `crates/editor/src/editor.rs` (one export) |
| An SVG makes Suzuri read no file: an `<image>` or `<feImage>` is followed only to a picture inside the SVG, never to a path, as usvg's default would. Whatever reads an SVG of the user takes `gpui::usvg_options_without_files`. `test_an_svg_reads_no_file` (gpui) fails if a merge drops it from the renderer | `crates/gpui/src/svg_renderer.rs`, `crates/project/src/image_store.rs` (two readers), `crates/suzuri_study/src/figure.rs` |
| Where the rows of a drawn derivation are, so that the voice's line can lie beside one of them | `crates/math_render/src/row_places.rs`, `crates/math_render/src/cover_rows.rs` (`blank_rows_of_only_environment`), `crates/math_render/src/math_render.rs` (`RenderedMath::rows`) |
| A modifier that is held while an input method writes text is no tap by itself, so that two capitals do not count as Shift twice and start a talk. `test_a_modifier_held_for_text_of_an_input_method_is_no_tap` fails if a merge drops it | `crates/gpui/src/window.rs` (`Window::saw_text_input`), `crates/gpui/src/platform.rs` (`PlatformInputHandler`, two calls), `crates/gpui/src/key_dispatch.rs` (the test) |
| Settings of the voice mode (`voice.model`, `voice.quiet`, `voice.shift_twice`). Their section is not on the page while `disable_ai` is on | `crates/settings_content/src/settings_content.rs` (`VoiceSettingsContent`, its field, its name in `fallible_options`), `crates/settings/src/vscode_import.rs` (one line), `assets/settings/default.json`, `crates/settings_ui/src/suzuri_page.rs`, `crates/settings_ui/src/page_data.rs` (hands `cx` to that page) |
| The words of the Mac when it asks for the microphone, which name Suzuri and not Zed | `crates/zed/resources/info/Permissions.plist` (`NSMicrophoneUsageDescription`) |
| The speech program with its real engines, built on GitHub and put into the Linux tarball and the Mac app (see "Voice mode") | `script/build-voice-helper`, `script/fetch-speech-files`, `.cargo/voice-helper-config.toml`, `script/bundle-linux` and `script/bundle-mac` (blocks that do nothing without `SUZURI_VOICE_PREFIX`), `.github/workflows/suzuri-study-linux.yml`, `.github/workflows/suzuri-study-mac.yml`, `.github/workflows/suzuri-voice-tests-mac.yml` |
| The lamp (`lamp::TheLamp`, "the lamp" in the command palette): a line at the foot of the page on which the light goes from noon to night, with the arrows or the mouse. Enter leaves it so, Escape takes it back to how it was, Space held shows sheets and figures as printed. The colours are worked out from the user's light and dark theme, and are exactly those at the two usual places. Between a light and a dark ground nothing rests: a horizon crosses the page. What was kept is in the key-value store, never in the settings, and choosing another theme puts the lamp out. The stills, in windows that are never shown: `cargo run -p suzuri_lamp --example lamp_stills -- DIRECTORY`. The tests of the crate press the keys of the real default keymap, so those fail if a merge drops the `Lamp` context | `crates/suzuri_lamp/` (`color.rs` the contrasts, `lamp.rs` how it moves and what it keeps, `ui.rs` the line and the horizon), `Cargo.toml` (a member, a path), `crates/zed/Cargo.toml` (one dependency), `crates/zed/src/main.rs` (`init`), `assets/keymaps/default-*.json` (context `Lamp`) |
| A change of theme gives the marks of a note their new colours where they stand, instead of going through the whole note, which cost 18 times a plain picture with 300 formulas. **A new kind of highlight in the preview has to be added to `HighlightColors::paint`, or it keeps the colour of the old theme**; no test notices. `test_recolored_highlights_keep_their_ranges_and_wrapping` (editor) fails if a merge changes `recolor_text_highlights`, and without it the preview does not compile; `test_step_of_the_lamp_does_nothing_for_the_whole_note` fails if a theme goes through the whole note again | `crates/editor/src/display_map.rs` and `crates/editor/src/editor.rs` (`recolor_text_highlights`), `crates/markdown_live_preview/src/markdown_live_preview.rs` (`HighlightColors`, `recolor_highlights`) |
| A window can hold a painted page and paint it again up to a level edge, so that two themes meet on one page, which can only be laid out in one within a frame. What the held page shows has to stay in the atlas: `test_dropped_svg_stays_while_a_page_that_shows_it_is_held` fails if a merge drops that from `reap_dropped_svgs`, after which formulas on the held side would turn into other pictures. `test_held_page_is_painted_on_its_side_of_the_edge_only` holds the rest. A new kind of `Primitive` needs a line in `content_mask` there | `crates/gpui/src/scene/held_page.rs`, `crates/gpui/src/scene.rs` (module and exports), `crates/gpui/src/window.rs` (`last_held_page`, `reap_dropped_svgs`) |
| Sheets and figures in the light of the lamp: a drawing gets the ground and ink of the page and keeps its hues, a photo or scan is only dimmed. The pictures are made once for each side, away from the page, and no pixel is touched while the light moves. `test_an_image_with_other_pixels_is_shown_as_large` fails if `with_pixels` loses the scale, which shows SVG figures at double size; `test_image_is_painted_as_another_one` fails if a merge drops `paint_as` from the painting of `Img`, and `test_the_lamp_lights_every_picture_of_a_note` if a picture of a note no longer goes through it, `test_the_lamp_lights_the_pictures_of_the_stand` (suzuri_stand) if one on the stand does not | `crates/pdf_viewer/src/lamp_pictures.rs`, `crates/pdf_viewer/src/pdf_viewer.rs` (the paper), `crates/markdown_live_preview/src/pdf_page.rs`, `crates/markdown_live_preview/src/markdown_live_preview.rs` (`paint_figure`, twice), `crates/gpui/src/assets.rs` (`with_pixels`), `crates/gpui/src/elements/img.rs` (`PaintImageAs`), `crates/markdown/src/markdown.rs` (`paint_images_as`) |
| A Mermaid diagram keeps its picture until the one for the new theme is ready, and is drawn again only once the theme has settled. Zed throws it away first, so the page jumps. `test_mermaid_keeps_its_picture_while_the_theme_changes` fails if a merge drops either | `crates/markdown/src/mermaid.rs` (`render_again`), `crates/markdown/src/markdown.rs` (`MERMAID_THEME_DEBOUNCE`, `invalidate_mermaid_cache`) |
| Addons hear of an edit before the ranges it touches are worked out: the sheet lifts first, and for the length of the command the hidden comments and the drawn blocks it can reach are source again. The hook is told which editor action it is for; typing, Vim and edits made from code come without one. Vim's visual mode selects source in the same way, by a hook of its own, because it is no edit and leaves the sheet where it is. `test_transactions_do_not_reach_under_the_sheet`, `test_editing_beside_a_hidden_comment_leaves_it_alone`, `test_deleting_below_a_widget_leaves_it_alone` and, in vim, `test_lines_beside_a_widget_go_without_it`, `test_selecting_a_blank_line_leaves_the_widget_below` and `test_selecting_leaves_the_sheet_where_it_is` fail if a merge drops it | `crates/editor/src/editor.rs` (`Addon::before_edit`, `Editor::prepare_edit`, `start_transaction_at`; `Addon::before_selection`, `Editor::prepare_selection`), `crates/editor/src/element.rs` (`register_editing_action`, which stands in for `register_action` in the whole read-write block), `crates/editor/src/input.rs` (`replay_insert_event`), `crates/markdown_writing/src/markdown_writing.rs` (`register`, whose actions the editor does not know), `crates/vim/src/normal/delete.rs` and `crates/vim/src/visual.rs` (deleted lines end where the block ends that the motion took), `crates/vim/src/visual.rs`, `crates/vim/src/vim.rs` (`switch_mode`) and `crates/vim/src/normal/mark.rs` (`create_visual_marks`) for the calls of `prepare_selection`, `crates/markdown_live_preview/src/before_edit.rs`, `crates/markdown_live_preview/src/sheet.rs` |
| The end of a row is the end of its line, not of what a concealment hides after it together with the line break: a comment on the last line, or the note under the sheet. `test_a_line_ends_before_the_comment_below_it` fails if a merge drops it. A selection that ends in hidden lines, or right where they end, keeps its place there, or its end would come before its start and crash the editor; `resolving_selections_keeps_endpoints_in_hidden_lines` and `test_a_match_at_the_end_of_hidden_lines_can_be_selected` fail if a merge drops that | `crates/editor/src/display_map/fold_map.rs` (`FoldPoint::to_inlay_point`, `FoldSnapshot::is_end_of_hidden_lines`, two helpers on `Transform`), `crates/editor/src/selections_collection.rs` (`resolve_selections_via_display_round_trip`) |
| The start of a line is the start of its text, not of the comment or block id hidden above it, which is on the same row: for Home, Select Line, a step up, added cursors, the mouse and columns. Hidden lines at the start of a row stay a place of their own, which a step down or to the left gets to, and where a selection from above ends. `test_a_line_starts_after_the_comment_above_it`, `test_going_up_ends_after_the_comment_above_the_line`, `test_a_click_left_of_a_line_leaves_the_comment_above_it`, `test_words_and_lines_are_selected_past_a_hidden_comment` and `test_selecting_columns_leaves_the_comment_above_a_line` fail if a merge drops it | `crates/editor/src/display_map/fold_map.rs` (`FoldSnapshot::after_hidden_lines`), `crates/editor/src/display_map.rs` (`DisplaySnapshot::after_hidden_lines`, `prev_line_boundary`), and the places that call it: `crates/editor/src/movement.rs` (`up_by_rows`), `crates/editor/src/element.rs` (`point_for_position`), `crates/editor/src/selection.rs` (`before_hidden_lines` and its two calls, `select_columns`), `crates/editor/src/selections_collection.rs` (`build_columnar_selection`), `crates/editor/src/columnar_selection.rs` (`text_start`) |
| An addon can take typed text before it goes to the cursor: over selected table cells it is written in the first of them, and at either end of a drawn table or of the properties, where it would break them, it gets a line of its own. `test_typing_over_selected_cells_replaces_them` and `test_what_is_typed_at_an_end_of_a_widget_gets_a_line_of_its_own` fail if a merge drops it | `crates/editor/src/editor.rs` (`Addon::typed_text`, `Editor::addon_takes_text`), `crates/editor/src/input.rs` (one tagged call each in `replace_text_in_range` and `replace_and_mark_text_in_range`) |
| Columns selected with the mouse start where the button was pressed, also when the press folds lines away above that place. The press is kept as a place in the note, not as a row on the page, which may no longer exist by the next move. `test_columnar_selection_when_lines_are_folded_meanwhile` crashes if a merge drops it, and `test_columns_start_where_the_button_was_pressed` fails | `crates/editor/src/editor.rs` (`PressedColumn`, `ColumnarSelectionState`), `crates/editor/src/selection.rs` (`begin_columnar_selection`, `select_columns`) |
| The mouse can be ahead of the painted page: a press shows and hides source, which moves the rows, and the next event is there before the next paint. A place that goes on to the display map is taken from the painted page to the text and from there to the rows of now. New code that hands the pointer's place to `select` or to anything else that reads the current map calls `current_point_for_position`; what reads the painted snapshot goes on with `point_for_position`. The links of a page are looked for in the text of now as well. The tests in `tests/mouse_before_paint.rs` crash or fail if a merge drops it | `crates/editor/src/element.rs` (`PositionMap::current_point_for_position`), its calls in `crates/editor/src/element/mouse.rs` (all handlers but `mouse_moved`) and `crates/editor/src/editor.rs` (`update_selection_mode`), `crates/editor/src/page.rs` (`page_link_at`), `crates/editor/src/element/header.rs` (a click on a sticky header) |
| Selected text that is pressed and let go elsewhere before any drag counted selects from the press to there. Drags do not count while a scroll to the cursor is waiting, and Zed panics on that release in a debug build. `test_selected_text_let_go_elsewhere_before_a_drag_counts` crashes if a merge drops it | `crates/editor/src/element/mouse.rs` (`mouse_up`) |
| A press on a sign of a drawn formula puts the cursor at that sign in the source, before it or after it by the half that was pressed. The formula knows the place (`math_render::source_position`: a second layout with each sign in a colour of its own) and tells the editor just before the press reaches it; the editor puts the cursor there instead of at the start of what the drawing replaces, and a mouse that moves less than 5 px selects nothing yet. The title of a callout does the same for its text, and a middle click and the menu of the mouse paste at that place. A press beside a callout or a quote goes to the line at that height (`aim_beside`), so that none goes before the `>`, where a letter would break it. The first press of a double click is remembered (`place_of_press`: where it was, in the text of that time), and the second and third go to that place, since the first one shows marks, such as the stars around a bold word, that move other text under the mouse. A mouse that moves less than 5 px then selects nothing else either. A press beside another drawn block is aimed at the end of the line it is next to; beside a table or the properties, letting go opens the field there. `test_a_click_on_a_sign_in_a_sentence`, `test_a_hand_that_shakes_selects_nothing`, `test_a_middle_click_pastes_into_the_title`, `test_a_letter_typed_after_a_click_beside_a_widget`, `test_no_click_on_a_callout_goes_before_its_marks`, `test_the_menu_of_a_title_works_where_it_was_clicked`, `test_a_double_click_on_selected_text_selects_the_word`, `test_a_hand_that_shakes_in_a_double_click_selects_only_the_word`, `test_a_double_click_on_a_marked_word_selects_the_word` and `test_a_double_click_in_the_title_of_a_callout_selects_the_word` fail if a merge drops it | `crates/editor/src/aim.rs`, `crates/editor/src/editor.rs` (the field), `crates/editor/src/element/mouse.rs` (one tagged call each after the three places a click begins, before a selection ends, and in `mouse_dragged`, a tagged condition where a middle click pastes, and the tagged place of every press); the rest is `crates/markdown_live_preview/src/aim.rs`, `beside.rs`, `title_press.rs` and `crates/math_render/src/sign_places.rs` |
| The open row: a formula on lines of its own is edited where it is drawn. The row with the cursor stays drawn, with its source in small letters under it and one cursor through both; every key is an ordinary edit of the note. Up and Down go from row to row, Tab and Shift+Tab to the end of the next row or the one before (and out of the formula at its ends; they write nothing), Enter carries the row down into a new one, Esc closes. A row that Enter made and nobody wrote in is taken out again, but only when what Enter wrote stands there to the letter, so that no text of a person or of another program goes with it. What cannot be mapped for certain (matrices, `cases`, macros with arguments, `split`, `\tag`, nested environments, several cursors, Vim and Helix) opens as source, as before. `markdown_live_preview.open_row` turns it off. To the editor a drawn block is one place, at its top, so the hook `Addon::cursor_in_block` says where the cursor in it is: scrolling, the window of an input method and the list of completions follow it, and the list goes below the row as long as a short one has room. A merge must keep the hook and its three uses, or the page no longer follows the cursor through a long derivation and the list covers the formula; and `open_row::refresh` has to run before a pass places the blocks. The tests in `tests/open_row.rs` fail if a merge drops any of it, above all `test_only_what_enter_wrote_is_taken_back`, `test_the_text_is_that_of_an_ordinary_editor`, `test_the_page_follows_the_cursor_through_a_long_derivation` and `test_completions_are_shown_below_the_open_row`. Pictures of it: the example `open_row` of `markdown_live_preview`, with a folder to put them in | `crates/markdown_live_preview/src/open_row.rs` and `open_row/` (`keys.rs`, `picture.rs`), `crates/markdown_live_preview/examples/open_row.rs`, `crates/math_render/src/open_row.rs` (a row drawn by itself, and the place of the cursor at each sign); the hook in `crates/editor/src/editor.rs`, used in `scroll/autoscroll.rs`, `input.rs` and `element.rs` (`layout_cursor_popovers`) |
| The right-click menu of a note: cut, copy, paste, and what fits the thing under the mouse, without the lines for code. An addon can give the menu; when it gives none, as for a code file, the editor shows its own. A cell of a table opens a menu itself (`open_for_cell`), because the editor takes a click anywhere in a drawn table for one at its first line, which Cut would take. `test_the_menu_of_a_line` and `test_code_keeps_its_menu` fail if a merge drops it | `crates/editor/src/editor.rs` (`Addon::context_menu`), `crates/editor/src/mouse_context_menu.rs` (one tagged branch); the menu itself is `crates/markdown_live_preview/src/note_menu.rs` |
| Widgets that get their real height on a page need more passes than one frame has when many are lower than was thought, each pass bringing up more of them. The rest goes to the next frame, with the exact heights of a page; Zed drops it, and panics in a debug build on opening such a note in a tall window. `test_a_page_of_widgets_lower_than_thought` crashes if a merge drops it | `crates/editor/src/element.rs` (the end of the prepaint depth, `MAX_FRAMES_RESIZING_BLOCKS`), `crates/editor/src/editor.rs` (`frames_resizing_blocks`) |
| Lines selected with the mouse stay as they are when the button is let go, without the block drawn below them, and a click that puts the cursor in a drawn block selects none of it. `test_a_line_clicked_above_a_widget_goes_without_it` and `test_a_press_on_a_widget_that_nothing_takes_selects_none_of_it` fail if a merge drops it | `crates/editor/src/selection.rs` (`end_selection`) |
| Toggle Comments and Toggle Block Comments beside a character of several bytes, where they crashed. A fault of Zed's own, to be reported there; drop ours once theirs is fixed. `test_toggle_comments_beside_multibyte_characters` crashes without it | `crates/editor/src/input.rs` (`comment_suffix_range`, `toggle_block_comments`) |
| A visual block in Vim goes on past a replaced block, whose lines are all on one row. `test_a_visual_block_scrolls_past_a_widget` (vim) hangs if a merge drops it | `crates/vim/src/visual.rs` (`visual_block_motion`) |
| Typing over a carried right-hand side replaces it, brackets included. `a_bracket_typed_over_the_carried_text_replaces_it` fails if a merge drops it | `crates/editor/src/input.rs` (`suspend_auto_surround`), `crates/editor/src/selection.rs` (ends it when the selection changes), `crates/editor/src/editor.rs` (the field), `crates/markdown_writing/src/carry_line.rs` |
| In a note, `>` or a fence at the start of a line does not close the fold above it. `test_a_folded_line_shows_and_is_cut_without_the_widget_below` fails if a merge drops it | `crates/editor/src/display_map.rs` (`closing_bracket_indent_len`) |
| Editable preview navigation | `crates/editor/src/editor.rs` (`RowMotion`, `Addon::blocks_to_reveal_before`; the logic lives in the addon), `crates/vim/src/motion.rs`, `crates/vim/src/vim.rs` (Vim motions bypass editor actions) |
| Open Thread in Claude Code: hands a Claude Agent thread to `claude --resume <session-id>` in a terminal tab, with install guidance when the CLI is missing | `crates/agent_ui/src/suzuri_open_in_claude_code.rs`, `crates/agent_ui/src/agent_panel.rs` (menu entry), `crates/agent_ui/src/agent_ui.rs` (module) |
| An agent chat that is gone: agents keep no empty chats, so asking for one again ended in "Failed to Launch" for good. An empty one is replaced by a new chat without a word, with the unsent text; one with messages says "This chat is gone." and offers a new chat. Every other load error stays as upstream has it | `crates/agent_servers/src/acp.rs` (`is_resource_not_found`), `crates/agent_ui/src/conversation_view.rs` (`ServerState::ChatIsGone`, `last_seen`, `begin_anew`), `crates/agent_ui/src/conversation_view/thread_view.rs` |
| Markdown attachments: drag-and-drop and clipboard paste | `crates/editor/src/items.rs` |
| Project panel header (file/sort/refresh/collapse) and typeset preview menu entry | `crates/project_panel/src/project_panel.rs` |
| Built-in markdown-oxide language server | `crates/languages/src/markdown_oxide.rs`, `crates/languages/src/lib.rs` |
| Preview button for `.typ`/`.tex` | `crates/zed/src/zed/quick_action_bar/preview.rs` |
| An export replaces only what an earlier export of the same note wrote and nobody has changed since (path, note and checksum are kept in the key-value store), the drawings beside a LaTeX document included. For anything else it asks, and Keep both writes `L05 2.pdf` | `crates/markdown_export/src/output.rs`, `crates/markdown_export/src/markdown_export.rs` (`run`) |
| Document menu (formatting, citations, export; see "Document menu") and File → Export; new Suzuri items go in the fork-owned file, not `app_menus.rs` | `crates/zed/src/zed/app_menus/document_menu.rs`, `crates/zed/src/zed/app_menus.rs` (three tagged hunks) |
| Jupyter notebooks enabled by default (temporary; see below) | `crates/feature_flags/src/flags.rs`, `crates/repl/src/notebook/notebook_ui.rs`, `crates/repl/src/repl_editor.rs` |
| Notebook undo and redo for moving, inserting and deleting cells (see "Jupyter notebooks") | `crates/repl/src/notebook/notebook_ui/cell_history.rs`, `crates/repl/src/notebook/notebook_ui.rs` (one tagged line in each of the five cell operations, the capture listeners in `render`, the field), `disk_sync.rs` (history cleared on reload), `assets/keymaps/default-*.json` (command-mode bindings) |
| Notebook markdown cells rendered by live preview, so they show math and the rest of what a note shows (see "Jupyter notebooks") | `crates/repl/src/notebook/cell.rs`, `crates/repl/Cargo.toml`, `crates/markdown_live_preview/src/markdown_live_preview.rs` (`reveal_source_only_while_focused`) |
| Notebook cell list scrollbar, following the editor's `scrollbar.show` (see "Jupyter notebooks") | `crates/repl/src/notebook/notebook_ui.rs` (`cell_list`, and `measure_all` in `new`) |
| In-app updates from GitHub releases (see "Cutting a release") | `crates/suzuri_update/`, `crates/auto_update/src/auto_update.rs` (`init`, `get_release_asset`, `release_notes_url`, the macOS and Linux installers), `crates/auto_update_ui/src/auto_update_ui.rs` (app name), `crates/release_channel/src/lib.rs` (`poll_for_updates`) |
| A note is written at the latest five seconds after its first unsaved letter, also while the typing goes on: autosave after a delay starts its wait anew with every key, so nothing was written until a pause, and a kill lost all of it. Only Markdown and `.study` files. `a_note_is_written_while_typing_goes_on` (suzuri_disk_changes) fails if a merge drops it | `crates/workspace/src/item.rs` (`NOTE_UNSAVED_AT_MOST`, `is_note`, tagged) |
| Notes changed or deleted somewhere else while open: autosave, saving by hand and closing a tab look at the file before writing (also when the file is older than the last save here); changes in different blocks of a Markdown note are joined by themselves, unless the other version takes out what was written here or can be a file that was not written to its end; for anything else saving waits and a line between the page and the status bar says so for as long as it lasts, also after a restart, about the note in front (it is no notification, which would lie over what is being written; `the_notice_covers_nothing` fails if a merge drops it), with "Keep both" / "Take the other one" (other files: "Keep this one"), "Keep it" for a deleted note and "Try again" when saving fails; Ctrl+S on such a note keeps both, and closing its tab offers that first (`KeepsBoth`, which each pane is told of); a named note without a file gets one by itself; quitting and closing a window write what was typed last to the file, where Zed keeps it to itself until the next start (`quitting_writes_the_file` fails if a merge drops it); notebooks follow their file (upstream's never noticed a change, and were dirty from the moment they opened, so closing one overwrote it) | `crates/suzuri_disk_changes/`, `crates/suzuri_kept/` (`join.rs` joins whole blocks), `crates/editor/src/items.rs` (`look_at_files`, `save`, `restore_serialized_buffer_contents`), `crates/workspace/src/item.rs` (`look_at_files`), `crates/workspace/src/workspace.rs` (`notice_strip`, `autosave_before_closing`), `crates/language/src/buffer.rs` (`reload_impl`: a file rewritten in another encoding), `crates/workspace/src/pane.rs` (`KeepsBoth`, `save_item`, words of the two dialogs, and one word each in the tests of `workspace.rs` and `crates/zed/src/zed.rs`), `crates/repl/src/notebook/notebook_ui/disk_sync.rs`, `crates/repl/src/notebook/notebook_ui.rs` (tagged hunks), `crates/repl/src/notebook/cell.rs` (`CodeCell::new`), `crates/repl/Cargo.toml` |
| Safe saving of notes (Markdown and `.study`) and kept versions: the new text is written beside the note, flushed, and the two files change places in one go (`renameat2` / `renamex_np`); what comes out is looked at, and kept if it has something no page has seen. Rights, owner, extended attributes and links stay. On Linux the creation date of a note becomes that of its last save, as what is in its place afterwards is a new file. Where the disk cannot do it, or the file has a second name, or the folder cannot be written in, the old text is put aside first and the file is written over. A note that is gone is not made again unasked. What a crash leaves beside a note (`.~name.….suzuri.tmp`, passed over by the file list and by auto sync) is looked at at the next start. Whatever gives way on a page is kept first (`gives_way` in `join.rs` is the one rule), and if that fails the page keeps what it has and says so: a change or an older version from elsewhere, what Undo takes out, the version that was not chosen, a note deleted elsewhere, unsaved text whose file cannot be opened. The text last seen in each file is noted down, so that what goes from a note while it is closed is kept too. Two versions of which each changed formulas, numbers, tables or code are not joined but asked about. A page stays with the name of its note when a sync program puts the file aside, and follows a real renaming; a second file that a sync program made is told of once. Kept versions are ordinary files in `kept versions` in the data folder, for 90 days and up to 200 MB, never without the last one of a note; the folder is made for its owner only. One line tells of them, for 20 seconds counted from the first change. A change from elsewhere that takes out nothing written on this computer is kept without a word, as agents rewrite their notes all day (`own.rs`: the hashes of the paragraphs that a page here saved, over a restart; what is not known, and what can be half a file, is told). Ctrl+Alt+V (macOS: Cmd+Alt+V) opens the last one beside the note, drawn as the note is and at the first place where they differ (nothing can be written in it), and `kept versions: show all` lists them. `examples/kept_stills.rs` draws it | `crates/suzuri_kept/`, `crates/fs/src/change_places.rs` (and the tagged methods of `Fs`), `crates/project/src/suzuri_note.rs`, `crates/project/src/buffer_store.rs` (`save_local_buffer`), `crates/worktree/src/worktree.rs` (`write_with`), `crates/worktree/src/worktree_settings.rs` (`is_path_excluded`), `crates/language/src/buffer.rs` (`reload_impl` keeps the page first), `crates/editor/src/unsaved.rs` and `items.rs` (`deserialize`, `cleanup`), `crates/project/src/buffer_store.rs` (`local_worktree_entry_changed`), `crates/suzuri_disk_changes/src/kept.rs`, `all_kept.rs` |
| Unsaved text is never taken out of the database while it is nowhere else. A trigger on the `editors` table puts the text of every row that goes (also with its whole window) into `suzuri_unsaved`, and after each writing of a window it is kept (`Why::NotOpened`), comes back in a tab (a page without a file) or stays. What is closed without saving is given up (`Item::give_up_unsaved`). An editor with nothing unsaved (after a save that succeeded) forgets the text in its row at once (`unsaved::init`, `Writing`), or a row that lags behind would be taken for unsaved text and told of. Files named beside their folder at a start bring that window's tabs back. `suzuri_disk_changes/src/tests/starts.rs` fails if a merge drops it. A migration of `EditorDb` that makes the `editors` table anew has to make the trigger again | `crates/editor/src/unsaved.rs`, `crates/editor/src/items.rs`, `crates/workspace/src/workspace.rs` (`AfterWorkspaceWritten`, `new_local`), `pane.rs` |
| What came into an open note from elsewhere has a thin stroke beside it until it was read, and one of the strokes says since when (idea 17, "two pens"). It only shows: how a change is joined and kept is not its business. The time is that of the commit for what git brought (blame), else that of the file; which computer it was is not known, as the commits of auto sync do not name it. More than a third of the paragraphs new: no strokes, also for the savings of the next ten minutes; after that the rewrite is forgotten. Nothing while a part of the note is off the page. What was not read is in the `.seen` folder of the kept versions (`.unread`) | `crates/suzuri_disk_changes/src/arrivals.rs` (what came in), `crates/suzuri_disk_changes/src/strokes.rs` (drawing, and when it counts as read), `crates/suzuri_disk_changes/src/ago.rs`, `crates/suzuri_kept/src/unread.rs`, `crates/markdown_live_preview/src/page_layer.rs` (`LayerOwner::Elsewhere`) |
| A paragraph that was changed on both sides asks beside itself, and saving and syncing go on (idea 17, "two versions"). The page and the file keep what was written here; the other version, the place, the time and the text both came from are written down and flushed before the file is written, and if that fails saving waits as before. Only a known start, whole paragraphs that the reader sees, one for one, at most three and a third of the note, no marks of a conflict, and no answer that would mix formulas of both; everything else goes the old way. Nothing writes the note but an answer (Tab, Enter; one Undo takes it back, with the question). A question ends when its paragraph is changed from elsewhere, so two computers never go on answering each other. While it is asked, both versions stand typeset in the page, one below the other, in room that `set_opening` makes there; neither the note nor its Undo changes for that. The room is lent to the line of the whole window if that opens: another opening means lent, and the look waits as it is until its own is back; no opening at all means gone. The kept version it is about is not tidied away. Auto sync uses the same instead of marks. `the_program_may_stop_at_every_step_of_asking`, `whatever_both_do_they_come_to_rest` (two computers, any order) and `two_clones.rs` (real git) fail if a merge breaks it | `crates/suzuri_kept/src/questions.rs` (the record, `.questions` in the `.seen` folder), `join.rs` (`join_apart`, `follow`, `is_between_versions`), `crates/suzuri_disk_changes/src/two_versions.rs`, `double_strokes.rs`, `spread.rs` (both in the page), `suzuri_disk_changes.rs` (`Versions::ask`), `crates/suzuri_sync/src/notes.rs` (`settle`), `crates/markdown_live_preview/src/page_layer.rs` (`LayerOwner::TwoVersions`), `sheet.rs` (`keep_drawn_at_cursor`), `found_piece.rs` (`FoundPiece::whole`), `crates/editor/src/display_map/row_layout.rs` (`set_opening` under a block), `assets/keymaps/default-*.json` (context `SuzuriTwoVersions`), `crates/zed/src/zed.rs` (the list of action groups) |
| The line that is written, or the one in the middle of a page that is read, stays where it is on the screen when text comes into the note from elsewhere, also while the formulas in it get their height. While a line is held, a page set like a book does not put its top back (`holds_line`, asked by `held_in` and `keep` in `reading/place.rs`). `test_a_held_line_stays_when_text_comes_in_above_it` and `the_line_in_the_middle_of_a_page_stays` fail if a merge drops it | `crates/editor/src/held_line.rs`, `crates/editor/src/scroll.rs` (`held_line`), `crates/editor/src/scroll/autoscroll.rs` (`keep_held_line`) |
| Open Recent File: the files opened lately in any window, with Clear Recent Files in the palette (#243, adapted from Zeo). Its list is a database domain of its own, since Zed's `recent_navigation_history` is per workspace | `crates/suzuri_recent_files/`, `crates/zed/src/main.rs` (`init`), `crates/zed/src/zed/app_menus.rs` (menu entries) |
| The row that is meant: in the reading view a click chooses a row (a row of a formula, or a paragraph with one in it), and without a choice it is the row the pointer has come to since the last key. Space, Tab, `?`, F7, F9 and *cover* mean that row, and a thin line at its left shows it. Whatever acts on a row asks `row_meant` first and does not pick one by height itself; its answer is final, also when nothing is known of that row, and only without one a feature goes by its own rule. A layer tells with `PageLayer::row_line` whether the line is held or hidden while it is open. `crates/markdown_live_preview/src/tests/chosen_row.rs` and `crates/suzuri_study/src/tests/row.rs` fail if a merge drops it | `crates/markdown_live_preview/src/reading/chosen_row.rs` (owner), `crates/suzuri_study/src/look/row.rs` |
| The place in a note: a note opens at the line that was last at the top of the screen, with its cursor, after any number of restarts and also when it was closed. Zed keeps that under the number of the tab, which changes with every start, and writes it only when something moves. The line is found by its text when the note has changed, and what leads to a place of its own (a link to a heading, a search) scrolls there afterwards. It is kept in the app's database under the path (the 1000 notes used last) and under the tab, never in the note. In the middle of a callout the place goes by the text the callout draws, once it is drawn. `Editor::opened_text` is the text until somebody scrolls; new code that moves a page without scrolling it itself calls `leave_opened_place`. `test_a_note_stays_where_it_was_through_every_restart` and `test_a_note_opens_in_the_middle_of_a_callout` fail if a merge drops it A program that empties the file to write it anew does not lose the place: it is held as text until there is text again, and is what is stored meanwhile (`hold_place_while_emptied`; `test_a_note_emptied_for_a_moment_stays_at_its_place`). | `crates/editor/src/note_place.rs`, `crates/editor/src/note_place/` (the database, tests), `crates/editor/src/editor.rs` (two methods of `Addon`, `read_metadata_from_db`, the subscriptions), `items.rs` (`for_project_item`, `serialize`, `cleanup`, `deactivated`), `selection.rs`, `scroll.rs` (`opened_at`, `set_visible_line_count`), `scroll/autoscroll.rs` (`hold_opened_place`), `crates/markdown_live_preview/src/reading/place.rs` (`settle_opened_place`) |
| Wash the stone (18) leaves a line and optional words lit at Good Night. Where the pen was (1) returns to the last Good Night or the last locally typed line on a fresh opening. Keep the compatible note-place fields, the stricter line finder for the light, and the sheet restoration before the first frame. An uncertain sheet boundary leaves the first piece visible. On a page set like a book the words cover nothing of the step of the lit line: below it where there is room, else beside the column, else left out, except that what is being typed is never out of sight and then stands below the step all the same, and what is dimmed begins with what is next (`book_step` in `page.rs`; `evening_words_cover_nothing_of_a_step`). Keep the page layer and its callout clipping, and let the first key, click or wheel action reach the editor while the cue fades. | `crates/suzuri_evening/src/` (`suzuri_evening.rs`, `paper.rs`, `morning.rs`), `crates/editor/src/note_place.rs` and `note_place/store.rs`, `crates/editor/src/editor.rs` (`NotePlaceOpened`), `crates/editor/src/input.rs`, `crates/markdown_live_preview/src/` (`page.rs`, `page_layer.rs`, `sheet.rs`), `crates/zed/src/main.rs` (`suzuri_evening::init`), `Cargo.toml` and `crates/zed/Cargo.toml` |
| A PDF tab comes back when Suzuri starts again, on its side of the split and at its page and zoom. `a_pdf_beside_a_note_comes_back_at_its_page` fails if a merge drops it | `crates/pdf_viewer/src/restart.rs` |
| Finding and making notes. What a folder of notes is, is decided in one place, and a folder of code keeps Zed's behaviour in all of this. In a folder of notes the finder opens what matches best, also when that is the open note, and with nothing typed goes to the note before; without a history it lists the notes, newest first; a new file without an ending becomes a `.md`, there and in the project panel, where a renamed note keeps it too, and a folder typed in the finder is the nearest one of that name. A page made with Ctrl+N is a note there as well: Markdown, called what its first line says, and `.md` when it is saved under a name without an ending, which asks when that note exists. Accents need not be typed, in every fuzzy list (`fuzzy_nucleo`). Ctrl+P opens the finder from the lists in the docks too, on Linux and Windows, where it moved the selection. Around notes the line has that key now (see "The line"), and the finder keeps it in code. The tests in `crates/file_finder/src/notes/tests.rs` and `crates/project_panel/src/tests/notes.rs` fail if a merge drops a call. `test_search_worktree_without_files` was changed to match | `crates/suzuri_notes/`, `crates/file_finder/src/notes.rs`, `crates/file_finder/src/file_finder.rs` (tagged hunks), `crates/project_panel/src/project_panel.rs` (`names_a_note` in `populate_validation_error` and `confirm_edit`), `crates/editor/src/new_note.rs` (called in `editor.rs` and `items.rs`), `crates/workspace/src/note_ending.rs` (called in `Pane::save_item`), `crates/fuzzy/src/char_bag.rs`, `crates/fuzzy_nucleo/src/fuzzy_nucleo.rs` (`letters`, `haystack`), `assets/keymaps/default-linux.json` and `default-windows.json` (one tagged block) |
| A new file never empties one that is there. Upstream looks for the name in its own list of files and then writes, so on a disk that ignores capitals `l05` emptied `L05.md`. `test_a_new_file_does_not_empty_one_that_is_there` fails if a merge drops it | `crates/worktree/src/worktree.rs` (`LocalWorktree::create_entry`, tagged) |
| The command palette answers everyday words: the sentence of a command (its doc comment) is shown beside the name and searched, below the names and above names that only hold the letters typed. So the doc comment of an action is something a user reads and searches; a few of Zed's were reworded for that. In a folder of notes the commands about programming are left out, whole families and single actions, unless `command_palette.show_programming_commands` asks for them. A new family or action that is about programming goes into the lists in `everyday_words.rs`; `test_everyday_words_among_all_commands` fails if one is renamed or another command gets in front of an everyday word. `test_used_commands_rank_above_unused_when_filtering` was changed to match | `crates/command_palette/src/everyday_words.rs`, `crates/command_palette/src/command_palette.rs` (tagged hunks), `crates/command_palette/src/command_palette_settings.rs`, `crates/settings_content/src/settings_content.rs`, `crates/settings/src/vscode_import.rs`, `crates/settings_ui/src/suzuri_page.rs`, `crates/zed_actions/src/lib.rs`, `crates/workspace/src/pane.rs` and `workspace.rs` (tagged doc comments) |
| Go to Symbol in a note is its contents list: only the headings, without the properties and the code in it, read as words and set in the interface's typeface. The tests in `crates/outline/src/outline.rs` that open `NOTE` fail if a merge drops it | `crates/outline/src/headings.rs`, `crates/outline/src/outline.rs` (tagged hunks) |
| Crash recovery: panic logging and quarantining the file blamed for a launch crash (see "Crash recovery") | `crates/suzuri_recovery/`, `crates/zed/src/main.rs` (panic hook, init), `crates/editor/src/items.rs` (skip on restore), `crates/markdown_live_preview/src/markdown_live_preview.rs` (`register_editor`) |
| Auto sync with a git remote, SoloMD-style: commit, pull (merge) and push a few seconds after changes, pull every 5 minutes; opted into per repository with `suzuri.autosync` in its `.git/config` (Document → Sync). Turn On always targets the opened folder; a plain folder is connected through GitHub's device flow (Suzuri OAuth app owned by the datamonet org, client id in `github.rs`, no secret), which creates the private repository. Timings are the `auto_sync` settings (`sync_delay_seconds`, `pull_interval_minutes`), shown on the settings window's Suzuri page, which is where a fork setting that needs UI goes. Notes that changed on both sides are not joined by git's lines but by the rule for pages; a few paragraphs that both changed stay as they are here and are asked about in the note, and what is left gets conflict marks round both versions. This is set for the one pull through its environment, and nothing stays in the repository's settings | `crates/suzuri_sync/` (`suzuri_sync.rs`, `notes.rs`, `connect.rs`, `github.rs`), `crates/project/src/git_store.rs` (`pull_with`), `crates/zed/src/main.rs` (`init`), `crates/zed/src/zed/app_menus/document_menu.rs`, `crates/settings_ui/src/suzuri_page.rs`, `crates/settings_ui/src/settings_ui.rs` and `page_data.rs` (one tagged line each) |
| Own config and data folders, separate from Zed's (`APP_NAME = "Suzuri"`, binary still `zed`): one-time copy of an existing user's state, Import from Zed, keychain credentials in shipped builds (see "Own folders") | `crates/suzuri_migration/`, `crates/paths/src/paths.rs` (`APP_NAME`), `crates/zed/src/main.rs` (assert removed, two calls), `crates/onboarding/src/basics_page.rs` and `Cargo.toml` (Zed import button) |
| Remote server provisioning on the dev channel (SSH/Docker/WSL remotes; see "Cutting a release") | `crates/auto_update/src/auto_update.rs` (`get_release_asset`), `crates/remote/src/transport/ssh.rs`, `docker.rs`, `wsl.rs` (`ensure_server_binary`) |
| Issue chooser (Bug, Crash, Feature request; labels, since a user-owned repo has no issue types). Zed's `10_`/`11_` templates are deleted: a merge that brings them back as a modify/delete conflict resolves by keeping them deleted | `.github/ISSUE_TEMPLATE/config.yml`, `.github/ISSUE_TEMPLATE/suzuri_*.yml` |
| Settings plumbing, including Zed's telemetry turned off by default (Suzuri collects none of its own) | `crates/settings_content/`, `assets/settings/default.json` |
| Branding, CLI name, release infrastructure | `crates/zed/Cargo.toml` (bundle metadata), `crates/zed/resources/app-icon-suzuri*`, `crates/zed/resources/windows/app-icon-suzuri.ico`, `assets/images/suzuri_logo.svg`, `crates/install_cli/src/install_cli_binary.rs`, `script/bundle-mac`, `script/bundle-windows.ps1`, `script/bundle-linux`, `.github/workflows/suzuri-release.yml` |
| A folder of notes opens without the "Unrecognized Project" window. It stays in restricted mode exactly as upstream has it, with the button in the title bar and `ToggleWorktreeSecurity`; the window opens by itself once something is really held back: project settings, task or debug files, project skills, a git repository, or a language server other than the Markdown one the app starts for every note (`NOTES_LANGUAGE_SERVER`). Remote projects ask as upstream does. A new feature that waits for trust, from here or from upstream, has to call `TrustedWorktrees::hold_back`, or a folder that needs it is never asked about (`security_modal::tests::unasked`) | `crates/project/src/trusted_worktrees.rs` (`hold_back`), `lsp_store.rs`, `project_settings.rs`, `git_store.rs`, `crates/workspace/src/workspace.rs` (`check_worktree_trust_prompt`), `security_modal.rs` (tests) |

`git log --author="Harry Wang" --name-only` is the authoritative list of touched files.
When editing anything outside that set, assume you are modifying upstream code and keep
the diff minimal — every line added to a shared Zed file is a future merge conflict.

## Commands

```sh
cargo run                                  # debug build (slow; fine for iteration)
cargo run --profile release-fast           # the profile used day to day
cargo run ~/path/to/other/project          # open a different folder (see note below)

./script/clippy                            # NOT cargo clippy; adds --release --all-targets
                                           # --all-features --deny warnings, plus cargo-shear,
                                           # typos, and buf lint when installed locally. The
                                           # chain stops at the first tool missing, so without
                                           # cargo-shear neither typos nor buf runs
./script/clippy -p zed -p typeset_preview  # same flags, only those crates (no --workspace)
cargo fmt --all -- --check

cargo nextest run --workspace --no-fail-fast --no-tests=warn   # what CI runs
cargo nextest run -p markdown_live_preview                     # one crate
cargo nextest run -p markdown_live_preview test_per_token_reveal   # one test (substring filter)
cargo nextest run -E 'test(test_table_structure_extraction)'       # one test (expression filter)
```

`cargo nextest` is strongly preferred over `cargo test` here — `.config/nextest.toml`
sets a 60s slow-timeout that terminates hung tests, serializes `db` tests, and grants
300s to specific known-slow tests. Plain `cargo test --workspace` also tends to fail on
macOS with `Too many open files (os error 24)`.

Other checks CI runs: `./script/prettier`, `./script/check-todos`, `./script/check-keymaps`.
`docs/` is upstream Zed's mdBook (vendor; must pass Prettier at 80 cols:
`cd docs && npx prettier --write src/`). **Suzuri's own user docs are not in this repo.**
They live in the suzuri.ai site repo ([suzuri.ai](https://github.com/harrywang/suzuri.ai),
cloned at `../suzuri.ai`) under `docs/`, MDX pages in `docs/content/docs/` (`writing/`,
`typesetting/`, `reading/`, `reference/keybindings.mdx`, `reference/settings.mdx`). The
separate suzuri-docs repo is archived and read-only. A user-facing fork feature documents
there, with its own PR in that repo.
The same site shows screenshots of the app. Take them from the vaults in
`../suzuri-testbed/screenshots/` with its `open.sh` and `capture.sh`, never from a
personal folder, so a retake after a UI change matches the rest; its README lists the traps.
Visual regression tests: `cargo run -p zed --bin zed-visual-test-runner --features visual-tests`
(prefix with `UPDATE_BASELINE=1` to re-record).

Gotcha: running Zed from `cargo run` and then opening *this* repo inside it leaks Cargo's
env vars into the inner rust-analyzer, causing it to fight the outer build for the target
dir. Open a different folder when dogfooding.

## Live preview architecture

`crates/markdown_live_preview/src/markdown_live_preview.rs` (~3.3k lines) is the whole
feature. There is no rendering pipeline of its own — it is an **`Editor` addon** that
drives existing editor primitives.

**Registration.** `init(cx)` calls `cx.observe_new(register_editor)`, so every `Editor`
gets a `LivePreviewAddon` if its buffer is markdown. Per-editor state (selected image,
active table cell, drag state, explicitly source-revealed block) lives on that addon and
is reached with `editor.addon_mut::<LivePreviewAddon>()`.

**The cycle.** On buffer edit / selection change:
`extract_markers` walks the tree-sitter tree (`Markdown` + `Markdown-Inline` grammars) into
a `MarkerSet` of `InlineMarker`s and `BlockMarker`s → `recompute` →
`apply_emphasis_highlights` + `apply_heading_line_styles` + `apply_decorations`.
`apply_decorations` writes four kinds of decoration:

1. **Concealments** — `editor.set_concealments(owner, ..)` hides syntax markers (`**`, `` ` ``,
   link targets, list bullets, heading prefixes). This is a *rendering-only* mechanism added
   by this fork in `fold_map.rs`, deliberately separate from real folds: user folds and other
   fold consumers must not see them. `test_concealments_invisible_to_fold_machinery` pins that.
2. **Text highlights** — all under `HighlightKey::MarkdownLivePreview(index)`, where the
   index is one of the module-level constants `STRIKE`/`ITALIC`/`BOLD`/`LINK`/`DEFINITION`/
   `ORDERED_MARKER`. Each index is an independent namespace so one can be cleared without
   disturbing the others; that is a contract, not an implementation detail. A change of theme
   does not go through the cycle: `recolor_highlights` gives each index its colours, so a new
   one needs a line in `HighlightColors::paint`.
3. **Line styles** — `editor.style_lines` keeps headings in the main editor while refining
   their font scale, wrapping width, and line height. Search, Vim, selections, IME, and
   accessibility therefore remain native editor behavior.
4. **Replace blocks** — `editor.insert_blocks` with `BlockPlacement::Replace` for tables,
   images, rules, frontmatter, mermaid, and other non-text widgets.

**Reveal semantics.** Inline constructs and heading prefixes reveal their source when the
selection *touches* them; search-origin selections keep heading prefixes concealed. Blocks
reveal when the selection reaches their lines. Tables and images are the exception — they
are edited through their widgets and only reveal source via the `</>` button
(`source_revealed`).

**Do not resize your own `BlockStyle::Flex` blocks from a render closure.** The editor
measures and resizes them during prepaint; doing it yourself fights the editor. This
invalidates the obvious-looking fix for image-sizing bugs.

## Tests

`crates/markdown_live_preview/src/tests.rs` uses `EditorTestContext` with `cx.set_state`
markers (`ˇ` for the cursor) and `cx.executor().run_until_parked()`. `markdown_test_context`
registers both the `Markdown` and hidden `Markdown-Inline` languages — live preview needs
both trees, so a test that registers only one silently sees no inline markers.

The `--- Contract tests ---` section at the bottom of that file is load-bearing: those tests
pin behavior this crate *borrows* from `editor` and `gpui`, so an upstream merge that changes
those semantics fails loudly instead of silently degrading live preview. Add to that section
whenever you start depending on a new upstream behavior.

## Upstream merges

Merge weekly. Zed lands roughly 15 commits a day, and conflict pain grows faster than
linearly with drift: reconciling three separate refactors of the same function at once is
far worse than three merges of one refactor each. Treat a month as the hard ceiling.

Merge on a branch (`git checkout -b merge-upstream-YYYY-MM-DD`), never straight onto `main`.
The conflict-free case is the dangerous one — a 41-commit merge landed clean and still failed
to compile because `image_resolver` had gained an `&App` parameter. Dependency *removals*
drift the same way: an upstream dep-cleanup can delete a shared crate's dependency that
only fork code uses — also conflict-free, caught only by `cargo check`. Restore the dep
with a `SUZURI:` tag so the next merge keeps it. Order the checks so drift surfaces early:

1. `cargo check -p markdown_live_preview -p pdf_viewer -p typeset_preview -p languages` first
   — signature drift in `editor`/`markdown`/`gpui`/`workspace` surfaces in the fork's own
   crates and nowhere earlier.
2. `cargo check -p zed -p editor -p project_panel` — the shared files the fork patches.
3. `cargo nextest run -p markdown_live_preview -p pdf_viewer -p typeset_preview` — the
   contract tests catch semantic drift a clean compile hides.
4. `cargo nextest run -p project_panel -p languages`.
5. Bundle and smoke-test the real app: live preview, a PDF, a Typst preview, the panel's
   refresh button. GUI behavior can also be verified without a human at the screen:
   `VisualTestAppContext` (see `crates/zed/src/visual_test_runner.rs`) renders offscreen
   with real Metal and captures screenshots without Screen Recording permission.

### Tests the fork breaks permanently

A full `cargo nextest run --workspace` fails in the same places on every merge. None of
them mean the merge is broken, and all of them are the fork's own doing, so do not spend a
merge chasing them:

| Tests | Why |
| --- | --- |
| 11 save-prompt tests in `workspace` and `zed`, plus `project_panel tests::undo::undo_create_dirty_file` | The fork's `autosave` default in `assets/settings/default.json`. Tests load the shipped defaults, so buffers save themselves and upstream's tests never see the prompt they wait for. Setting `"autosave": "off"` in that file makes all twelve pass. |
| `project_panel project_panel_tests::test_focus_follows_mouse_into_blank_area`, `zed tests::test_open_paths_action` | The fork docks the project panel left (`project_panel.dock` in `assets/settings/default.json`, #146). The first test hovers where the right dock would be, and the second asserts the right dock is open. Setting that default back to `"right"` makes both pass (the second also needs `"autosave": "off"`). |
| `client telemetry::tests::test_telemetry_flush_on_flush_interval`, `test_telemetry_flush_on_max_queue_size`, `test_report_remote_event_tags_origin` | The fork turns Zed's telemetry off (`telemetry.metrics` and `telemetry.diagnostics` in `assets/settings/default.json`), and these tests load the shipped defaults, so no event is ever queued. Setting `"metrics": true` there makes all three pass. |
| `zed tests::test_action_namespaces` | The test pins the exact set of action namespaces, and the fork adds `pdf_viewer`, `typeset_preview`, `json_canvas`, `note_graph`, `auto_sync`, `lamp`, and `voice`. |
| `collab db_tests::*_postgres` (14) | Need a local Postgres; CI provisions one. |

Anything *else* that fails is worth investigating. Before blaming the merge, check whether
the fork has any delta on the files involved: `git diff $(git merge-base upstream/main main) main -- <path>`.
A failure in a file with no fork delta is upstream's, and `undo_create_dirty_file` is the
cautionary tale — it was recorded here as "fails on clean upstream too", which was wrong
and sent a later session looking in the wrong place.

Conflicts recur in the same handful of registration points (`Cargo.toml` members and paths,
`crates/zed/src/main.rs` init calls, `crates/zed/src/zed.rs` toolbar block,
`quick_action_bar/preview.rs`). `git rerere` is enabled, so a resolution once recorded
replays itself. `README.md` carries `merge=ours` in `.gitattributes` and never conflicts —
that driver needs `git config merge.ours.driver true` once per clone.

## Contributing fixes upstream

Bugs found while working here are usually *upstream Zed* bugs in vendor files, not
Suzuri bugs. Fixing them in the fork converts someone else's bug into a permanent merge
conflict surface; fixing them upstream means the patch returns as ordinary vendor code on
the next weekly merge, at zero fork delta. So fix them upstream — but do the work in this
repo, which already has `upstream` wired, rather than a second clone. Add the PR remote
once:

```sh
git remote add zed-fork https://github.com/harrywang/zed.git
```

Two guardrails matter, and both are easy to get wrong.

**1. Always branch from `upstream/main`, never from Suzuri's `main`.** This is the single
way the workflow goes wrong: branching off `main` drags the fork's entire history into the
pull request.

```sh
git fetch upstream
git worktree add ../suzuri-upstream <branch-name> upstream/main
```

**2. Use a separate worktree; never switch branches in place.** Suzuri's target dir is
~63G and a feature worktree's is ~68G. Checking out an upstream branch in the main
checkout invalidates that incremental build, and checking back invalidates it again — two
near-full rebuilds per fix. A worktree gets its own target dir. Reuse **one** long-lived
upstream worktree across fixes, resetting it to a fresh `upstream/main` each time, rather
than spawning one per bug: the disk cost is per-worktree and it adds up fast.

**Carrying a fix locally.** An upstream PR can sit in review for weeks, so you may also
cherry-pick it onto Suzuri's `main` to get the fix now. That is not free: the local copy
is a delta on a vendor file, and when upstream merges the same patch, the next weekly
merge collides with it. So carry only when waiting actually hurts — data loss, or an
error message so misleading it costs debugging time. Cosmetic fixes should just come back
through the merge.

When carrying one:

- Cherry-pick the upstream commit **unchanged**, so a later merge can recognize it.
- Do **not** tag it `SUZURI:`. That marker means deliberate fork behavior and tells a
  future merge to *preserve* the hunk — the opposite of what you want. A carried fix is
  meant to be deleted the moment upstream's version lands.
- Add a row to the "Pending upstream" table below, with the PR link, so a later merge
  knows to drop the local copy instead of keeping it.
- If review reshapes the patch, the merge conflicts against your local copy — resolve by
  taking upstream's.

## Keeping the vendor surface small

When live preview needs the editor to behave differently, reach for these in order, and
stop at the first that works:

1. **Intercept from the addon.** `Editor::register_action` is upstream's own public API, and
   a listener registered through it runs *before* the editor's built-in handler; calling
   `cx.propagate()` passes the action on. Live preview already does this for `Paste`,
   `Backspace`, `Delete`, `Newline`, and the vertical motions (`MoveUp`, `MoveDown`,
   `SelectUp`, `SelectDown`). Zero vendor lines. `test_quote_arrow_navigation_uses_source_rows`
   fails if that ordering ever changes upstream.
2. **A hook, not the logic.** If no action exists to intercept (Vim's motions bypass editor
   actions entirely), add the smallest generic hook to the vendor file, a trait method with a
   default body plus a thin dispatcher, and keep the reasoning in the fork-owned crate.
   `RowMotion` / `Addon::blocks_to_reveal_before` in `editor.rs` is the model: the addon
   decides which blocks to reveal, the editor only removes them.
3. **Logic in a vendor file** only when neither works, in one contiguous block.

Prefer one contiguous `SUZURI: begin` ... `SUZURI: end` block over call sites sprinkled
through a function Zed edits often: every separate hunk is a separate conflict.

## `SUZURI:` markers

A `SUZURI:` comment marks a deliberate fork change in one of Zed's files and says why, so
that whoever resolves an upstream merge conflict there (Claude does these merges) knows the
lines are intentional and what they are for.

- A marker on its own covers **the next line or the next whole item** (a function, a struct,
  a match arm in braces). That is unambiguous and needs no end marker.
- When the change is **a run of lines inside a larger list that Zed owns** (dependencies in a
  `Cargo.toml`, the settings sections list, struct fields, struct-literal fields), bracket it:
  `// SUZURI: begin. <why>` ... `// SUZURI: end`. Without the end, nothing says where the
  fork's part stops and Zed's resumes.
- Do not tag a fix carried from an upstream PR; see "Carrying a fix locally" above.
- Markers are an aid, not the record. Many older hunks carry none, and adding one to every
  hunk would itself be conflict surface. The exact fork delta for any file is always
  `git diff $(git merge-base upstream/main main) main -- <path>`; use it whenever a conflict
  region has no marker to explain it.

## External contributions

The vendor-hygiene rule applies to incoming PRs too: functional changes belong in
fork-owned crates. Ask contributors to drop commits that touch vendor files or offer
them upstream instead, recording anything worth keeping in the PR description.

### Pending upstream

Fixes carried locally while their pull request is in review, per the rule above. Drop
the local copy once a merge brings the patch back as vendor code, and clear the row.

| Fix | Files | PR |
| --- | --- | --- |
| Notebook save destroyed rich outputs (`display_data` images, HTML tables, JSON) and rewrote `execute_result` as `display_data`; cell source also gained a trailing newline, churning every cell | `crates/repl/src/notebook/cell.rs`, `crates/repl/src/outputs.rs` | [zed#63064](https://github.com/zed-industries/zed/pull/63064) |
| Kernel picker offered an `ipykernel` install for externally managed interpreters, where no installer can succeed, and the failure toast showed uv's trailing `hint:` instead of the reason | `crates/repl/src/kernels/mod.rs`, `crates/repl/src/repl_editor.rs`, `crates/repl/src/components/kernel_options.rs` | [zed#63086](https://github.com/zed-industries/zed/pull/63086) (closed by us to fit the three-PR cap; to resubmit) |
| Kernel picker showed a stale Python environment list: it was scanned once when the notebook opened, so a `.venv` created afterwards never appeared until the tab was reopened. The picker now rescans on open and updates in place. Since the 2026-12-08 merge the store observer lives inside upstream's lazily built picker ([zed#67825](https://github.com/zed-industries/zed/pull/67825)), so the local copy is no longer the PR's diff: rebuild a resubmission on #67825 | `crates/repl/src/components/kernel_options.rs`, `crates/repl/src/notebook/notebook_ui.rs`, `crates/zed/src/zed/quick_action_bar/repl_menu.rs` | [zed#64170](https://github.com/zed-industries/zed/pull/64170) (closed by us to fit the three-PR cap; to resubmit) |
| Kernel picker buried the project's own `.venv` among global interpreters (sorted by ipykernel presence, then name). Environments inside the worktree now sort first. The cherry-pick's test fixture gained `can_install_ipykernel` to compile against the #63086 carry; take upstream's version when either lands | `crates/repl/src/kernels/mod.rs`, `crates/repl/src/components/kernel_options.rs` | [zed#64187](https://github.com/zed-industries/zed/pull/64187) (closed by us to fit the three-PR cap; to resubmit) |
| Notebook and REPL image outputs (matplotlib charts) kept their pixel width, capped only by `repl.max_columns`, so a pane narrower than the image clipped it on the right instead of scaling it down. Carried as suzuri#74, the same diff squash-merged | `crates/repl/src/outputs/image.rs` | [zed#64349](https://github.com/zed-industries/zed/pull/64349) |
| Running a notebook cell while its kernel was still starting failed with "the kernel is still starting" and the request was dropped, so the cell never ran even once the kernel came up. The notebook now queues the request behind the launch task, a second copy of what `Session::execute` already does. **The PR was closed** (per-contributor PR limit), and the copy is exactly the duplication the redesign below removes, so it stays fork-local until then | `crates/repl/src/notebook/notebook_ui.rs` | [zed#64274](https://github.com/zed-industries/zed/pull/64274) (closed) |
| Notebook kernels outlived their notebook: `start_kernel_tasks` held the session strongly from a detached task, so closing the tab could not drop the editor and the kernel's `Drop` never killed the process, and nothing killed it on quit either. **The PR was closed**: upstream wants kernel lifetime handled in one place rather than a second quit path bolted onto the notebook. The intended redesign moves the kernel lifecycle out of both `Session` and `NotebookEditor` into one UI-free entity that `ReplStore` tracks, to be proposed as a Zed Discussion before any code. When it lands, drop this row and #64274's and take upstream's files wholesale. The weak-handle half (`kernels/*.rs`) is design-neutral and can go upstream on its own | `crates/repl/src/kernels/mod.rs`, `native_kernel.rs`, `remote_kernels.rs`, `ssh_kernel.rs`, `wsl_kernel.rs`, `crates/repl/src/notebook/notebook_ui.rs` | [zed#64275](https://github.com/zed-industries/zed/pull/64275) (closed) |

## Jupyter notebooks (temporary fork delta)

Upstream builds the `.ipynb` notebook editor but gates it behind the unreleased
`notebooks` feature flag. That flag cannot be turned on in a shipped build — staff rules
do not apply and `settings.json` overrides are themselves staff-gated
(`FeatureFlagStore::overrides_enabled`) — so `.ipynb` opens as a language-less JSON
buffer. **The whole fork delta exists only to bridge the gap until upstream ships this,
and is designed to be deleted, not maintained.** All three hunks are tagged `SUZURI:`.

1. `crates/feature_flags/src/flags.rs` — `NotebookFeatureFlag::enabled_for_all() -> true`.
   This is deliberately the only lever used to turn the feature on, so registration still
   flows through upstream's own `notebook::init`. Do **not** call
   `register_project_item::<NotebookEditor>` from Suzuri code instead:
   `ProjectItemRegistry::register` *pushes* onto `build_project_item_for_path_fns`, so
   that would leave a duplicate opener the moment upstream flips the flag.
2. `crates/repl/src/repl_editor.rs` — `install_ipykernel_and_assign` split into a
   reusable `install_ipykernel_with(.., on_ready)`. Pure refactor, no behavior change.
3. `crates/repl/src/notebook/notebook_ui.rs` — the notebook's kernel picker now installs
   `ipykernel` when the chosen environment lacks it, matching the toolbar REPL menu.
   Needed because that toolbar menu is hidden for `.ipynb` (no language on the buffer
   means `SessionSupport::Unsupported`), leaving notebooks with no way to recover.

`suzuri_notebooks_are_enabled_without_a_feature_flag` in `notebook_ui.rs` pins item 1, so
a merge that drops the override fails loudly instead of silently reverting to raw JSON.

**When upstream enables notebooks by default**, delete item 1 and its contract test and
take upstream's `flags.rs` wholesale — nothing else is required, because the notebook
editor itself was never forked. Items 2 and 3 are worth upstreaming as a PR; until they
land, they are the only part of this that needs conflict resolution, and
`notebook_ui.rs` is actively developed upstream, so expect to redo hunk 3 occasionally.

**Cell undo and redo (permanent, not part of the bridge above).** Moving, inserting
and deleting cells can be undone (`notebook_ui/cell_history.rs`). Each cell operation
calls `begin_cells_change` on its first line, and the notebook takes undo and redo from
the cell editors with capture-phase listeners in `render`
(`suzuri_capture_listeners_run_before_the_focused_child` pins that ordering). A new
upstream operation that adds, removes or reorders cells needs the same one-line call,
or it cannot be undone.

**Markdown cells render through live preview (permanent, not part of the bridge above).**
Upstream draws a rendered markdown cell with the `markdown` crate, which has no math,
and swaps in the cell's editor only while editing. In Suzuri the cell's editor is both
states: `MarkdownCell::render` in `crates/repl/src/notebook/cell.rs` shows it whenever
live preview is enabled, and `markdown_live_preview::reveal_source_only_while_focused`
keeps all source concealed until the editor has focus. Focusing the editor is what sets
`editing`. With live preview off (the setting, the toggle, or a quarantined file) the
cell falls back to upstream's renderer untouched. The delta is two `SUZURI:` hunks in
`cell.rs` and one dependency in `crates/repl/Cargo.toml`; keep them through a merge, and
`suzuri_markdown_cell_renders_through_live_preview_until_focused` fails if they are lost.
An unfocused cell also joins each paragraph's soft line breaks for display (a
concealment drawn as a space, `MarkerSet::soft_breaks`), so a hard-wrapped notebook
reflows as it does in Jupyter; the source is never rewritten, and the lines return while
the cell is being edited. Notes do not do this.

**Notebook UX is built in the fork (permanent).** Upstream's notebook editor moves
slowly, so Suzuri fills its gaps itself instead of waiting on Zed (#236): the logic
goes in fork-owned modules beside `notebook_ui.rs` (as `notebook_ui/disk_sync.rs`
does), with thin `SUZURI:` hunks in `notebook_ui.rs`. The cell list's scrollbar is
one such hunk. [zed#65469](https://github.com/zed-industries/zed/pull/65469) proposes
the same scrollbar upstream; if a merge brings it in, take upstream's version and
drop ours.

## Document menu

**Document is the only top-level menu Suzuri adds.** Separate Insert or Format menus,
Obsidian-style, were considered and rejected. A new writing command goes into Document
or its Format submenu.

**Grey out what cannot apply.** macOS enables a menu item when `cx.is_action_available`
finds a listener on the focused dispatch path, so a handler that is always registered
and checks applicability only when it runs leaves the item enabled and answers with a
toast. Register the listener per render, and only while the command can act:
`Editor::register_action_renderer` for editor commands (`markdown_writing::register`),
`Workspace::register_action_renderer` for workspace ones (`markdown_export::init`,
`citations`). Both are upstream APIs, so no vendor lines. The check runs every frame,
so keep it cheap: resolve a path, never copy the buffer's text.

Workspace action listeners are rendered by `MultiWorkspace`, not `Workspace`. A test
that roots its window at `Workspace::test_new` sees every workspace action as
unavailable; root it at `workspace::MultiWorkspace::test_new`, as
`citation_actions_are_available_only_where_they_apply` does. Call
`window.draw(cx).clear(cx)` before asserting on `is_action_available`.

**No `ctrl-alt` shortcuts on Windows.** Windows sends <kbd>AltGr</kbd> as Ctrl+Alt,
and AltGr+0 types `}` on German and similar layouts, so a `ctrl-alt-0` binding would
fire on every brace. The citation and heading shortcuts bind `cmd-alt-*` on macOS and
`ctrl-alt-*` on Linux only. Also taken: `cmd-1`…`cmd-9` (pane switching) and
`ctrl-1`…`ctrl-9` (tab switching), which is why headings use Google Docs'
`cmd-alt` digits rather than Typora's `cmd` digits. `cmd-b` and `ctrl-b` belong to
the left side bar, in a note too, so bold is `cmd-ctrl-b` on macOS (the branch
picker everywhere else) and `alt-b` on Linux and Windows.

## Voice mode

Shift pressed twice in a note starts a talk with Claude about it, and so does
Document → Talk About This Note. With `disable_ai` on there are no commands, no listener
for Shift and no section in the settings. The two entries of the Document menu stay and do
nothing: macOS draws them grey, while the menu that Linux and Windows draw in the window
does not ask whether an action is available.

**Where what is.** Every rule of the conversation is in `suzuri_voice/src/talk.rs`,
which has no window, no clock and no network: inputs go in, outputs come out.
`suzuri_voice_ui/src/talking.rs` carries them out, and `apply.rs` is the only file that
knows both the talk and the page. What the student reads is in `sentences.rs`, what
Claude reads in `suzuri_voice/src/context.rs` and `instructions.md`. The program of
Claude is started and understood in `suzuri_claude`, a small crate without sound, which
also asks it a single question (`ask_once`).

**Upstream APIs it stands on.** `Workspace::register_action_renderer` carries the
commands and also the listeners for Shift (`ShiftWatch::watch_window` in `shift.rs`),
since the keymap would wait a whole second for the second tap and not notice a click in
between. `follow.rs` tells from the events of `Pane`, `Workspace` and `MultiWorkspace`
whether the note is still in front; the microphone is closed when it is not, so an event
that upstream drops there matters. `Pane::unpreview_item_if_preview` keeps the tab that
a talk starts in.

**On a page being read** there is no cursor, so "this" is what is selected or was just
found, else what was clicked, else what is nearest to where one reads
(`thing_of_attention`, `reading::selected_on_page`). `TextColumn` carries the look of the
note, so that words at the foot have the column and the font of the page, and the page can
be scrolled until its end stands on them, and neither a match nor what comes with the next
page is left under them (`page_layer::covered_foot`). The words give way to a cursor under
them only in writing.
`test_things_are_found_on_a_page`, `test_on_a_page_only_what_is_selected_has_the_attention`,
`test_the_end_of_a_page_is_not_under_a_layer`, `test_a_match_is_not_left_under_a_layer`,
`test_a_turned_page_passes_nothing_under_a_layer` and, in `suzuri_voice_ui`, the tests
with `page` in their names fail if a merge drops it.

**It draws nothing while nothing moves.**
`test_the_page_is_drawn_only_while_something_on_it_moves` counts the frames of a talk that
listens in silence and of one that waits for Claude.

**The speech program is a program of its own**, so that a crash of its libraries does not
take the editor along. Its engines are behind the compiler flag
`--cfg suzuri_speech` and not behind a cargo feature, because `script/clippy` passes
`--all-features`: with a feature everybody would need CMake, Piper and ONNX Runtime. An
ordinary build has stand-in engines and needs none of them. Only
`script/build-voice-helper` sets the flag, through `.cargo/voice-helper-config.toml`. A
bundle made without `SUZURI_VOICE_PREFIX`, as every release so far, has no speech program,
and talks are in writing there. On Linux its libraries belong in `lib/voice` and never in
`lib`, where the editor and the graphics drivers would find them first (#136). On the Mac
they are in `Contents/Frameworks` and the data in `Contents/Resources/suzuri-voice`; the
app opens the microphone, so only the app needs the entitlement for it.

**Tests that no ordinary run includes.**

- The real Claude Code. Two of these cost about 0.10 dollars each:
  `SUZURI_REAL_CLAUDE=1 cargo test -p suzuri_voice --lib real_claude -- --ignored --nocapture --test-threads 1`.
  Run them when `instructions.md` or the lines of Claude Code change, and read the answers.
- The real engines, only on GitHub: the job `voice-helper` in
  `.github/workflows/suzuri-study-linux.yml` and in `suzuri-study-mac.yml` runs the
  ignored tests of `crates/suzuri_voice_helper/tests/speech.rs`. The jobs `linux` and
  `mac` check the program again in the finished tarball and disk image, `mac` on a newer
  system than the one it was built on and with the same tests. When `voice-helper` fails,
  `mac` still builds the app, without speech and with that in the name of the artifact.
  On `voice-part-1` they run only for a push whose last commit message holds `[app]`.
- The ordinary tests of the other two crates on a Mac:
  `.github/workflows/suzuri-voice-tests-mac.yml`, after a push that changes one of them.
  GitHub often has no Mac free for a quarter of an hour and then gives up ("not acquired
  by Runner"). That says nothing about the code: run the failed jobs again.

## Adding a setting

The chain is spread across crates and the compiler only catches part of it:

1. `crates/settings_content/src/settings_content.rs` — the `*SettingsContent` struct and its
   field on `SettingsContent`.
2. A `Settings` impl in the consuming crate (e.g. `MarkdownLivePreviewSettings`), reading
   from that content with defaults applied.
3. `crates/settings/src/vscode_import.rs` — constructs the content struct exhaustively, so a
   missing field is a compile error here.
4. `assets/settings/default.json` — the default value plus its user-facing comment.
5. `crates/settings_ui/src/page_data.rs` if it should appear in the settings UI, and
   `docs/content/docs/reference/settings.mdx` in `../suzuri.ai` if it should be documented.

## Cutting a release

Suzuri ships on the **dev** release channel, which is what makes
`[package.metadata.bundle]` — the block carrying Suzuri's branding — the one
`script/bundle-mac` selects, and what tells Zed's updater to update from Suzuri's
GitHub releases (see "In-app updates" below). Do not switch the channel casually:
`bundle-stable` is still Zed's own metadata, so a stable build would install itself
as `Zed.app`, and on any other channel the updater asks Zed's release server.

To release:

1. Bump `SUZURI_VERSION` in `crates/suzuri_update/src/suzuri_update.rs`.
2. Tag `suzuri-v<that same version>` and push the tag.
3. Once the release publishes, run `/update-log` in `../suzuri.ai`, and check that every
   user-facing feature since the previous tag has a page in `../suzuri.ai/docs`.

The two must agree: `SUZURI_VERSION` is what a running build compares against the
newest GitHub release, so a tag ahead of the constant ships a build that never
learns it is out of date. The `check-version` job in
`.github/workflows/suzuri-release.yml` fails the release early rather than letting
that happen.

**Suzuri's version is not the `version` in `crates/zed/Cargo.toml`.** That one is
upstream Zed's own (`Bump Zed to v1.17.0`), which upstream bumps on its own cadence
and every merge brings along — it tracks the Zed base this fork is built on, not
Suzuri's releases, and the two number lines are unrelated. `SUZURI_VERSION` lives in
a fork-owned file precisely so no merge can move it.

**Remote development rides on the release assets.** A shipped build copies
`zed-remote-server-<os>-<arch>` onto an SSH host, and fetches it from the GitHub
release for `SUZURI_VERSION` (`suzuri_update::remote_server_download_url`). Upstream's
`dev` channel refuses to download a server at all and names it `...-dev-build`, so the
fork patches `ensure_server_binary` in the SSH/Docker/WSL transports and
`AutoUpdater::get_release_asset` (all tagged `SUZURI:`) to treat `dev` like a release.
Three consequences: every bundle job must publish its remote server (the workflow's
upload steps do, with `if-no-files-found: error`); client and server must come from the
same commit, so never replace a release's assets by hand; and a locally bundled,
untagged build will look for a release that does not exist — dogfood remoting from a
debug build, which compiles the server from source instead.

**In-app updates.** Zed's own updater (`auto_update`) downloads, installs and
restarts; the fork only points it at Suzuri. On the dev channel it takes its running
version from `SUZURI_VERSION`, resolves the `zed` asset through
`suzuri_update::latest_app_release` (the DMG, installer `.exe` or tarball of the
newest `suzuri-v*` GitHub release), and opens that release's page as the release
notes; Zed's release server is never asked. `ReleaseChannel::poll_for_updates` is
true for a dev build only when `ZED_BUNDLE` was set at compile time, which every
bundle script does, so a `cargo run` build never rsyncs a release over its target
dir. Two installer details are fork-owned: the DMG mounts at an explicit
`-mountpoint` because `bundle-mac` names the volume Suzuri, and the Linux tarball's
folder is `suzuri.app`. All hunks are tagged `SUZURI:`. The macOS install rsyncs
over the running bundle with no rollback, exactly as Zed does; the DMGs are
Developer ID signed and notarized, so the result passes Gatekeeper.

**Single instance.** Upstream skips the single-instance check on the Dev channel, so a
shipped Suzuri on Windows and Linux opened a second process for every file opened from
the desktop (#229). The `SUZURI:` hunk in `crates/zed/src/main.rs` runs it when
`ZED_BUNDLE` is set, except on macOS, where Launch Services already routes opens and a
test bundle must be able to run beside the installed app. The Windows installer's Dev
`$appMutex` in `script/bundle-windows.ps1` is the runtime name,
`Zed-Editor-Dev-Instance-Mutex`. Upstream's names for the other channels do not match
their runtime names, so do not copy theirs back in a merge.

## Crash recovery

The dev channel installs no crash handler (`should_install_crash_handler` is false), so
upstream's fallback prints a panic to stderr and exits. A Dock launch has no stderr, and
session restore then reopens whatever caused the panic, which is how one bad file turned
into an app that quit a fraction of a second after every launch (#56). `suzuri_recovery`
replaces that fallback: the panic and backtrace go into `Suzuri.log` (`~/Library/Logs/Suzuri/` on macOS), and a small
`suzuri-recovery.json` in the data dir records the file most recently activated in any
pane. A panic within 30 seconds of that activation blames the file. On the next launch a
blamed file opens with live preview off (strike one); after two consecutive crashing
launches it is left out of session restore (strike two). A launch that ends without a panic
clears all strikes. The suspect is recorded from a `Pane` observer, which subscribes ahead
of the workspace's own pane handler; that order is load-bearing, because the status bar
reads the newly active editor's display map inside that handler, which is exactly where
a layout panic fires. To reproduce a Dock-style crash and see the log line, run a
source build with `ZED_RELEASE_CHANNEL=nightly` beside the installed app.

## Own folders

Suzuri's `paths::APP_NAME` is "Suzuri", so its settings live in `~/.config/suzuri`,
its data in `~/Library/Application Support/Suzuri` (XDG `suzuri` on Linux,
`%APPDATA%`/`%LOCALAPPDATA%\Suzuri` on Windows), and its log in
`~/Library/Logs/Suzuri/Suzuri.log`. Until 0.5.8 it shared all of Zed's, which is
why upstream's binary-name assert in `main.rs` is gone: the binary stays `zed`.
Project `.zed/` folders and `~/.zed_server` on SSH hosts are deliberately shared.

`suzuri_migration::migrate_from_zed` runs before `init_paths` and copies a Suzuri
user's state (the whole config folder, plus `db/0-dev`, `db/0-global`, `threads`,
`extensions`, `typeset_compilers`, `prompts`, `suzuri-recovery.json`) when Suzuri's
config folder does not exist yet and Zed's data folder shows Suzuri used it
(`db/0-dev` or the recovery file). Zed's folders are never modified. A Zed-only user
gets a clean start and the welcome page's **Zed** import button.

Shipped builds (dev channel with `ZED_BUNDLE`) replace Zed's dev-only
plain-text `development_credentials` provider with the keychain, moving the file's
entries in at startup. Keychain items are named `suzuri:<url>` so they never collide
with Zed's bare-URL items, which also spares macOS permission prompts. A `cargo run`
build keeps the file provider.

Suzuri registers the `suzuri://` URL scheme, not `zed://`, so links on the web keep
opening Zed (`crates/zed/Cargo.toml` bundle metadata, `script/bundle-linux`, `zed.iss`
via `bundle-windows.ps1`, and `cli: register zed scheme`). `OpenListener` rewrites an
incoming `suzuri://` to `zed://`, so every upstream handler applies unchanged. A
`zed://` link clicked in a note stays in Suzuri, but other in-app links that go through
`cx.open_url` (terminal, plain markdown) reach whichever app owns `zed://`.
