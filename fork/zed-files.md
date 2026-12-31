# What the fork changes in Zed's own files

Before you change a Zed file, or when a merge brings a conflict in it, search for its name in all
descriptions: `grep -rn 'wrap_map.rs' fork crates/*/FORK.md`. Read only the entries that name it. A
change that belongs to one of our crates is described in that crate's `FORK.md`, not here.

Finding nothing does not mean that the fork left the file alone: some changes were never described.
The exact change is `git diff $(git merge-base upstream/main HEAD) HEAD -- <path>` (first
`git fetch upstream main`, see `fork/merging.md`). When you have understood one that is not
described, add an entry.

Each entry says what the change is for. Older ones also name tests; do not copy that.

## agent_servers

### An agent chat that is gone

An agent chat that is gone: agents keep no empty chats, so asking for one again ended in "Failed to Launch" for good. An empty one is replaced by a new chat without a word, with the unsent text; one with messages says "This chat is gone." and offers a new chat. Every other load error stays as upstream has it

Files: `crates/agent_servers/src/acp.rs` (`is_resource_not_found`), `crates/agent_ui/src/conversation_view.rs` (`ServerState::ChatIsGone`, `last_seen`, `begin_anew`), `crates/agent_ui/src/conversation_view/thread_view.rs`

## agent_ui

### Open Thread in Claude Code

Open Thread in Claude Code: hands a Claude Agent thread to `claude --resume <session-id>` in a terminal tab, with install guidance when the CLI is missing

Files: `crates/agent_ui/src/suzuri_open_in_claude_code.rs`, `crates/agent_ui/src/agent_panel.rs` (menu entry), `crates/agent_ui/src/agent_ui.rs` (module)

## auto_update

### Remote server provisioning on the dev channel

Remote server provisioning on the dev channel (SSH/Docker/WSL remotes; see `fork/release.md`)

Files: `crates/auto_update/src/auto_update.rs` (`get_release_asset`), `crates/remote/src/transport/ssh.rs`, `docker.rs`, `wsl.rs` (`ensure_server_binary`)

## command_palette

### The command palette answers everyday words

The command palette answers everyday words: the sentence of a command (its doc comment) is shown beside the name and searched, below the names and above names that only hold the letters typed. So the doc comment of an action is something a user reads and searches; a few of Zed's were reworded for that. In a folder of notes the commands about programming are left out, whole families and single actions, unless `command_palette.show_programming_commands` asks for them. A new family or action that is about programming goes into the lists in `everyday_words.rs`; `test_everyday_words_among_all_commands` fails if one is renamed or another command gets in front of an everyday word. `test_used_commands_rank_above_unused_when_filtering` was changed to match

Files: `crates/command_palette/src/everyday_words.rs`, `crates/command_palette/src/command_palette.rs` (tagged hunks), `crates/command_palette/src/command_palette_settings.rs`, `crates/settings_content/src/settings_content.rs`, `crates/settings/src/vscode_import.rs`, `crates/settings_ui/src/suzuri_page.rs`, `crates/zed_actions/src/lib.rs`, `crates/workspace/src/pane.rs` and `workspace.rs` (tagged doc comments)

## editor

### No code actions without a provider

An editor without a provider skips the delayed request for code actions. Otherwise an excerpt and each box inside it redraw the window a quarter of a second into the slide.

Files: `crates/editor/src/code_actions.rs` (`refresh_code_actions_for_selection`)

### Lists of results are for looking

Lists of results are for looking: a folder search, references, diagnostics, bookmarks, git changes and an agent's changes show the files themselves, and typing over them changed notes unnoticed. They are read only unless `edit_in_results` is on (Settings → Suzuri). Typing or pasting over a folder search starts the next search, Enter opens the note with one cursor and nothing selected, and the replace row, undo and restoring a git change work as before because they ask `is_locked` instead of `read_only` (saving asks `capability`, as for a page of reading mode, which `is_locked` counts as locked). A quick fix chosen from its menu works there too. Undo in a list takes back only the list's own last change, not what was written in the notes since. The inline assistant does not open in a read-only editor. Enter held down stays with what had the focus when it was pressed, because its repeats put line breaks into the note it had opened (`test_a_held_enter_does_not_go_on_in_what_it_opened` in gpui fails if a merge drops it). Dragging selected text, `editor::InsertSnippet` and composing a completion now respect a read-only editor, which upstream's do not. A new view of several files calls `set_is_results_list`

Files: `crates/editor/src/editor.rs` (`set_is_results_list`, `is_locked`, `replace_ranges`, `undo`, `start_transaction_at`, `move_selection_on_drop`, `insert_snippet_with_autoindent`), `completions.rs`, `code_actions.rs`, `split.rs`, `element.rs` (`register_actions`), `items.rs`, `git.rs`, `navigation.rs`, `bookmarks.rs`, `editor_settings.rs`, `results_list_tests.rs`, `crates/search/src/project_search/`, `crates/search/src/project_search.rs` (one line each for the mark, the subscription and the paste), `crates/diagnostics/`, `crates/git_ui/src/diff_multibuffer.rs`, `conflict_view.rs`, `crates/agent_ui/src/agent_diff.rs`, `inline_assistant.rs`, `crates/gpui/src/window.rs` (`focus_at_key_press`), `crates/settings_ui/src/suzuri_page.rs`

### Concealment + highlight hooks live preview needs

Concealment + highlight hooks live preview needs

Files: `crates/editor/src/display_map.rs`, `display_map/fold_map.rs`, `fold.rs`, `crates/editor/src/selections_collection.rs`

### Native per-line typography and visual row geometry

Native per-line typography and visual row geometry

Files: `crates/editor/src/display_map.rs`, `crates/editor/src/display_map/wrap_map.rs`, `crates/editor/src/editor.rs`, `crates/editor/src/element.rs`, `crates/editor/src/element/header.rs` (sticky scroll keeps base typography), `crates/editor/src/scroll.rs`, `crates/editor/src/scroll/autoscroll.rs`, `crates/terminal_view/src/terminal_element.rs`

### Bold, italic and heading text in a note wraps at the width it is drawn in

Bold, italic and heading text in a note wraps at the width it is drawn in. Without it a row of bold words ends past the edge of the column, and the page can be moved sideways. A row is measured again only when what is bold in it changes. `test_bold_words_wrap_at_their_own_width` fails if a merge drops it

Files: `crates/editor/src/display_map/wrap_faces.rs`, `crates/editor/src/display_map/wrap_map.rs` (`Face`), `crates/editor/src/display_map.rs`, `crates/markdown_live_preview/src/highlights.rs` (`apply_heading_line_styles`)

### Native heading search reveal and Vim integration regressions

Vim selects matches directly. `vim_matches_in_a_property_delimiter_show_before_the_edit` and `vim_search_selection_at_opening_properties` check that single and multiple matches are visible before a change or deletion.

Files: `crates/editor/src/editor.rs` (`selection_is_from_search`), `crates/vim/src/test.rs`, `crates/vim/src/test/native_markdown.rs`, `crates/vim/Cargo.toml` (test-only live-preview dependency)

### Rows of any height

Rows of any height: room above and below a line's text, and blocks drawn at their own height instead of rounded up to whole rows. The row heights are kept until the text, the blocks or the styles change. `test_room_around_lines_and_blocks_at_their_own_height` fails if a merge drops it

