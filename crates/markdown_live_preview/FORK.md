# markdown_live_preview

Read the entry you need, not the whole file. It describes; the code decides.

## How it works: marks, hidden source, tables and their cells, blocks

The live preview is an **`Editor` addon** that drives existing editor primitives. Its state, what
is registered and the order of the steps are in `src/markdown_live_preview.rs`; each subject has a
file of its own beside it (see "Which file holds what"). A program file
takes a name from the file that has it, never through the root: it names that file at its head, or in
a path written out where the name is used. The root's block of `pub use` is for other crates and
for the tests. Beyond it the root imports only what its own code uses.

**Registration.** `init(cx)` calls `cx.observe_new(register_editor)`, so every `Editor`
gets a `LivePreviewAddon` if its buffer is markdown. Per-editor state (selected image,
open field, drag state, explicitly source-revealed block) lives on that addon and
is reached with `editor.addon_mut::<LivePreviewAddon>()`.

On a new reading, `recompute` calls `extract_markers` to turn the Markdown and Markdown-Inline
trees into a `MarkerSet` of `InlineMarker`s and `BlockMarker`s. It calls `apply_emphasis_highlights`,
`apply_heading_line_styles` and then `apply_decorations`, which writes four kinds of decoration.

1. **Concealments** — `editor.set_concealments(owner, ..)` hides syntax markers (`**`, `` ` ``,
   link targets, list bullets, heading prefixes). This is a *rendering-only* mechanism added
   by this fork in `fold_map.rs`, deliberately separate from real folds: user folds and other
   fold consumers must not see them. `test_concealments_invisible_to_fold_machinery` pins that.
2. **Text highlights** — all under `HighlightKey::MarkdownLivePreview(index)`, where the
   index is one of the constants `PLAIN` to `CODE` in `highlights.rs` (12 in `reading/page.rs`, 13 in
   `reading/book.rs`, 100 to 199, 200 to 1000 in `formulas.rs` and 1001 in `reading/light.rs` are
   taken as well). Each index is an independent namespace so one can be cleared without
   disturbing the others; that is a contract, not an implementation detail. A change of theme
   does not go through the cycle: `recolor_highlights` gives each index its colours, so a new
   one needs a line in `HighlightColors::paint`.
3. **Line styles** — `editor.style_lines` keeps headings in the main editor while refining
   their font scale, wrapping width, and line height. Search, Vim, selections, IME, and
   accessibility therefore remain native editor behavior.
4. **Replace blocks** — `editor.insert_blocks` with `BlockPlacement::Replace` for tables,
   images, rules, frontmatter, mermaid, and other non-text widgets.

**Reveal semantics.** Inline constructs and heading prefixes reveal their source when the
selection *touches* them; search-origin selections keep heading prefixes concealed. Most
blocks give way to their source when the selection reaches their lines. Formulas, PDF pages and
slider diagrams stay drawn, with the source beside them or in the open row. Tables, images, SVG
drawings and properties keep their widgets at either edge (`stays_drawn_when_selected`).
The `</>` button opens the source (`source_revealed`). So does a cursor inside a picture link.
The properties show their source while either end of a selection is inside them. Selecting the
opening delimiter in visible source keeps it visible, even after saving or undoing an edit.
A match or a restored selection shows even one selected dash. A drawn card still guards the
delimiter against deletion. A press beside a field keeps the card drawn. Selecting the entire
card marks its background with the editor's selection colour.
A selection made across a drawn block with the mouse or with shift and the arrows takes the whole
drawing. Vim selects in the source, and what it chose there stays exactly that when the drawing
returns, also in a macro, after `g v` or a search, and for `.` (`SourceForCommand::is_choice`). Only
`j` or `k` onto a drawing of more than one line, and a selection of lines, take all of it.

**Do not resize your own `BlockStyle::Flex` blocks from a render closure.** The editor
measures and resizes them during prepaint; doing it yourself fights the editor. This
invalidates the obvious-looking fix for image-sizing bugs.

## Moving the page

When a line must stay where it is, give the editor its text and window position.
Use `Editor::hold_measured` for a span that changes size. The closure sees the current
measurements and returns a target in visual rows. It cannot move the page. Only
`Editor::apply_hold` scrolls for a hold, after the blocks have reported their heights.
A scroll or another request replaces the hold. Its owner can release it. A body
that is out of sight still reports its old bounds. Ask `page::is_drawn` before using them.
`Editor::also_show` adds what has to be in sight as well, and the page goes back without it.
The hold does not have these, which scroll by themselves and stay there: `suzuri_stand/src/stand.rs`,
`suzuri_disk_changes/src/spread.rs`, `suzuri_lines` (`suzuri_lines.rs`, `paper.rs`), `open_row/keys.rs`
and `frames_page/block.rs`.

A picture pasted from the clipboard (`reading/place.rs`, `show_pasted_caret`, called from the Paste command in `markdown_live_preview.rs`) holds the caret line with the room below it that typing keeps. The reader sees the caret and, if it fits, the picture above it; a picture that gets its height later moves the page to them, until the reader scrolls or clicks elsewhere. A picture pasted while the caret is well above the foot of the window moves nothing. A picture dropped into the note takes no part in this; its drop path is unchanged. A picture pasted over marked words takes their place: the words are replaced, the file is saved before the note changes, and one Undo brings the words back (`editor::items::save_clipboard_image` saves the file first; `editor::items::paste_markdown` writes the link). Where the attachments folder cannot be made, or the note is on another computer, the regular paste saves the picture beside the note through the project after a wait, and its link takes the place of the words marked when Paste was pressed: later text and a newer mark stay, and one Undo takes back the picture alone when words were marked or the reader has moved on.

### Allowed movement between frames

| What moves | Why | Row |
| --- | --- | --- |
| `reading/behaviour.rs` and `reading/edge.rs` | Arrows glide and turning a page takes time. | `test_keys_scroll_the_page`, `test_a_key_that_goes_on_never_turns_back` |
| `suzuri_line/src/line.rs` | The Line opens, closes and leads to a result in steps. | `test_escape_gives_everything_back` |
| `reading/chosen_row.rs` | Follow the pointer and fade the mark beside a chosen row. The page stays put. | `test_the_line_comes_softly_or_at_once_with_less_motion` |
| `suzuri_line/src/reach/draw.rs` | The pieces come to the row while the space bar is held. | `test_a_held_space_shows_each_thing_beside_its_line` |
| `suzuri_evening` → `make_room` | Good Night chooses its paragraph after the Line closes. The words open the page under it (`room.rs`), as high as they are. The hold keeps line and room in sight, and the page goes back where it was if nothing is said. | `the_evening_takes_the_row_of_the_page_as_it_is_now`, `the_words_are_in_sight_when_the_note_opens` |

## Which file holds what

A folder in `src/` belongs to the file of the same name.

| File | What is in it |
| --- | --- |
| `markdown_live_preview.rs` | `LivePreviewAddon`, `attach_live_preview`, `recompute`, a press on a drawn block, `is_note_extension` |
| `extraction.rs`, `markers.rs` | Reads a note and says what is drawn, also whether it is Quarto's; the markers and their kinds that this produces |
| `quiet_letter.rs` | Letters after which the note is not read anew at once |
| `blocks.rs` | What a widget is made from (`BlockInputs`), which are drawn and when one is made anew: when one of those has changed (`apply_decorations`, `clear_decorations`); the rows and places of the selections |
| `column.rs`, `note_style.rs`, `highlights.rs`, `level_text.rs` | The column of a note; settings and fonts; colours and sizes of letters; text beside formulas on one baseline |
| `folds.rs`, `list_hang.rs`, `line_break.rs`, `spaces.rs`, `comments.rs` | What stands in place of marks; the wrapped rows of a list item; `<br>`; signs without a picture of their own; text hidden between `%%` |
| `deleting.rs`, `block_edge.rs` | What Backspace and Delete may not cut away beside something drawn; arrows, Backspace and Delete at the edge of a drawn block. For Backspace and Delete the selected cells of `cells.rs` come first, then `deleting.rs`, then `block_edge.rs` |
| `beside.rs`, `before_edit.rs`, `still_page.rs`, `held_space.rs` | A press beside a drawing; source back on the page while a command edits or copies; the page stays still as the cursor moves; Space held in a formula's source |
| `note_menu.rs`, `title_press.rs` | The right-click menu; a press on the title of a callout |
| `let_go.rs` | `on_page_click` waits for the same button on the same target within four pixels. Raw listeners use `is_a_click`. |
| `table_block.rs`, `tables.rs`, `table_scroll.rs`, `cell_text.rs` | A table as drawn, with what is dragged in it; the text of a table; its sideways scrolling; the text of a cell around its formulas |
| `keys.rs` | Who has the keys, and where the first letter makes room after a drawing |
| `cells.rs`, `table_arrows.rs`, `copied_cells.rs`, `cell_bars.rs` | Writing in a table and selecting in it, also changing its rows and columns; arrows at the edge of a cell; cells through the clipboard; bars `\|` in a cell |
| `field_source.rs`, `cell_steps.rs` | An open cell or property writes to the note, and leaving it; Undo and Redo in an open field |
| `property_card.rs` | The properties of a note: reading, drawing, changing |
| `formulas.rs`, `display_lines.rs`, `formula_ink.rs`, `formula_text.rs` | Formulas: set, kept, drawn as blocks, the room their lines take; which `$$` belong together; the colour a formula is painted in; words and formulas for a layer; public for the canvas |
| `math_rows.rs`, `heights.rs`, `equation_numbers.rs`, `number_check.rs` | The height of a row with formulas; how high formulas and widgets are before they are drawn; numbers of formulas; the line under numbers that disagree |
| `open_row.rs`, `aim.rs` | A formula edited where it is drawn; a press on a sign of a formula |
| `callout_text.rs`, `callout_block.rs`, `callout_title.rs`, `reading/callout.rs` | The text of a callout; the callout as drawn, the editors of its body; its title line; its box, colour and icon on a page being read |
| `markdown_block.rs` | Blocks drawn as plain Markdown, and the line across the page |
| `pictures.rs`, `line_pictures.rs`, `svg_block.rs`, `book_picture.rs` | Pictures: finding, drawing, sizing, moving; pictures in a line of text; a drawing written as `<svg>`; a formula book's formula kept as a picture |
| `pdf_page.rs`, `diagram_tab.rs`, `frames_page.rs` | Pages of PDF files; a Mermaid diagram in a tab of its own; diagrams with a slider (the width and other words of a line: `frames_page/wish.rs`) |
| `links.rs`, `missing_links.rs`, `note_files.rs` | Links and what they name; links that lead nowhere; the files a note names; public for the canvas |
| `embeds.rs`, `sections.rs`, `references.rs` | Notes inside a note; a note's own section inside it; quoted sources |
| `reading.rs` | Reading mode. `reading/place.rs` finds the line to keep and resolves the offsets inside a widget before scrolling |
| `frame_wait.rs` | How long a frame waits for text and formulas that are new on it |
| `awaited.rs` | What a page still waits for, asked by tests only |
| `page.rs`, `page_layer.rs`, `found_piece.rs` | What a note is made of and where it is on screen; how other crates draw over a note; a piece of a note drawn on another page; public for the canvas |
| `covered.rs` | What of a note is covered now. Every cover is laid here, and every reader asks here |
| `sheet.rs`, `other_views.rs` | The sheet over what is below the cursor; how views of a note share covers and pictures |
| `question_strip.rs`, `ask_again.rs` | The question kept at the top; a question asked again a week later |

## Where the next key goes

Read `keys::at(editor)` before deciding where to write. Only `keys::set` changes the answer.
`KeysAt::Note` gives the note its cursor. `Field` gives a cell or property its own cursor.
`Cells` names a rectangle and `Unit` a row or column. `Nowhere` keeps a letter from going
to a hidden cursor. A field can stay open with words it cannot write while the keys go elsewhere.

| What happened | Where the keys go |
|---|---|
| A motion, even at an edge, or a press in the text | The note. A late report of the cursor already seen by `set` changes nothing |
| Reading ends | The note |
| A field gets focus | The field |
| Enter in a cell or value, Escape in a field, or a command that retires it | Beside the table or card if the note can be edited. Otherwise nobody |
| Tab or Shift+Tab in a cell | The next or previous cell. Tab in the last one adds a row. Shift+Tab in the first stays there |
| Tab after a new property name | Its value, as with Enter |
| Tab in a property value or Shift+Tab in a property | The next or previous editable value, or nobody at the edge of the card |
| A field gives up focus without a new choice in the note | Beside the table or card, if writing is allowed |
| Cells are selected or pasted, or a grip is chosen | The rectangle, row or column |
| A row or column is added | Its first cell |
| A grip menu opens | Its row or column |
| A cell menu opens on a selection | The selection |
| A grip is dragged | The previous choice until a drop succeeds, then the moved row or column |
| A cell menu with no field or selection, a deleted row or column, Escape on a selection, or a second click on a selected grip | Beside the table, or nobody when writing is refused |
| Undo or Redo ends a table selection | The restored cursor if it moved, otherwise beside the table |
| A tick or fold from a formula, a removed field, or reading begins | Nobody |

**Edits and drawings.**

- On an edit, `cells::text_changed` ends a selection of cells, a row or a column if its edit count
  is out of date. A step at this view's cursor gives it the keys, including Undo and Redo. An
  outside edit under a selection leaves the keys with nobody. Clearing cells records the new
  count to keep them selected. Pasting cells selects the rectangle just written.
- Moving the note's cursor ends the selection and gives the cursor the keys. It can start a drawing
  with the previous marks while the parser is still reading the note.
- At the end of `apply_decorations`, only `cells::page_drawn` checks the drawn blocks to decide
  where keys go. It returns them to the cursor if the selected table now shows as source and both
  the marks and the selection belong to the current text. With no marks (preview off or a diff
  hunk open) it clears the selection and returns the keys too. A gap while blocks are being
  replaced changes nothing.

**Commands.** Register edits with `register_editing_action` in the editor’s `element.rs`.
`Editor::refuses_command` checks before preparing and running an edit. A focused field
gets first use. For early listeners use `keys::own_command` as Paste does in
`markdown_live_preview.rs`. It tries the table, checks the gate, then tries the cursor.
`keys::refuses_command` requires the note to own the keys and no field to have focus.
At the end of a drawing with no free line, only Paste and Newline can make room.
`Addon::typed_text` handles letters, including typing over cells.

Eight commands have their own destination and pass the gate. They are `Undo`, `Redo`,
`RestoreFile`, `ApplyAllDiffHunks`, `Format`, `OrganizeImports`, `ConfirmCodeAction`
and `ConfirmRename`. Completions use the cursor. Vim’s `Vim::action` bypasses the gate.

## Leaving a table cell or a property

Follow `start_cell_edit` or `start_property_edit`. Call `field_source::begin`, keep the
span and original words in `FieldSource`, then use `field_source::watch` and
`cell_steps::register`. Only `field_source::leave` removes the field. See `Exit` for
Move, Command, Submit, Cancel and Removed. Use `retire` to return focus to the note.
Stop on `None`. A refused edit stays open and retries when the lock or cover lifts.
If someone else edited the same place, the field keeps your words to copy or discard.

`field_source/unwritten.rs` keeps the latest unwritten words on refusal, after a second
at rest, every five seconds while typing and on close. A removed row brings a notice
now, a closed tab at next start. A manual save starts a new visit. Escape restores its
initial words as one undo step. Autosave leaves it open. `cell_steps` checks which view
owns an undo step. Only words still waiting to reach the note use local Undo.

**Controls.** Follow the row menu in `note_menu.rs`. Recheck the target at confirmation.
Use `cell_steps::change_note` with `Asks::Control`, the current snapshot and
`Change::replace` for one undo step. A lock, exam or paper cover prevents writing.
Reading allows only ticks. Success lifts only the writer’s sheet. Then choose the keys.

Pictures and table grips give `keys::drag` the same edit for Enter and mouse release.
A changed picture line or stale table cancels the drop. When the preview ends, even
off screen, `keys::end_drag` clears the trial. Escape also cancels a cell press before
release, even in the first cell. Both restore a cursor only in unchanged text. After
an edit the cursor goes to the end of the note without selecting anything.
Test in `suzuri_rules/src/tests/every_key/{controls,escape,commands}.rs`.

## Whose question it is ("Ask me later")

A question and the unsaved words about the same line are one row of `suzuri_asked_lines`. The row
belongs to the home of its note, which `KeptVersions::home_of` tells, and not to a path. While it
is not clear whose note a page shows, nothing is asked and no earlier words are offered.

Whose a row is gets decided in one place, `asked_lines`. A row without a home was written by an
older version, or while the record of the names could not be read. The note that has its path as
name gives it its home if no other note began under that name. Otherwise the line decides: the note
that began under that name comes before the one that is there now, unless that one has more of the
line. A note elsewhere with a line that is only alike shows the question and does not keep it. If no
note has the line, the row stays in the database, and nobody is asked it.

The box writes its words 0.4 seconds after the last key, every 2 seconds while typing goes on, and
when it closes. Enter closes it only once the question is saved. Escape takes back only the words
of its own window. Test in `suzuri_rules/src/tests/every_key/asked_later.rs`.

## Tests

`crates/markdown_live_preview/src/tests.rs` uses `EditorTestContext` with `cx.set_state`
markers (`ˇ` for the cursor) and `cx.executor().run_until_parked()`. `markdown_test_context`
registers both the `Markdown` and hidden `Markdown-Inline` languages — live preview needs
both trees, so a test that registers only one silently sees no inline markers.

The `--- Contract tests ---` section in that file is load-bearing: those tests
pin behavior this crate *borrows* from `editor` and `gpui`, so an upstream merge that changes
those semantics fails loudly instead of silently degrading live preview. Put a new one
directly under that heading, and only when Zed could change the behaviour without an error of the
compiler and the test of one of our own rules would not notice.

## Live preview

Live preview (the feature)

Files: `crates/markdown_live_preview/`

## `<br>` in a note begins a new line, also in a list item or a box

`<br>` in a note begins a new line, also in a list item or a box; the mark shows only on the line being edited, where its `>` ends the row (`FoldPlaceholder::breaks_line`, wrapped part by part)

Files: `crates/markdown_live_preview/src/line_break.rs`, `crates/editor/src/broken_lines.rs`, `wrap_map.rs`, `fold_map.rs`

## Diagrams with a slider in a note

Diagrams with a slider in a note: a page that holds one finished SVG for each setting (`<script id="frames">`) is read, never run, and drawn as shapes, without a texture; the slider below it can play, at five speeds (`diagram_speed`, or `0.5x` in the line), and by itself where the line says `autoplay`. Named by an iframe, an embed or the picture beside it; an export gets the start setting as a picture

Files: `crates/markdown_live_preview/src/frames_page.rs` and `frames_page/` (reading, drawing, the block, the slider, playing, the words in a line), `crates/markdown_live_preview/src/markers.rs`, `extraction.rs` and `blocks.rs` (`BlockRenderKind::SliderPage`), `crates/markdown_export/src/preprocess/embeds.rs` (`place_drawing`)

## On a page the keys go on by whole screens, the same ones in both directions

On a page the keys go on by whole screens, the same ones in both directions, and while the page moves its right edge shows the chapters and what is in the window. Let go near a chapter the page comes to it, for which the Wayland client tells when the fingers leave the touchpad; a wheel never settles. What of the window belongs to another screen is covered, and a cursor that is put there uncovers it. What lies on the foot, like a question in a narrow window, covers and moves nothing (`test_a_question_at_the_foot_of_a_turned_page_moves_nothing`). `test_the_same_screens_forward_and_back`, `test_a_page_that_is_let_go_settles` and `test_the_edge_is_there_while_the_page_moves` fail if a merge drops it, but none sees the Wayland part

Files: `crates/markdown_live_preview/src/reading/` (`screens.rs`: where the note is cut; `journey.rs`: the page on its way, and the covers; `edge.rs`, `names.rs`: what is drawn, and the mouse; `settling.rs`: the rule), `crates/editor/src/display_map/row_layout.rs` (`RowsId`), `crates/gpui_linux/src/linux/wayland/client.rs` (`scroll_has_ended`)

## Derivations set like a page of a book, in reading view only

Derivations set like a page of a book, in reading view only: the equals signs of all steps under each other, the reason beside its formula in quieter ink, a formula that is too wide cut at its signs, a boxed result larger and without its box. What counts as a step is written at the top of `book.rs`. A reason written over several lines stands in on each of them (`test_no_line_of_a_reason_is_under_its_formula`). If an inline formula is too wide for the side column, the reason stays above the step (`test_a_wide_formula_in_a_reason_stays_in_the_column`). The mark of a kept answer does not count there (`test_a_kept_answer_leaves_the_page_set_as_it_was`). `markdown_live_preview.reading.set_like_a_book` turns it off. A numbered formula keeps its number at the edge of the column in every form, a cut one beside its last row (`test_a_number_is_at_the_edge_whatever_the_form_is`). What the page draws is then not what the note says, so `FormulaOnPage` has both (`source`, `written`) and `redrawn` leads from a place of the note to those drawn; a cut formula has no `rows`, for it is one row of the note (`test_a_cut_formula_is_one_row_of_the_note`). The study finds its signs through it (`places_in` in `look/cut.rs`; `names_are_those_of_the_note_where_the_page_cuts_a_row`). The reason stays text of the editor and the formula its block, so a merge must keep two things in the shared editor. Lines stand in without a space being written (`set_line_indents`, `test_a_line_stands_in_and_stays_as_it_is_written`), also when one of them is at the top of a page (`text_at_top`). And a page lays out a few rows below the window (`rows_below` in `element.rs`), or a formula is missing as long as only the first line of its reason is in view (`test_a_formula_is_drawn_when_its_reason_begins_at_the_bottom`)

Files: `crates/markdown_live_preview/src/reading/book.rs`, `reading/place.rs` (`hold_page`), `heights.rs`, `crates/math_render/src/relations.rs`, `crates/editor/src/line_indents.rs`, `crates/editor/src/element.rs`, `crates/editor/src/scroll.rs`, `crates/editor/src/display_map/inlay_map.rs`, `crates/settings_content/`, `assets/settings/default.json`

## Reading mode

Reading mode (Ctrl+E, Cmd+E on the Mac): the notes of a window as finished pages, without source or cursor, and without gutter, toolbar and status bar around them. The page has measures of its own (Obsidian's), a column in the middle, the room of its parts instead of blank lines, and boxes for callouts. The text stays where it is on the screen when switching, but for what the cursor needs to be in view when writing goes on, the keys scroll (one that goes on never turns a page back, also where a sheet or a cover ends it: `test_a_key_that_goes_on_never_turns_back`), a click opens a link, and only the tick of a task can be changed. `test_every_note_of_the_window_follows`, `test_the_place_stays_when_switching` and `test_parts_stand_as_far_apart_as_they_should` fail if a merge drops it, and `test_a_page_is_read_not_written` and `test_a_page_is_in_the_middle_and_can_be_clicked` if one drops the editor's part. The tests in `tests/reading_slider.rs` hold it together with the diagrams: whatever gives the note the keys goes through `take_keys`, or a diagram takes them back. What lies under a pinned question counts as not seen: `test_nothing_is_missed_under_a_pinned_question` fails if a merge drops it. No cursor shows where a list of results has led, so that text is marked until the next key or click, and a callout around it is unfolded: `test_a_result_is_marked_until_the_next_key_or_click`, `test_a_result_in_a_callout_is_brought_into_view` and, in search, `test_a_page_is_told_what_was_found` fail if a merge drops it. A window that was reading reads again after a start, written down for each workspace in a table whose rows go with the workspace (`test_a_window_reads_again_after_a_start` and its neighbours in `tests/reading.rs` fail if a merge drops it)

Files: `crates/markdown_live_preview/src/reading.rs` and `reading/` (state; `behaviour.rs`, `place.rs`, `links.rs`, `search.rs`: what it does; `measures.rs`; `page.rs`: `Look`, which everything drawn asks for its font, sizes and colours, and `Plan`, the room and the indentation; `marks.rs`, `callout.rs`, `table.rs`, `kept.rs`: which windows read, over a restart), `crates/markdown_live_preview/src/markdown_live_preview.rs` (the field `reading`, and what is registered), `crates/editor/src/page.rs` (what an editor that is a page leaves out; `is_page` in the crates below asks it; `show_result`, called by `open_buffers_in_workspace` and `crates/search/src/text_finder/delegate.rs`) and `page_column.rs`, `crates/editor/src/element.rs` (`page_margin`, `text_origin`), `crates/editor/src/display_map/wrap_map.rs` (`is_indentation`), `crates/editor/src/editor.rs` (`hide_local_cursors`), `crates/workspace/src/` (`item.rs`, `pane.rs`, `toolbar.rs`, `workspace.rs`), `crates/title_bar/src/application_menu.rs` and `crates/zed/src/zed/app_menus/document_menu.rs` (the tick in the menu), `crates/settings_content/src/settings_content.rs`, `assets/settings/default.json`, `assets/keymaps/default-*.json`

## The column of a note, while writing and reading

A note is written in the column it is read in, and pictures, diagrams, formulas and tables stand in its middle, in both modes. `markdown_live_preview.column` turns the column off for writing. Anything shown in the gutter, line numbers for example, does so as well, and other files never have one. The menu of the mouse and the box for a question count from the text of the column. The rows of a column are wrapped to fit it, so the width the page can be scrolled sideways is at most the column: a paragraph of formulas that was never on the screen is measured much wider (a formula has its width only once it was drawn), and typing in the note slid the page by one sign. `test_a_note_is_written_where_it_is_read`, `test_figures_formulas_and_tables_stand_in_the_middle`, `test_the_centred_layout_adds_nothing_to_a_column` and `test_typing_never_moves_the_column_sideways` fail if a merge drops it

Files: `crates/markdown_live_preview/src/column.rs` (who has a column; `TextRoom`, which every block asks where the text beside it begins and ends), `crates/markdown_live_preview/src/reading/measures.rs` (`column`), `crates/editor/src/page_column.rs` (`page_column`, `shows_gutter`), `crates/editor/src/mouse_context_menu.rs` and `element.rs` (`text_left`, and the tagged limit of the scroll range), `crates/workspace/src/item.rs` and `workspace.rs` (`is_in_column`), `crates/markdown/src/markdown.rs` and `mermaid.rs` (`centered_diagrams`), `crates/settings_content/src/settings_content.rs`, `assets/settings/default.json`

## What the exam asks live preview

What the exam asks live preview: to keep a part of a note off the page, also inside a callout, while the text and what is saved stay as they are, and how the question strip reads a note. `test_a_layer_can_keep_a_part_of_the_note_off_the_page` fails if a merge drops it. The exam has the clicks of the page, and hands the one on the title of a box back to the note (`toggle_callout_at`), so that given values can be read there; `a_box_opens_at_its_title_in_an_exam` (suzuri_clock) fails if a merge drops it. The reader's own sheet that an exam or the covers of a paper lift is put aside, stays remembered with the note and is laid again when they end (`put_sheet_aside`, `lay_sheet_again` in `sheet.rs`); `test_a_note_left_during_an_exam_keeps_the_readers_sheet` (suzuri_clock) fails if a merge drops it

Files: `crates/markdown_live_preview/src/covered.rs` (`lay_cover`), `page_layer.rs` (`OffPage`), `page.rs` (`toggle_callout_at`), `markdown_live_preview.rs` (`question_text`), `blocks.rs` (`apply_decorations`) and `highlights.rs` (`apply_heading_line_styles`), which both ask `OffPage`, `reading/page.rs` (`Plan::new`), `sheet.rs` (`show_and_cover_below`), `ask_again.rs` (`LineMark`), `reading.rs` (`read`)

## One place says what is covered

Whoever shows or sends words of a note asks `covered.rs`, and has no rule of its own. What draws beside one view asks what that view does not show (`covered_in_view`). What has no view, such as the line, the voice mode and a question to an agent, asks what any view covers (`covered_in_any_view`): a sheet lies on one view only, but it counts here. Where another window has other words in it, nobody can say which lines its covers mean, so all of the note counts as covered. `covered_files` names the notes that answer nothing until the cover is gone. The name of a note is no secret: the line finds a covered note by it and opens the note with its cover on. Good Night covers a window and no note; who sends the whole page asks for it besides (`note_is_dark`, `is_note_partly_off_page`). A new reader gets a row in `what_is_covered_shows_nowhere` (suzuri_rules)

Files: `crates/markdown_live_preview/src/covered.rs` (`covered_in_view`, `covered_in_any_view`, `covered_files`, `note_is_dark`, `is_note_partly_off_page`), `crates/suzuri_line/src/reader.rs` (`covered`, `course_now`), `line.rs` (`here_covered`, `hidden_in_view`), `crates/suzuri_voice_ui/src/covers.rs`, `crates/suzuri_asked/src/asked.rs` (`covered`), `chat.rs` (`project_is_covered`)

## Zed's own search and outline keep to what shows

While something is covered in a view, its search finds and replaces only what shows, and says so: "Only what shows is searched." The outline panel and the path over the page name no covered heading. The search, the panel and the path look again when a cover is laid or lifted, and what they had before is left alone. `what_is_covered_shows_nowhere` (suzuri_rules) and `test_a_match_from_before_the_cover_is_left_alone` fail if a merge drops it

Files: `crates/editor/src/items.rs` (`find_matches`, `replace`, `replace_all`, `activate_match`, `select_matches`), `editor.rs` (`breadcrumbs_inner`), `document_symbols.rs` (`buffer_outline_items`), `selection.rs` (`set_covered`), `selections_collection.rs` (`is_covered`), `crates/search/src/buffer_search.rs` (`covered_line`), `crates/outline_panel/src/outline_panel.rs` (the tagged lines at `MatchesInvalidated`)

## The search in all files leaves covered notes out

The search in all files gives out no note that is partly covered in any view, nor the list of names beside it: not on the page of results, not in the pop-up and not to an agent. So "Replace all" does not reach it either. The page and the pop-up say how many covered notes the project has, but neither which ones nor whether they have the word; the number is right at once when a cover comes or goes. An agent hears it with what was found too, and gets nothing of a note that is covered while it searches. In a list that was open before, the note is folded, and nothing is copied or replaced in it. A pop-up that was open before drops its lines and searches again. The card of a canvas says that the note is covered. `what_is_covered_shows_nowhere` (suzuri_rules), `test_the_bar_hears_of_a_cover` (search) and `test_grep_leaves_out_a_note_that_is_covered_meanwhile` (agent) fail if a merge drops it

Files: `crates/markdown_live_preview/src/covered.rs` (`text_is_covered`), `other_views.rs` (`cover_excerpts`), `crates/project/src/project_search.rs` (`LeftOut`), `crates/search/src/project_search.rs` (`left_out_line`), `crates/search/src/text_finder/delegate.rs` (`render_footer`), `crates/agent/src/tools/grep_tool.rs`, `crates/json_canvas/src/json_canvas.rs`

## The helper for links quotes nothing while a note is covered

The helper for links reads the files itself and does not say which notes its words are from. So while any note of the project is partly covered, its suggestions and the lists of symbols, also that of the chat, keep only the names of notes, without the text beside them, and a link says nothing under the mouse. The list of the words of a note (Ctrl+Shift+Space) stays shut in a covered one. Known gaps: such a list that is already open when a cover is laid keeps its words until it closes; only the pop-up search lets go at once. And the hints that stand inside the text, which are off until somebody switches them on (Ctrl+:), quote a linked block in full. `what_is_covered_shows_nowhere` (suzuri_rules, "Suggested", "Hovered", "Symbols", "OwnWordsLaid") and `test_context_completion_provider_mentions` (agent_ui) fail if a merge drops it

Files: `crates/citations/src/bibliography.rs` (`is_a_note_covered`, `is_a_name`), `crates/project/src/project.rs` (`symbols`), `crates/editor/src/completions.rs` (`load_word_completions`)

## An older version of a covered note is covered too

While anything of a note is covered, an older version that is open beside it shows none of its words, only "Part of this note is covered." The passages of the two can not be matched for certain, so the whole is covered, as in an embed and in the preview. It comes back when the sheet is lifted or the exam ends. It follows the note through a new name, and the search in all files leaves it out with the note. `what_is_covered_shows_nowhere` (suzuri_rules, "Older", "OlderRenamed", "OlderLaid", "FoundInOlder") fails if a merge drops it

Files: `crates/markdown_live_preview/src/covered.rs` (`remember_older_version`, `older_version_of`, `note_of`), `other_views.rs` (`follow`), `page_layer.rs` (`draw_covered_version`), `markdown_live_preview.rs` (`show_older_version`), `crates/suzuri_disk_changes/src/kept.rs` (`show_to_be_read`)

## Text from elsewhere uncovers nothing

Text from elsewhere uncovers nothing: when a file is read again, or another version is joined into the page, the reader's sheet stays at the same line (also one that is aside or remembered), and the covers of a paper and of an exam stay; where the text around a boundary was rewritten more is covered, not less. What the reader changes lifts the sheet as before. A text that is empty leaves the sheet as it was laid and remembered, all covered until text is there again (`test_a_note_emptied_for_a_moment_keeps_the_sheet`). The cursor is put back before the edit is heard of, and is no jump of the reader's until the sheet has been carried over (`is_behind`, `test_a_sheet_stays_when_the_note_is_emptied_and_written_again`). A reload is told by the buffer being as saved, a joining has to say so (`came_from_elsewhere`), which new code that writes other text into an open note does too. An exam finds its question again by what it asks itself, without its number and without what is given above it, and keeps all of the note covered while the questions cannot be told apart (`test_a_list_keeps_the_question_that_is_asked`, suzuri_clock). The stand is put away by any change. `test_text_from_elsewhere_leaves_the_sheet` and `a_sheet_stays_over_what_it_covers` fail if a merge drops it

Files: `crates/markdown_live_preview/src/sheet.rs` (`is_text_from_elsewhere`, `boundary_in`), `crates/suzuri_disk_changes/src/put_together.rs` (`put_on_page`), `crates/suzuri_paper/src/cover.rs` (`cover_anew`), `crates/suzuri_clock/src/exam.rs`

## What the voice mode asks live preview

What the voice mode asks live preview: which paragraph, formula, row of a derivation or picture is where on the page (`page.rs`), where the sheet begins, which file a link leads to, and room for another crate to draw over a note (`page_layer.rs`). The last tool opened has the foot of the page and hears Escape first. A question asked again and a notice about two versions wait their turn. A name or an offer goes away. A draft comes back with its words and a talk resumes only when it can be seen. The table in `only_one_thing_at_the_foot_and_one_escape` checks both orders of each pair. The voice tests also check the microphone while the window loses and regains focus.

Files: `crates/markdown_live_preview/src/page.rs`, `page_layer.rs`, `formula_text.rs`, `sheet.rs` (`covered_from`), `note_files.rs` (`find_linked_file`), `question_strip.rs` (hands its strip to the layer), `markdown_live_preview.rs` (exports, fields of the addon), `formulas.rs`, `pictures.rs`, `pdf_page.rs`, `frames_page/block.rs`, `open_row/picture.rs` (`page::placed_ink` around drawn blocks), `table_block.rs` (`page::placed_ink_within`)

## The open row: a formula on lines of its own is edited where it is drawn

The open row: a formula on lines of its own is edited where it is drawn. The row with the cursor stays drawn, with its source in small letters under it and one cursor through both; every key is an ordinary edit of the note. Up and Down go from row to row, Tab and Shift+Tab to the end of the next row or the one before (and out of the formula at its ends; they write nothing), Enter offers a next row, Esc closes. Enter asks `math_render::next_open_row` about the formula as written. It leaves the note alone inside a command or group, where the formula no longer reads as rows (including a matrix or `cases`), or if the result would not draw. It reuses a final row break in a derivation and carries a bracketed expression whole. A row that Enter made and nobody wrote in is taken out again, but only when what Enter wrote stands there to the letter, so that no text of a person or of another program goes with it. What cannot be mapped for certain (matrices, `cases`, macros with arguments, `split`, `\tag`, nested environments, several cursors, Vim and Helix) opens as source, as before. `markdown_live_preview.open_row` turns it off. A closing sign that the row writes itself, the `{}{}` behind `\frac` and the `\right)` behind `\left(`, does not stand there twice when the person types it too, as long as the formula stays open: theirs takes its place. Backspace after `\left(` takes the `\right)` with it only when the row supplied it. A typed `}` or `\right…` steps over the very same one of another's only where the row has nothing left open without it, so that a missing closing sign is always written; before a sign that begins with a `\`, such as `\right\}`, nothing of another's gives way, because it is not known at its first key (`standing_closer`). The editor steps over only the brackets it closed itself and knows them by the selection they were typed with, so the row moves that selection and never makes a new one. A row stays open while it is written, also where it does not read as one for a moment: with a brace that is still open, or with a `\` typed in front of a command, which reads as a row break until the next sign. Enter leaves the two backslashes together. The cursor and the relation must both lie outside groups and paired brackets for Enter to carry a row. An unmatched bracket, an environment the row cannot open, a comment or a quoted row on several lines gets an ordinary newline. In source and in an open row, Enter steps past closing signs the editor or row supplied at the very end. Undo returns to the cursor before them. A derivation put alone into a formula of one row closes the row.

A half-open interval such as `[0, 1)` or `]0, 1[` keeps the signs typed in the formula, even before the closing `$`, `$$`, `\)` or `\]` is typed. Only a closing sign put there by the editor may give way. The same holds for Backspace between braces. A drawing below the source leaves Backspace and Undo to the editor. A dead key such as `^` keeps the same cursor through composition, so the editor still knows which signs it supplied.

Files: `crates/markdown_live_preview/src/open_row/keys.rs` (`interval_end`, `written_pair`), `before_edit.rs` (`in_formula`), `block_edge.rs` (`delete_adjacent_to_block`), `crates/editor/src/input.rs` and `crates/editor/src/selections_collection.rs` (`select_input_ranges`). The table is `brackets_typed_in_full_stand_once_in_every_view`.

To the editor a drawn block is one place, at its top, so the hook `Addon::cursor_in_block` says where the cursor in it is: scrolling, the window of an input method and the list of completions follow it, and the list goes below the row as long as a short one has room. A merge must keep the hook and its three uses, or the page no longer follows the cursor through a long derivation and the list covers the formula; and `open_row::refresh` has to run before a pass places the blocks. The tests in `tests/open_row.rs` fail if a merge drops any of it, above all `test_only_what_enter_wrote_is_taken_back`, `test_the_text_is_that_of_an_ordinary_editor`, `test_the_page_follows_the_cursor_through_a_long_derivation` and `test_completions_are_shown_below_the_open_row`. Pictures of it: the example `open_row` of `markdown_live_preview`, with a folder to put them in

Files: `crates/markdown_live_preview/src/open_row.rs` and `open_row/` (`keys.rs`, `picture.rs`), `crates/markdown_live_preview/examples/open_row.rs`, `crates/math_render/src/open_row.rs` (a row drawn by itself, and the place of the cursor at each sign); the hook in `crates/editor/src/editor.rs`, used in `scroll/autoscroll.rs`, `input.rs` and `element.rs` (`layout_cursor_popovers`)

## Which row a key acts on (`row_meant`)

The row that is meant: in the reading view a click chooses a row (a row of a formula, or a paragraph with one in it), and without a choice it is the row the pointer has come to since the last key. Space, Tab, `?`, F7, F9 and *cover* mean that row, and a thin line at its left shows it. Whatever acts on a row asks `row_meant` first and does not pick one by height itself; its answer is final, also when nothing is known of that row, and only without one a feature goes by its own rule. A layer tells with `PageLayer::row_line` whether the line is held or hidden while it is open. `crates/markdown_live_preview/src/tests/chosen_row.rs` and `crates/suzuri_study/src/tests/row.rs` fail if a merge drops it

Files: `crates/markdown_live_preview/src/reading/chosen_row.rs` (owner), `crates/suzuri_study/src/look/row.rs`