Files: `crates/editor/src/display_map/row_layout.rs`, `crates/editor/src/display_map.rs` (`VisualRowMap::new`, the two snapshots), `crates/editor/src/display_map/block_map.rs` (`version`), `crates/editor/src/element.rs` (`text_viewport_y`, `measured_blocks`, `paint_highlighted_range`)

### Blocks are measured before they are drawn

Before the editor computes its scroll limits, the note measures the blocks near the window and the place it is going to. A box measures its own contents before reporting its height. A few milliseconds each frame go to the rest. The same text width and row rounding apply when drawing. `nested_heights_before_scroll`, `test_formulas_count_with_their_height_before_they_are_drawn`, `test_callouts_and_tables_are_measured_before_they_are_drawn` and `test_the_screen_stays_when_heights_above_become_known` fail if a merge drops it

Files: `crates/editor/src/blocks_ahead.rs`, `crates/editor/src/editor.rs` (`Addon::before_layout`), `crates/editor/src/element.rs` (`prepaint`, `render_block`), `crates/editor/src/display_map/row_layout.rs` (`set_block_heights_ahead`), `block_map.rs` (`custom_block_rows`), `fold_map.rs` and `wrap_map.rs` (widths of formulas in a line, told by an owner), `crates/markdown_live_preview/src/heights.rs` and its modules

### One baseline for a row

One baseline for a row: words in another face or font (bold, code) and characters from a fallback font stand level with the row's own text font, though a hidden mark cuts the row into pieces. `test_a_row_of_several_fonts_has_one_baseline` fails if a merge drops it

Files: `crates/editor/src/element/row_baseline.rs`, `crates/editor/src/element.rs` (`from_chunks`, the letter in a block cursor); `crates/markdown_live_preview/src/level_text.rs` does the same for pieces that are elements (titles of callouts, cells of tables, the pinned question)

### Lists that hang while writing

Lists that hang while writing: a wrapped item goes on under its words. The space after the mark is a placeholder that ends at a whole number of spaces, and the wrapped rows stand in by as many. `test_a_wrapped_item_goes_on_under_its_words` fails if a merge drops it

Files: `crates/editor/src/hanging_lines.rs`, `crates/editor/src/display_map/fold_map.rs` (`hangs_line`), `crates/editor/src/display_map/wrap_map.rs`, `crates/editor/src/element.rs` (`from_chunks`), `crates/markdown_live_preview/src/list_hang.rs`

### An element drawn over the top of an editor's text, moving none of it

An element drawn over the top of an editor's text, moving none of it: the question kept in view while it is solved, and the line and the words of the voice mode. It is also told where each row of the text is drawn (`Editor::drawn_text`), which has to agree with `element.rs`; `test_the_text_is_where_the_editor_says` in `markdown_live_preview` fails if it does not

Files: `crates/editor/src/text_overlay.rs` (`TextOverlay`, `DrawnText`), `crates/editor/src/editor.rs` (field and exports), `crates/editor/src/element.rs` (one call in `prepaint`, one in `paint`); the strip itself is `crates/markdown_live_preview/src/question_strip.rs`, and what it shows, the asking sentences of a question or of the part being worked on, is found in `question_strip/asked.rs`

### A search starts with what the reader sees selected

A search starts with what the reader sees selected, not with the source of the widget the cursor is in. `test_a_search_starts_with_what_is_selected` fails if a merge drops it

Files: `crates/editor/src/items.rs` (`query_suggestion`), `page.rs` (`selection_to_search`), `editor.rs` (`Addon::selected_on_page`)

### What the line asks of shared crates, which a merge must not drop

What the line asks of shared crates, which a merge must not drop: room that opens between two rows of a note while the text stays as it is (`set_opening`; `test_an_opening_comes_on_top_of_the_room_of_its_line` fails without it), a found piece drawn with its formulas and lights, with headings, the column of a page also where no note is open and the size of its formulas and headings, and the cover below a line, set and taken away

Files: `crates/editor/src/display_map/row_layout.rs` (`DisplayMap::set_opening`, `Editor::set_opening`), `crates/markdown_live_preview/src/found_piece.rs`, `page_layer.rs` (`drawn_column`, `empty_column`, `TextColumn`), `sheet.rs` (`cover_below`, `uncover_below`), `question_strip.rs` (`draw_piece`), `markdown_live_preview.rs` (exports), `crates/theme_settings/src/theme_settings.rs` (exports `adjust_buffer_font_size`)

### A change of theme gives the marks of a note their new colours where they stand

A change of theme gives the marks of a note their new colours where they stand, instead of going through the whole note, which cost 18 times a plain picture with 300 formulas. **A new kind of highlight in the preview has to be added to `HighlightColors::paint`, or it keeps the colour of the old theme**; no test notices. `test_recolored_highlights_keep_their_ranges_and_wrapping` (editor) fails if a merge changes `recolor_text_highlights`, and without it the preview does not compile; `test_step_of_the_lamp_does_nothing_for_the_whole_note` fails if a theme goes through the whole note again

Files: `crates/editor/src/display_map.rs` and `crates/editor/src/editor.rs` (`recolor_text_highlights`), `crates/markdown_live_preview/src/highlights.rs` (`HighlightColors`, `recolor_highlights`)

### Addons hear of an edit before the ranges it touches are worked out

An addon can refuse a command before it changes the note. A command in a field drawn inside it belongs to that field. `a_field_in_the_note_keeps_commands_off_the_page` checks both ways, with and without a sheet.

For an accepted edit the sheet lifts first, and for the length of the command the hidden comments and the drawn blocks it can reach are source again. The hook is told which editor action it is for; typing, Vim and edits made from code come without one. Vim's visual mode selects source in the same way, by a hook of its own, because it is no edit and leaves the sheet where it is. `test_transactions_do_not_reach_under_the_sheet`, `test_editing_beside_a_hidden_comment_leaves_it_alone`, `test_deleting_below_a_widget_leaves_it_alone` and, in vim, `test_lines_beside_a_widget_go_without_it`, `test_selecting_a_blank_line_leaves_the_widget_below` and `test_selecting_leaves_the_sheet_where_it_is` fail if a merge drops it

Files: `crates/editor/src/editor.rs` (`Addon::refuses_command`, `Editor::refuses_command`, `Editor::a_field_has_the_keys`, `Addon::before_edit`, `Editor::prepare_edit`, `start_transaction_at`; `Addon::before_selection`, `Editor::prepare_selection`), `crates/editor/src/element.rs` (`register_editing_action`, which stands in for `register_action` in the whole read-write block), `crates/editor/src/input.rs` (`replay_insert_event`), `crates/markdown_writing/src/markdown_writing.rs` (`register`, whose actions the editor does not know), `crates/vim/src/normal/delete.rs` and `crates/vim/src/visual.rs` (deleted lines end where the block ends that the motion took), `crates/vim/src/visual.rs`, `crates/vim/src/vim.rs` (`switch_mode`, `start_recording`) and `crates/vim/src/normal/mark.rs` (`create_visual_marks`) for the calls of `prepare_selection`, `crates/markdown_live_preview/src/before_edit.rs`, `crates/markdown_live_preview/src/sheet.rs`

### The end of a row is the end of its line

The end of a row is the end of its line, not of what a concealment hides after it together with the line break: a comment on the last line, or the note under the sheet. `test_a_line_ends_before_the_comment_below_it` fails if a merge drops it. A selection that ends in hidden lines, or right where they end, keeps its place there, or its end would come before its start and crash the editor; `resolving_selections_keeps_endpoints_in_hidden_lines` and `test_a_match_at_the_end_of_hidden_lines_can_be_selected` fail if a merge drops that

Files: `crates/editor/src/display_map/fold_map.rs` (`FoldPoint::to_inlay_point`, `FoldSnapshot::is_end_of_hidden_lines`, two helpers on `Transform`), `crates/editor/src/selections_collection.rs` (`resolve_selections_via_display_round_trip`)

### The start of a line is the start of its text

The start of a line is the start of its text, not of the comment or block id hidden above it, which is on the same row: for Home, Select Line, a step up, added cursors, the mouse and columns. Hidden lines at the start of a row stay a place of their own, which a step down or to the left gets to, and where a selection from above ends. `test_a_line_starts_after_the_comment_above_it`, `test_going_up_ends_after_the_comment_above_the_line`, `test_a_click_left_of_a_line_leaves_the_comment_above_it`, `test_words_and_lines_are_selected_past_a_hidden_comment` and `test_selecting_columns_leaves_the_comment_above_a_line` fail if a merge drops it

Files: `crates/editor/src/display_map/fold_map.rs` (`FoldSnapshot::after_hidden_lines`), `crates/editor/src/display_map.rs` (`DisplaySnapshot::after_hidden_lines`, `prev_line_boundary`), and the places that call it: `crates/editor/src/movement.rs` (`up_by_rows`), `crates/editor/src/element.rs` (`point_for_position`), `crates/editor/src/selection.rs` (`before_hidden_lines` and its two calls, `select_columns`), `crates/editor/src/selections_collection.rs` (`build_columnar_selection`), `crates/editor/src/columnar_selection.rs` (`text_start`)

### An addon can take typed text before it goes to the cursor

An addon can take typed text before it goes to the cursor: over selected table cells it is written in the first of them, and at either end of a drawn table or of the properties, where it would break them, it gets a line of its own. `test_typing_over_selected_cells_replaces_them` and `test_what_is_typed_at_an_end_of_a_widget_gets_a_line_of_its_own` fail if a merge drops it

Files: `crates/editor/src/editor.rs` (`Addon::typed_text`, `Editor::addon_takes_text`), `crates/editor/src/input.rs` (one tagged call each in `replace_text_in_range` and `replace_and_mark_text_in_range`)

### Columns selected with the mouse start where the button was pressed

Columns selected with the mouse start where the button was pressed, also when the press folds lines away above that place. The press is kept as a place in the note, not as a row on the page, which may no longer exist by the next move. `test_columnar_selection_when_lines_are_folded_meanwhile` crashes if a merge drops it, and `test_columns_start_where_the_button_was_pressed` fails

Files: `crates/editor/src/editor.rs` (`PressedColumn`, `ColumnarSelectionState`), `crates/editor/src/selection.rs` (`begin_columnar_selection`, `select_columns`)

### The mouse can be ahead of the painted page

The mouse can be ahead of the painted page: a press shows and hides source, which moves the rows, and the next event is there before the next paint. A place that goes on to the display map is taken from the painted page to the text and from there to the rows of now. New code that hands the pointer's place to `select` or to anything else that reads the current map calls `current_point_for_position`; what reads the painted snapshot goes on with `point_for_position`. The links of a page are looked for in the text of now as well. The tests in `tests/mouse_before_paint.rs` crash or fail if a merge drops it

Files: `crates/editor/src/element.rs` (`PositionMap::current_point_for_position`), its calls in `crates/editor/src/element/mouse.rs` (all handlers but `mouse_moved`) and `crates/editor/src/editor.rs` (`update_selection_mode`), `crates/editor/src/page.rs` (`page_link_at`), `crates/editor/src/element/header.rs` (a click on a sticky header)

### Selected text that is pressed and let go elsewhere

Selected text that is pressed and let go elsewhere before any drag counted selects from the press to there. Drags do not count while a scroll to the cursor is waiting, and Zed panics on that release in a debug build. `test_selected_text_let_go_elsewhere_before_a_drag_counts` crashes if a merge drops it

Files: `crates/editor/src/element/mouse.rs` (`mouse_up`)

### A press on a sign of a drawn formula puts the cursor at that sign in the source

A press on a sign of a drawn formula puts the cursor at that sign in the source, before it or after it by the half that was pressed. The formula knows the place (`math_render::source_position`: a second layout with each sign in a colour of its own) and tells the editor just before the press reaches it; the editor puts the cursor there instead of at the start of what the drawing replaces, and a mouse that moves less than 5 px selects nothing yet. The title of a callout does the same for its text, and a middle click and the menu of the mouse paste at that place. A press beside a callout or a quote goes to the line at that height (`place_beside`), so that none goes before the `>`, where a letter would break it. The first press of a double click is remembered (`place_of_press`: where it was, in the text of that time), and the second and third go to that place, since the first one shows marks, such as the stars around a bold word, that move other text under the mouse. A mouse that moves less than 5 px then selects nothing else either. A press beside another drawn block is aimed at the end of the line it is next to; beside a table or the properties, letting go opens the field there. `test_a_click_on_a_sign_in_a_sentence`, `test_a_hand_that_shakes_selects_nothing`, `test_a_middle_click_pastes_into_the_title`, `test_a_letter_typed_after_a_click_beside_a_widget`, `test_no_click_on_a_callout_goes_before_its_marks`, `test_the_menu_of_a_title_works_where_it_was_clicked`, `test_a_double_click_on_selected_text_selects_the_word`, `test_a_hand_that_shakes_in_a_double_click_selects_only_the_word`, `test_a_double_click_on_a_marked_word_selects_the_word` and `test_a_double_click_in_the_title_of_a_callout_selects_the_word` fail if a merge drops it

Files: `crates/editor/src/aim.rs`, `crates/editor/src/editor.rs` (the field), `crates/editor/src/element/mouse.rs` (one tagged call each after the three places a click begins, before a selection ends, and in `mouse_dragged`, a tagged condition where a middle click pastes, and the tagged place of every press); the rest is `crates/markdown_live_preview/src/aim.rs`, `beside.rs`, `title_press.rs` and `crates/math_render/src/sign_places.rs`

### The right-click menu of a note

The right-click menu of a note: cut, copy, paste, and what fits the thing under the mouse, without the lines for code. An addon can give the menu; when it gives none, as for a code file, the editor shows its own. A cell of a table opens a menu itself (`open_for_cell`), because the editor takes a click anywhere in a drawn table for one at its first line, which Cut would take. `test_the_menu_of_a_line` and `test_code_keeps_its_menu` fail if a merge drops it

Files: `crates/editor/src/editor.rs` (`Addon::context_menu`), `crates/editor/src/mouse_context_menu.rs` (one tagged branch); the menu itself is `crates/markdown_live_preview/src/note_menu.rs`

### A note is shown only once its layout is right

An editor with a live preview can retry its layout when a widget has a different height as drawn. A note records the text at the top inside a box for the next change of height (`reading::remember_top`). The editor measures where that text is before scrolling (`Editor::apply_hold`). Only the editor itself applies a hold. If row geometry changes it repeats the original request within the frame. A held line inside a box moves with its pane (`a_box_moves_with_its_pane`). When the search bar opens or closes, the line keeps its position on screen even if no row changed (`the_page_under_search_and_the_line`). After ten frames that did not settle it stops, in case two heights take turns.

Files: `crates/editor/src/settled_layout.rs`, `crates/editor/src/element.rs` (the first lines of `prepaint`, `is_settling`, the end of the prepaint depth), `crates/editor/src/scroll.rs` (`autoscroll_request`), `crates/editor/src/editor.rs` (`Addon::after_layout`, `settling`), `crates/editor/src/display_map/row_layout.rs` (`set_line_height`), `crates/markdown_live_preview/src/callout_block.rs` (`CalloutBodyElement`), `crates/suzuri_clock/src/exam.rs`

What that takes is counted for tests in `crates/editor/src/page_counts.rs`, from one tagged call each in `element.rs` (`prepaint`, and where blocks are resized), `scroll.rs` (`set_anchor`) and `scroll/autoscroll.rs` (`request_autoscroll`). None of it is built into the app. The rows of `page_stays.rs` in `suzuri_rules` fail if a merge drops the count of layouts

### Many widgets on a page that get their real height at once

Other owners of blocks can still discover their height during layout. When a screen of such blocks shrinks, each pass can bring up more of them. At the end of Zed's prepaint depth, apply the last sizes and let the changed row map request another attempt within the same limit. `test_a_page_of_widgets_lower_than_thought` and `test_a_page_comes_to_rest` exercise the two limits

Files: `crates/editor/src/element.rs` (the end of the prepaint depth), `crates/editor/src/settled_layout.rs` (`may_retry`)

### Lines selected with the mouse stay as they are when the button is let go

Lines selected with the mouse stay as they are when the button is let go, without the block drawn below them, and a click that puts the cursor in a drawn block selects none of it. `test_a_line_clicked_above_a_widget_goes_without_it` and `test_a_press_on_a_widget_that_nothing_takes_selects_none_of_it` fail if a merge drops it

Files: `crates/editor/src/selection.rs` (`end_selection`)

### Toggle Comments and Toggle Block Comments beside a character of several bytes

Toggle Comments and Toggle Block Comments beside a character of several bytes, where they crashed. A fault of Zed's own, to be reported there; drop ours once theirs is fixed. `test_toggle_comments_beside_multibyte_characters` crashes without it

Files: `crates/editor/src/input.rs` (`comment_suffix_range`, `toggle_block_comments`)

### Typing over a carried right-hand side replaces it, brackets included

Typing over a carried right-hand side replaces it, brackets included. `a_bracket_typed_over_the_carried_text_replaces_it` fails if a merge drops it

Files: `crates/editor/src/input.rs` (`suspend_auto_surround`), `crates/editor/src/selection.rs` (ends it when the selection changes), `crates/editor/src/editor.rs` (the field), `crates/markdown_writing/src/carry_line.rs`

### In a note, `>` or a fence at the start of a line does not close the fold above it

In a note, `>` or a fence at the start of a line does not close the fold above it. `test_a_folded_line_shows_and_is_cut_without_the_widget_below` fails if a merge drops it

Files: `crates/editor/src/display_map.rs` (`closing_bracket_indent_len`)

### Editable preview navigation

Editable preview navigation

Files: `crates/editor/src/editor.rs` (`RowMotion`, `Addon::blocks_to_reveal_before`; the logic lives in the addon), `crates/vim/src/motion.rs`, `crates/vim/src/vim.rs` (Vim motions bypass editor actions)

### Markdown attachments

Markdown attachments: drag-and-drop and clipboard paste. A picture whose attachments folder cannot be made, or whose note is on another computer, is saved beside the note by the regular paste after a wait, and its link takes the place of the words marked when Paste was pressed. Text typed meanwhile, a newer selection, and text written inside the marked words stay; the picture is one Undo of its own once the reader has moved on or words were marked.

Files: `crates/editor/src/items.rs`, `crates/editor/src/clipboard.rs`

### Unsaved text is never taken out of the database while it is nowhere else

Unsaved text is never taken out of the database while it is nowhere else. A trigger on the `editors` table puts the text of every row that goes (also with its whole window) into `suzuri_unsaved`, and after each writing of a window it is kept (`Why::NotOpened`), comes back in a tab (a page without a file) or stays. What is closed without saving is given up (`Item::give_up_unsaved`). An editor with nothing unsaved (after a save that succeeded) forgets the text in its row at once (`unsaved::watch`, `Writing`), or a row that lags behind would be taken for unsaved text and told of. Files named beside their folder at a start bring that window's tabs back. `suzuri_disk_changes/src/tests/starts.rs` fails if a merge drops it. A migration of `EditorDb` that makes the `editors` table anew has to make the trigger again

Two windows on the same folder can share one saved layout. Opening one leaves the other’s live tabs in the database. At the next start the folder also brings back drafts missing from that layout. A draft takes the place of a clean tab for the same file. Only extra copies of an untitled page missing from the layout are folded together. A new tab can get the number of a tab in a later pane. It waits until that pane has read the file name and draft, then lets the trigger keep any unsaved text before writing its own. Saving or discarding the new tab cannot clear the old row. This also protects tabs without a folder and when restoring drafts is off. See `three_panes` in `suzuri_disk_changes/src/tests/starts.rs`. See `two_windows_lose_nothing` in `suzuri_disk_changes/src/tests/rules/restarts.rs`.

Files: `crates/editor/src/unsaved.rs`, `crates/editor/src/editor.rs`, `crates/editor/src/items.rs`, `crates/workspace/src/workspace.rs` (`AfterWorkspaceWritten`, `new_local`, `load_workspace`, `retire_previous_editor`), `persistence.rs` (`editor_ids`, `editor_tabs`, `is_missing_page`), `persistence/model.rs` (`restore_unlisted_drafts`), `pane.rs`

### The line that is written, or the one in the middle of a page that is read

The line that is written, or the one in the middle of a page that is read, stays where it is on the screen when text comes into the note from elsewhere, also while the formulas in it get their height. While a line is held, a page set like a book does not put its top back (`holds_line`, asked by `held_in` and `keep` in `reading/place.rs`). `test_a_held_line_stays_when_text_comes_in_above_it` and `the_line_in_the_middle_of_a_page_stays` fail if a merge drops it. After a paste of a picture, the caret is held the same way, with the room below it that typing keeps (`show_pasted_caret`, which asks `fit_autoscroll_margins`); `test_a_pasted_picture_and_the_caret_are_seen` and `test_a_reader_who_leaves_before_the_height_stays` fail if a merge drops it. When the search bar opens or closes, the reader keeps a visible match at the same height in the window (`MeasuredPage::bar_moved`); `the_page_under_search_and_the_line` fails if a merge drops it

Files: `crates/editor/src/held_line.rs`, `crates/editor/src/scroll.rs` (`hold`), `crates/editor/src/scroll/autoscroll.rs` (`apply_hold`, `fit_autoscroll_margins`)

### The place in a note

The place in a note: a note opens at the line that was last at the top of the screen, with its cursor, after any number of restarts and also when it was closed. Zed keeps that under the number of the tab, which changes with every start, and writes it only when something moves. The line is found by its text when the note has changed, and what leads to a place of its own (a link to a heading, a search) scrolls there afterwards. It is kept in the app's database under the path of the file that supplied the text (the target of a link; the 1000 notes used last) and under the tab, never in the note. An older place under the path a note was opened by stays readable for the first file that path led to, not for another one after the link changes. In the middle of a callout the place goes by the position of its text in the measured body. `Editor::hold_opening` keeps it until somebody scrolls. New code that moves a page without scrolling it itself calls `leave_opened_place`. `test_a_note_stays_where_it_was_through_every_restart` and `test_a_note_opens_in_the_middle_of_a_callout` fail if a merge drops it A program that empties the file to write it anew does not lose the place: it is held as text until there is text again, and is what is stored meanwhile (`hold_place_while_emptied`; `test_a_note_emptied_for_a_moment_stays_at_its_place`).

Files: `crates/editor/src/note_place.rs`, `crates/editor/src/note_place/` (the database, tests), `crates/editor/src/editor.rs` (two methods of `Addon`, `read_metadata_from_db`, the subscriptions), `items.rs` (`for_project_item`, `serialize`, `cleanup`, `deactivated`), `selection.rs`, `held_line.rs` (`hold_opening`, `text_span`), `crates/markdown_live_preview/src/reading/place.rs` (`measured_text`)

### Undo of a change that an addon made

Checkboxes, table cells, property fields and picture controls write directly to the buffer. The preview calls `leave_selections_on_undo`, so undo leaves the cursor and does not log a fault. `test_undo_of_a_ticked_box_leaves_the_cursor` fails if a merge drops it

Files: `crates/editor/src/editor.rs` (`leave_selections_on_undo`, `is_undo_accounted_for`, `undo`)

## feature_flags

### Jupyter notebooks enabled by default

Jupyter notebooks enabled by default (temporary; see "Jupyter notebooks" in `fork/merging.md`)

Files: `crates/feature_flags/src/flags.rs`, `crates/repl/src/notebook/notebook_ui.rs`, `crates/repl/src/repl_editor.rs`

## fs

### Saving through either name of a note

A note with two names keeps the same file. Before writing in place, `Fs::write_backup` can put a private copy beside the note and hold its lock. On Unix it flushes both the file and its directory. `Fs::read_backup` opens an existing copy for reading and passes over a live writer. `Fs::overwrite_if` locks the opened file until the write finishes, so two writers using different names take turns. See `crates/suzuri_kept/FORK.md` for recovery.

Files: `crates/fs/src/fs.rs`, `crates/fs/src/change_places.rs`

## gpui

### The height of a new picture in the first frame

While a picture loads, the page reads its size from the file header within the shared frame budget. GPUI lays out that size as it does the finished picture. `a_picture_that_arrives_late` and `where_a_random_run_moved_it` check that nothing moves.

Files: `crates/gpui/src/elements/img.rs` (`Img::with_pending_size`), `crates/gpui/src/svg_renderer.rs` (`ParsedSvg::natural_size`)

### Inline code in its own font (`markdown_preview.code_font_family`) within a line of prose

Inline code in its own font (`markdown_preview.code_font_family`) within a line of prose: a highlight can name a font family, and soft wrap measures that text in it. `test_inline_code_is_drawn_and_wrapped_in_the_code_font` fails if a merge drops either half

Files: `crates/gpui/src/style.rs` (`HighlightStyle::font_family`), `crates/editor/src/display_map/wrap_map.rs`, `crates/editor/src/display_map.rs` (`refresh_wrap_font_highlight`), `crates/editor/src/editor.rs`, `crates/terminal_view/src/terminal_element.rs` (one initializer)

### An SVG makes Suzuri read no file

An SVG makes Suzuri read no file: an `<image>` or `<feImage>` is followed only to a picture inside the SVG, never to a path, as usvg's default would. Whatever reads an SVG of the user takes `gpui::usvg_options_without_files`. `test_an_svg_reads_no_file` (gpui) fails if a merge drops it from the renderer

Files: `crates/gpui/src/svg_renderer.rs`, `crates/project/src/image_store.rs` (two readers), `crates/suzuri_study/src/figure.rs`

### A modifier that is held while an input method writes text is no tap by itself

A modifier that is held while an input method writes text is no tap by itself, so that two capitals do not count as Shift twice and start a talk. `test_a_modifier_held_for_text_of_an_input_method_is_no_tap` fails if a merge drops it

Files: `crates/gpui/src/window.rs` (`Window::saw_text_input`), `crates/gpui/src/platform.rs` (`PlatformInputHandler`, two calls), `crates/gpui/src/key_dispatch.rs` (the test)

### A window can hold a painted page and paint it again up to a level edge

A window can hold a painted page and paint it again up to a level edge, so that two themes meet on one page, which can only be laid out in one within a frame. What the held page shows has to stay in the atlas: `test_dropped_svg_stays_while_a_page_that_shows_it_is_held` fails if a merge drops that from `reap_dropped_svgs`, after which formulas on the held side would turn into other pictures. `test_held_page_is_painted_on_its_side_of_the_edge_only` holds the rest. A new kind of `Primitive` needs a line in `content_mask` there

Files: `crates/gpui/src/scene/held_page.rs`, `crates/gpui/src/scene.rs` (module and exports), `crates/gpui/src/window.rs` (`last_held_page`, `reap_dropped_svgs`)

### What a frame painted, for a test to read

A test build keeps the lines of text that a frame painted (`Window::painted_text`), since what most views show can be read in no other way. A release has nothing of it. `what_is_covered_shows_nowhere` (suzuri_rules) reads it and fails if a merge drops it

Files: `crates/gpui/src/window.rs`, `crates/gpui/src/text_system/line.rs`, `crates/gpui/src/scene.rs` (`is_inked`)

## gpui_linux

### A Wayland window can open before the keyboard map arrives

Until Wayland supplies a usable keymap, the client skips modifier masks and key codes it cannot interpret. Once the map arrives, `wayland_modifiers_before_and_after_keymap` checks Shift, Caps Lock and changes of layout.

Files: `crates/gpui_linux/src/linux/wayland/client.rs` (`apply_modifiers` and the key handler)

## grammars

### Less than in a note

Typing `<` in `0 < x < L` leaves the inequality as written. Typing it over a selection still puts `<` and `>` around it. The test is `brackets_typed_in_full_stand_once_in_every_view`.

Files: `crates/grammars/src/markdown/config.toml`

### No LaTeX colors between the dollars of a note

The inline grammar of Markdown takes far more for a formula than the live preview draws, so that "$120 and $85" was colored as LaTeX. The fork does not inject LaTeX there. Zed's test of layers with one start brings that injection itself

Files: `crates/grammars/src/markdown-inline/injections.scm`

## language

### The test of bracket colors waits for its parser

It reads the colors at once, and a buffer of a test waits only 10 ms for its parser, which a busy computer does not keep

Files: `crates/language/src/buffer_tests.rs`

### A table row with nothing in it does not end the tree of a note

The grammar of Markdown gives up at such a row: below it there was no heading, box or quote for the outline, Enter, the colors and the page. Its parser is told of a letter there, in the same byte count, and of every edited line anew. The text is not touched.

Files: `crates/language/src/syntax_map.rs` (`parse_text`, `reparse_with_ranges`), `crates/language/src/language.rs`, `crates/language/src/suzuri_empty_rows.rs`

### What is taken back while a note is being saved stays taken back

**One write at a time to the same file.** `Buffer::begin_save` records the version going to disk in `SaveState`. Until `did_save` or `save_failed`, the page counts as unsaved if it differs from either that version or the last saved one. This includes a new note emptied during its first save. A file time alone cannot tell us about a conflict while we are writing. At the end, `end_save` compares the file with the outcome and wakes anyone waiting.

**What waits.** Ctrl+S and autosave wait for a running save and look at the file again. A close waits up to five seconds before asking about unsaved text. “Save” waits for the write to finish, while “Don’t Save” can close even on a hung disk. “Save as” can write to a different name even when the old file hangs. The buffer tracks both versions until the new write succeeds or fails. A late reply for the old file cannot switch the page back.

**What can replace the page.** A reload waits for a running save. It cannot undo a later key or read back a failed write. A fresh request can still reload the file. A save reports the time of its own write, even if the file has changed again. If a failed write may have changed the file, `fs::HalfWritten` keeps the page unsaved until it is saved or reloaded. If a save wrote its whole text and another program replaced the file before the save ended, the page keeps that landed version and time as saved but stays in conflict (`local_save_replaced`, `BufferEvent::SaveReplaced`). A later reload or successful save clears the extra state; `join_base_version` compares against the old saved version only while the page still equals that landed text, so a repeated identical save keeps the first prior version and changes made since the save use the landed one. Multi-buffer pages ignore that event as they ignore a needed reload.

The rows in `crates/suzuri_rules/src/tests/every_key/taken_back.rs` use `FakeFs` to delay or refuse writes and to stop them halfway. Remote saves (`save_remote_buffer`) do not report when they start. Two windows have separate buffers. Only notes share a lock across windows, in `suzuri_kept`.

Files: `crates/language/src/buffer.rs` (`SaveState`, `reload_impl`, `local_save_replaced`, `join_base_version`, `SaveReplaced`), `crates/project/src/buffer_store.rs` (`save_after`, `save_local_buffer`, `reload_buffers`), `crates/editor/src/items.rs` (`wait_for_saves`, `look_at_files`, `save`), `crates/workspace/src/pane.rs` (`save_item`, `reload_on_discard`), `crates/workspace/src/item.rs` (`look_at_files`), `crates/fs/src/fs.rs` (`Fs::write_into`, `HalfWritten`), `crates/worktree/src/worktree.rs` (`write_file_timed`), `crates/multi_buffer/src/multi_buffer.rs` (`on_buffer_event`: `SaveReplaced` ignored)

### Undo of what another program wrote

A reload is a transaction that no editor made, so it has no selections to give back. `Buffer::is_from_reload` tells the editor, which then does not log a fault; the editor still reports unexplained gaps in selection history. `test_undo_takes_back_what_another_program_wrote` fails if a merge drops it

Files: `crates/language/src/buffer.rs` (`reload_impl`, `is_from_reload`), `crates/editor/src/editor.rs` (`undo`)

## languages

### Built-in markdown-oxide language server

Built-in markdown-oxide language server

Files: `crates/languages/src/markdown_oxide.rs`, `crates/languages/src/lib.rs`

## markdown

### Optional plain block quote geometry

Optional plain block quote geometry

Files: `crates/markdown/src/markdown.rs` (style overrides preserve shared renderer defaults)

### The first frame of a text has its words, and the diagrams that were drawn before

A text that is new on a page is parsed before that page is shown, if it is done within the milliseconds that `crates/markdown_live_preview/src/frame_wait.rs` has for a frame; what is left of them goes to the pictures of its new diagrams. Zed parses in the background, so a table is first drawn with empty cells and grows. A diagram that was drawn already, with the same source and theme, is taken over by whatever text has it next: the last eight, and all that are shown. A block of a note is made anew when the text above it changes, and its diagram would go back to its source for a moment

Files: `crates/markdown/src/markdown.rs` (`first_parse_timeout`, `take_parsed`, `reset_within`), `crates/markdown/src/drawn_diagrams.rs`, `crates/markdown/src/mermaid.rs` (`MermaidState::update`, `CachedMermaidDiagram::new`, `keep_render`, `drop_images`), `crates/mermaid_render/src/mermaid_render.rs` (`PartialEq`)

### A Mermaid diagram keeps its picture until the one for the new theme is ready

A Mermaid diagram keeps its picture until the one for the new theme is ready, and is drawn again only once the theme has settled. Zed throws it away first, so the page jumps. `test_mermaid_keeps_its_picture_while_the_theme_changes` fails if a merge drops either

Files: `crates/markdown/src/mermaid.rs` (`render_again`), `crates/markdown/src/markdown.rs` (`MERMAID_THEME_DEBOUNCE`, `invalidate_mermaid_cache`)

## mermaid_render

### Mermaid's `layered` layout, the stand-in for ELK

Mermaid's `layered` layout, the stand-in for ELK, whose EPL-2.0 port a GPL build cannot ship (#227). `test_mermaid_layered_layout_is_available` fails if a merge drops it

Files: `crates/mermaid_render/Cargo.toml` (one feature)

## other

### The speech program with its real engines

The speech program with its real engines, built on GitHub and put into the Linux tarball and the Mac app (see `crates/suzuri_voice/FORK.md`)

Files: `script/build-voice-helper`, `script/fetch-speech-files`, `.cargo/voice-helper-config.toml`, `script/bundle-linux` and `script/bundle-mac` (blocks that do nothing without `SUZURI_VOICE_PREFIX`), `.github/workflows/suzuri-study-linux.yml`, `.github/workflows/suzuri-study-mac.yml`, `.github/workflows/suzuri-voice-tests-mac.yml`

### Issue chooser

Issue chooser (Bug, Crash, Feature request; labels, since a user-owned repo has no issue types). Zed's `10_`/`11_` templates are deleted: a merge that brings them back as a modify/delete conflict resolves by keeping them deleted

Files: `.github/ISSUE_TEMPLATE/config.yml`, `.github/ISSUE_TEMPLATE/suzuri_*.yml`

## outline

### Go to Symbol in a note is its contents list

Go to Symbol in a note is its contents list: only the headings, without the properties and the code in it, read as words and set in the interface's typeface. The tests in `crates/outline/src/outline.rs` that open `NOTE` fail if a merge drops it

Files: `crates/outline/src/headings.rs`, `crates/outline/src/outline.rs` (tagged hunks)

## outline_panel

A jump to a heading leaves room for the section below it, as in the contents list of a note.

Files: `crates/outline_panel/src/outline_panel.rs` (tagged hunk in `scroll_editor_to_entry`)

## project

### A long selected line builds its search quickly

A long literal pattern, such as a whole line of formulas selected in a note, is built as a noncontiguous NFA instead of a DFA. The DFA's table grows with every byte, and a long repeated pattern took more than 13 seconds to build. Occurrence highlights and Select Next still search the same text and find the same places.

Files: `crates/project/src/search.rs` (`literal_automaton`, `SearchQuery::text`), `crates/editor/src/selection.rs` (`build_query`)

### A folder of notes opens without the "Unrecognized Project" window

A folder of notes opens without the "Unrecognized Project" window. It stays in restricted mode exactly as upstream has it, with the button in the title bar and `ToggleWorktreeSecurity`; the window opens by itself once something is really held back: project settings, task or debug files, project skills, a git repository, or a language server other than the Markdown one the app starts for every note (`NOTES_LANGUAGE_SERVER`). Remote projects ask as upstream does. The `project` crate reports blocked operations through `TrustedWorktrees::hold_back`. Only code inside that crate can call it. If a new operation waits for trust, report it there so the user is asked (`security_modal::tests::unasked`).

Files: `crates/project/src/trusted_worktrees.rs` (`hold_back`), `lsp_store.rs`, `project_settings.rs`, `git_store.rs`, `crates/workspace/src/workspace.rs` (`check_worktree_trust_prompt`), `security_modal.rs` (tests)

## project_panel

### Project panel header (file/sort/refresh/collapse) and typeset preview menu entry

Project panel header (file/sort/refresh/collapse) and typeset preview menu entry

Files: `crates/project_panel/src/project_panel.rs`

## repl

### Notebook undo and redo for moving, inserting and deleting cells

Notebook undo and redo for moving, inserting and deleting cells (see "Jupyter notebooks" in `fork/merging.md`)

Files: `crates/repl/src/notebook/notebook_ui/cell_history.rs`, `crates/repl/src/notebook/notebook_ui.rs` (one tagged line in each of the five cell operations, the capture listeners in `render`, the field), `disk_sync.rs` (history cleared on reload), `assets/keymaps/default-*.json` (command-mode bindings)

### Notebook markdown cells rendered by live preview

Notebook markdown cells rendered by live preview, so they show math and the rest of what a note shows (see "Jupyter notebooks" in `fork/merging.md`)

Files: `crates/repl/src/notebook/cell.rs`, `crates/repl/Cargo.toml`, `crates/markdown_live_preview/src/markdown_live_preview.rs` (`reveal_source_only_while_focused`)

### Notebook cell list scrollbar, following the editor's `scrollbar.show`

Notebook cell list scrollbar, following the editor's `scrollbar.show` (see "Jupyter notebooks" in `fork/merging.md`)

Files: `crates/repl/src/notebook/notebook_ui.rs` (`cell_list`, and `measure_all` in `new`)

## settings

### Changes of the settings and the keymap go on being noticed after the file was replaced

Changes of the settings and the keymap go on being noticed after the file was replaced, as every atomic write does. `test_watch_config_file_goes_on_after_the_file_was_replaced` fails if a merge drops it

Files: `crates/settings/src/settings_file.rs` (`watch_config_file`)

## settings_content

### The bar with the open files can be there only while it is needed

The bar with the open files can be there only while it is needed: `tab_bar.show` takes `"when_several"` besides `true` and `false`. Each pane decides for itself, a pinned tab or a file dragged over the pane brings the bar too, and reading mode keeps it. What stands in for the bar (the icon and the unsaved name in the path) and Toggle Tab Bar ask whether it is seen, not the setting. `test_the_bar_is_there_while_several_files_are_open`, `test_what_goes_by_the_bar_asks_whether_it_is_seen` and `test_older_settings_files_stay_valid` fail if a merge drops it

Files: `crates/settings_content/src/tab_bar.rs` (`TabBarVisibility`), `crates/workspace/src/pane/tab_bar_visibility.rs`, `crates/workspace/src/pane.rs`, `crates/editor/src/tab_bar.rs`, `crates/editor/src/items.rs` and `element.rs`, `crates/settings/src/vscode_import.rs`, `crates/settings_ui/src/`, `assets/settings/default.json`, `docs/src/`

### Settings of the voice mode

Settings of the voice mode (`voice.model`, `voice.quiet`, `voice.shift_twice`). Their section is not on the page while `disable_ai` is on

Files: `crates/settings_content/src/settings_content.rs` (`VoiceSettingsContent`, its field, its name in `fallible_options`), `crates/settings/src/vscode_import.rs` (one line), `assets/settings/default.json`, `crates/settings_ui/src/suzuri_page.rs`, `crates/settings_ui/src/page_data.rs` (hands `cx` to that page)

### Settings plumbing, including Zed's telemetry turned off by default

Settings plumbing, including Zed's telemetry turned off by default (Suzuri collects none of its own)

Files: `crates/settings_content/`, `assets/settings/default.json`

## ui

### Application menu tests can read a rebuilt item's state

`ContextMenu::action_state`, compiled only for tests, lets the application menu test check the tick and disabled state shown after a stored menu is rebuilt. The `ui/test-support` feature exposes it to `title_bar` tests.

Files: `crates/ui/src/components/context_menu.rs` (`action_state`), `crates/ui/Cargo.toml` (`test-support`), `crates/title_bar/Cargo.toml` (test dependency), `crates/title_bar/src/application_menu.rs` (test)

### A bar with nothing to scroll asks for one more frame, and then rests

A bar laid out before its list has no thumb in its first frame, because the list has not yet told it how far it can scroll. The bar asks for one more frame, and in it the bar appears; only then, with no thumb, does it rest without fading. Without that frame the bar would wait for its hiding timer, a second later. `test_bar_laid_out_before_its_list_is_drawn_once_it_is_known` (ui) fails if a merge drops the frame, and `where_a_random_run_moved_it` (suzuri_rules) fails with "switching views needed" if a merge drops the rest

Files: `crates/ui/src/components/scrollbar.rs` (`prepaint`, `has_nothing_to_fade`)

## vim

### A visual block in Vim goes on past a replaced block, whose lines are all on one row

A visual block in Vim goes on past a replaced block, whose lines are all on one row. `test_a_visual_block_scrolls_past_a_widget` (vim) hangs if a merge drops it

Files: `crates/vim/src/visual.rs` (`visual_block_motion`)

## workspace

### A discard covers only the words in the question

“Discard all” applies to the buffers in the question, at the versions shown. When its turn comes, a changed or unlisted note follows the usual close path. The last tab asks if needed. “Don't Save” leaves the tab open if more words arrived while the question was open. A command such as Vim's `:qa!` skips the question. “Close Without Saving” after a failed write still closes. A group of texts that can all be saved automatically on close needs no question.

`TextsThen` remembers the words by buffer and by file, so two tabs, or two windows at Quit, can share an answer. The window also checks for new edits after waiting for saves. `nothing_is_closed_unasked_and_nothing_asked_twice` and `refused_words_after_a_question_survive_discarding_the_note` guard these choices.

If the host disconnects before a guest can save, closing the window asks about the unsaved file. “Cancel” keeps the guest’s edits. “Close Without Saving” allows the window to close. See `test_host_disconnect` in `crates/collab/tests/integration/editor_tests.rs`.

Files: `crates/workspace/src/texts_then.rs`, `crates/workspace/src/pane.rs` (`close_items`, `save_item`), `crates/workspace/src/workspace.rs` (`save_all_internal`)

### A window closes without a question only if its unsaved words come back

Unsaved words belong to the note, not to the window. A window with a folder closes without a question: the folder brings the words back. Any other window does so only when the next start brings it back with the words on a page: when the program quits or it is the last window, it is the project the window shows, and `restore_on_startup` is `last_session`. Else it asks, as closing a tab does, after autosave has had its turn. A window also asks when another one has the same place in the database, as two windows of one note do. A write that has begun ends before anything is asked, and with autosave off no new page is written before a question about it. The start brings back every window of the last session that has unsaved text, also one of files only, which Zed leaves out, so that a crash leaves nothing where nobody looks, and whatever `restore_on_startup` says by then. A look for that text that fails opens the window. `of_a_window_that_holds_one_note` (suzuri_disk_changes) fails if a merge drops it

Files: `crates/workspace/src/workspace.rs` (`prepare_to_close`, `prepare_window_to_close`, `autosave_before_closing`, `save_all_internal`, `with_unsaved_windows`), `crates/workspace/src/persistence.rs` (`last_session_workspace_locations`), `crates/zed/src/main.rs` (`restorable_workspace_locations`)

### A note is written at the latest five seconds after its first unsaved letter

A note is written at the latest five seconds after its first unsaved letter, also while the typing goes on: autosave after a delay starts its wait anew with every key, so nothing was written until a pause, and a kill lost all of it. Only Markdown and `.study` files. `a_note_is_written_while_typing_goes_on` (suzuri_disk_changes) fails if a merge drops it

Files: `crates/workspace/src/item.rs` (`NOTE_UNSAVED_AT_MOST`, `is_note`, tagged)

### Quitting waits for no task of the main thread

While quitting, the main thread waits for what was registered for it and runs nothing else. Two tasks that write the windows down were its own, so every quit with a window open took all the time there is ("timed out waiting on app_will_quit"), and in that time what the window's sidebar was like was never written again (the Quit command had written it just before). They run beside it now, and dropping a writing still stops it, so that an older one never lands after a newer one. `test_quitting_writes_the_windows_down_in_time_and_last` fails if a merge drops either

Files: `crates/workspace/src/multi_workspace.rs` (`flush_serialization`), `workspace.rs` (`serialize_workspace_internal`)

## worktree

### A new file never empties one that is there

A new file never empties one that is there. Upstream looks for the name in its own list of files and then writes, so on a disk that ignores capitals `l05` emptied `L05.md`. `test_a_new_file_does_not_empty_one_that_is_there` fails if a merge drops it

Files: `crates/worktree/src/worktree.rs` (`LocalWorktree::create_entry`, tagged)

### A window with the note alone follows its file

Zed opens a handle on a lone file, and watches it, once at the start. Who saves a file by putting a new one in its place, as Suzuri and sync programs do, leaves both on the old one: a new name, a change or a deletion elsewhere was not seen any more, and what was typed went into no file. Now both are set anew whenever the file is looked at. A lone file that is deleted, or put in a bin of the system, goes from the list of files as one in a folder does, so that its page says so, and it is found again when it is there again. Plain Zed has the same fault when another program saves in this way. `rules/alone.rs` of `suzuri_disk_changes` fails if a merge drops it

Files: `crates/worktree/src/worktree.rs` (`run`, `report_root_moved_or_deleted`, `reload_entries_for_paths`, `is_in_bin`, tagged)

### A note renamed at the moment of its save stays the same note

A save puts another file, with another number, at the name of the note. If the note or its folder is renamed before the list of files has looked again, only the save knows that number. It tells the list as soon as the file is in place, and the list uses it when the old name goes. Number and time must both fit, so a file that another program put there is not taken for the note. An atomic save keeps the file and its folder open until the page can check what it saved. Between reports of a move, the page checks the note’s name in the moved folder before following a renamed file. If another file took its place or the written file disappeared, the page keeps its words unsaved. What the note had until then is looked for in the folder's new place, and is removed only as it was read last. If it cannot be found the save has failed. A page that has followed the note to its new name keeps that name when the save ends. The old name can go in one report and the new one come several reports later: the kept versions wait for it as long as the list remembers the old one (`save_after_a_rename_in_three_reports`). A note that is gone between two looks of the list at it is gone, and does not stay as it was. `save_while_the_list_hears_of_a_rename` holds both ends of this. `rename_at_save.rs` of `suzuri_disk_changes` fails if a merge drops it

Files: `crates/worktree/src/worktree.rs` (`PutInPlace`, `RemovedEntries::insert`, `RemovedEntries::ids`, `remembers`, `put_in_place`, `write_with`), `crates/suzuri_kept/src/store.rs` (`placed`), `crates/suzuri_kept/src/save.rs` (`run`, `look_at_old`, `PlacedNote`), `crates/project/src/suzuri_note.rs` (`save`, `is_written_file`), `crates/project/src/buffer_store.rs` (`save_local_buffer`), `crates/fs/src/fs.rs` (`FileHandle::current_path`)

### A page knows which file it read

A link can lead to another file while a note is open or while Suzuri is closed. Each read follows the link once and returns the file it read with the text. The page and its draft keep that name. Kept versions, questions and covers use it too. When a file moves, the project looks at its old and new folders so these follow the file even through a link.

Before saving, the page checks that its name still leads to that file. Only that file is written. If the link leads elsewhere or goes nowhere, the page offers Save As. When the link leads back, saving works again. A linked file that goes away and comes back is the page's file again, and autosave goes on; the page takes it back only while the link still leads to the file it read. The rows in `when_a_link_changes` of `suzuri_disk_changes` check this across a restart too. `a_folder_of_open_notes_moves_into_an_unread_linked_folder` in `project` checks that pages and their kept versions follow a folder dragged into a linked folder.

Files: `crates/language/src/buffer.rs` (`file_read`, `read_link_target`, `check_link`, `link_changed`, `load_bytes_with_link_target`, `reload_impl`), `crates/worktree/src/worktree.rs` (`read_link_target`, `LoadedFile`, `load_file`, root entry), `crates/project/src/buffer_store.rs` (opening, saving and following moves), `crates/project/src/suzuri_note.rs` (checking and saving), `crates/editor/src/items.rs` (`look_at_files`, `serialize`, `restore_draft`), `crates/editor/src/persistence.rs` (`file_read`), `crates/workspace/src/pane.rs` (`KeepsBoth`, `save_item`)

When a file is covered, `suzuri_voice_ui/src/gather.rs` checks the original links again after finding the covered files. It leaves out any linked note whose name or destination changed or disappeared. In `crates/fs/src/fs.rs`, `FakeFs::around_lookup` lets a test change a link just before or after a name resolves. `FakeFs::take_lookups` records which files the names reached. The linked cover tests in `suzuri_voice_ui` use them to check the text of a question while a link changes.

## zed

### The words of the Mac when it asks for the microphone, which name Suzuri and not Zed

The words of the Mac when it asks for the microphone, which name Suzuri and not Zed

Files: `crates/zed/resources/info/Permissions.plist` (`NSMicrophoneUsageDescription`)

### Preview button for `.typ`/`.tex`

Preview button for `.typ`/`.tex`

Files: `crates/zed/src/zed/quick_action_bar/preview.rs`

### Document menu (formatting, citations, export) and File → Export

Document menu (formatting, citations, export; see `fork/how-to.md`) and File → Export; new Suzuri items go in the fork-owned file, not `app_menus.rs`

Files: `crates/zed/src/zed/app_menus/document_menu.rs`, `crates/zed/src/zed/app_menus.rs` (the tagged hunks)

### Branding, CLI name, release infrastructure

Branding, CLI name, release infrastructure

Files: `crates/zed/Cargo.toml` (bundle metadata), `crates/zed/resources/app-icon-suzuri*`, `crates/zed/resources/windows/app-icon-suzuri.ico`, `assets/images/suzuri_logo.svg`, `crates/install_cli/src/install_cli_binary.rs`, `script/bundle-mac`, `script/bundle-windows.ps1`, `script/bundle-linux`, `.github/workflows/suzuri-release.yml`
