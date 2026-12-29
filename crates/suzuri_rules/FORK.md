# suzuri_rules

An agent with a fault begins here. A fault is a broken rule: find the rule, widen its test until it
is red, then mend its home. A second mend of the same rule means that it needs one home first.

## The rule tests and the everyday notes

The crate has tests only, each with the whole app put together: `script/suzuri-check tests --crate suzuri_rules`.
`src/tests/desk.rs` opens a note in a window, each window with a new database and a new store of
kept versions, never those of the app; `src/tests/every_key.rs` and `every_key/` press the keys. Its tests may
name any crate, so `suzuri_disk_changes` needs no study tool for its own.

What takes a new start, a crash or a quit is tried with the program of
`sdc/tests/rules/program.rs` instead: each start is a new program with only the disk and the
database of the one before.

`notes/everyday/` has eight made-up notes to try each version with: a long one with many formulas,
tables, properties in every form, pictures with a drawing and an embed, callouts and quotes in one
another, Windows line ends, one very long line, an empty one.

`src/tests/any_note.rs` takes forty random steps on each of them and on notes made of awkward pieces
(`any_note/notes.rs`). After each step it asks that the app is alive, that the frame a person sees
first and two after it show the page at one place, that the file says what the page says after five
seconds without a question, and that a letter typed in plain text stands where the cursor is; a run
that only types and moves must undo to the beginning. A find is shortened to the fewest steps and
lines that show it. `any_note/known.rs` holds what is found and not mended, each with the piece of the
note, the kind of step and the widgets or the move that its find shows: a mend takes its entry out, or
the test fails. A move of the page becomes a row of `page_stays/once.rs`, mended or not. A push takes
one seed for each note and one more, and lets no move of the page through. A night takes 300 (`ANY_NOTE_RUNS`, `ANY_NOTE_SEED`) and goes on past a move that is held
there, so that what comes after it is tried too.
It is not compiled on a Mac, whose keys are others.

`src/tests/page_stays.rs` is the table of the page: the everyday notes with what happens to a note, and
each way in which the page once moved. After each step it asks that the text one looks at stood in one
place in every frame until the page came to rest, five seconds later at the latest; that what is around
it is where it was before the step; and that a page at rest is laid out once for a frame. The page may
scroll only for a cursor whose line is not whole in sight, and only as far as shows that line: the table
works out how far that is, and what goes beyond it is a move. `STILL_MOVES`
holds what still moves and why, and a row that stays leaves it, or the test fails. Each step prints a
line of what its frames took (`editor::page_counts`, built only for tests): layouts, widgets that got
another height during one, widgets that were not yet as high in the first frame as in the last, late
moves, frames asked for, and what the first frame still waited for (`markdown_live_preview::awaited`;
a picture that is no drawing is not told, as GPUI does not say it). A widget is measured in pixels, as
drawn: one that grows within a row pushes the text below it too. Each move is printed as well, with
the widgets that changed when it happened. The rows with `parses_late` have the note and the boxes
parsed only after the first frame. `PAGE_TIMES=1` has `what_a_frame_takes` print
how long a frame of the long note takes. A window that becomes narrower is seen only from the frame
after GPUI's own drawing on.

In the four tables below, `mlp/` is `crates/markdown_live_preview/src/`, `rules/` is
`crates/suzuri_rules/src/tests/` and `sdc/` is `crates/suzuri_disk_changes/src/`. "None yet" under
Home means that no one place decides the rule today. Under Test it means that no test goes through
the rule; "in part" names tests that try some of it.

## Rules 1 to 7: typing, keys and saving

| No. | Rule | Home | Test |
| --- | --- | --- | --- |
| 1 | What I type is in the note at once, and in the file however I leave | `mlp/field_source.rs` | in `rules/every_key/field_table.rs`: `the_words_of_a_field_are_never_lost_in_a_cell`, `the_words_of_a_field_are_never_lost_in_an_empty_cell`, `the_words_of_a_field_are_never_lost_in_a_property_value`, `the_words_of_a_field_are_never_lost_in_a_new_property_name`, `the_words_of_a_field_are_never_lost_in_an_untouched_cell`, `the_words_of_a_field_are_never_lost_in_an_untouched_property`, `the_words_of_a_field_are_never_lost_in_what_was_just_added`, the `refused_words_` cases in `rules/every_key/field_table/refused.rs`, `saving_an_open_field_before_leaving_the_note` in `rules/every_key/fields.rs`; `what_is_taken_back_during_a_save_stays_taken_back` and `a_save_that_stops_halfway_leaves_the_page_whole` in `rules/every_key/taken_back.rs` |
| 2 | A key acts where I see the cursor, or it changes nothing | `mlp/keys.rs`, `mlp/folds.rs` (`open_at_cursors`), `Editor::refuses_command` | `one_letter_after_an_arrival_takes_nothing_away` and `a_key_deletes_no_closed_part` in `rules/every_key/arrivals.rs`, `each_key_acts_in_sight_or_not_at_all` in `rules/every_key/keys.rs` and `rules/every_key/key_changes.rs`, `the_note_has_its_keys_again`, `every_command_acts_in_sight_or_not_at_all` in `rules/every_key/commands.rs` |
| 3 | Undo takes back my last step and only that. Typing without a pause is one step, in a field as in the note. | `mlp/cell_steps.rs` | `undo_takes_back_my_last_step_and_only_that`, `redo_reaches_the_last_letter_after_undo_left_the_field`, `autosave_keeps_the_same_undo_steps_as_plain_typing`, `what_is_taken_back_during_a_save_stays_taken_back` |
| 4 | A command or paste changes exactly what is selected | `mlp/keys.rs`, `mlp/before_edit.rs`, `mlp/cells.rs`, `mlp/copied_cells.rs` | `a_selection_changes_only_itself`, `pasting_at_the_edge` and `an_edit_from_elsewhere_between_copy_and_paste` in `mlp/tests/selected.rs`, `no_selection_harms_a_note` for emphasis |
| 5 | A click or edit in a box, quote or embed changes the right place; an embed never its host | for controls, `change_note` in `mlp/cell_steps.rs` | `every_control_changes_the_note_or_says_why` in `rules/every_key/controls.rs` and the tests of boxes and embeds in `mlp/tests` |
| 6 | No version of a note disappears | `crates/suzuri_kept` (`join.rs`, `save.rs`, `store.rs`) | `a_change_elsewhere_is_joined_or_asked` in `sdc/tests/rules/versions.rs`, begun; `two_real_pages_lose_nothing`; `another_programs_words_during_a_save_are_not_lost`, `a_note_whose_save_fails_keeps_what_it_has` |
| 7 | A note is written within five seconds and on leaving, whatever its ending | `crates/workspace/src/item.rs` with `suzuri_kept::is_note` | `what_is_typed_is_in_the_file` in `sdc/tests/rules/written.rs`, begun; also `a_note_is_written_while_typing_goes_on` |

## Rules 8 to 12: closing, restarting and files

| No. | Rule | Home | Test |
| --- | --- | --- | --- |
| 8 | I am asked before something is lost, and never otherwise | closing in `crates/workspace`, with `src/texts_then.rs` | `nothing_is_closed_unasked_and_nothing_asked_twice` in `sdc/tests/rules/closing.rs`, `refused_words_after_a_question_survive_discarding_the_note`, `a_restart_loses_nothing` in `sdc/tests/rules/restarts.rs`, `closing_right_after_typing_says_nothing`, `closing_during_a_save_asks_only_what_is_true`, `one_save_at_a_time_writes_into_a_file` |
| 9 | After a restart all is as I left it | restoring in `crates/workspace` and `crates/editor` | in part: `a_restart_loses_nothing` in `sdc/tests/rules/restarts.rs` for words, files and tabs, but for the cases in its `KNOWN` list; `a_start_with_nothing_loses_nothing` in `sdc/tests/starts.rs` |
| 10 | A message about a note is true while it shows | `crates/suzuri_disk_changes` | none yet; in part: `a_returned_note_is_no_longer_reported_as_deleted`, `a_note_deleted_for_a_moment_is_not_told` |
| 11 | Escape cancels what I tried. Confirming does it once. In a field, Escape stops at my last Ctrl+S and Undo brings back what it took. | `mlp/field_source.rs` for fields, the control that offers it elsewhere | in part: `escape_in_a_field_stops_at_the_last_manual_save_and_can_be_undone` |
| 12 | Files that belong to a note go with it | `crates/project/src/suzuri_note.rs` | the tests named `study_move_` in `project_panel`, `suzuri_line` and `suzuri_study` |

## Rules 13 to 18: covered words, exams and answers

| No. | Rule | Home | Test |
| --- | --- | --- | --- |
| 13 | What is covered shows nowhere; what is allowed shows, once | `mlp/covered.rs` | `what_is_covered_shows_nowhere`, but for the cells in its `RED` list |
| 14 | Nothing leaves the computer unasked, nor what is covered | `crates/suzuri_study/src/read/outgoing.rs` | none yet; in part: the tests in `crates/suzuri_asked/src/tests/page/privacy.rs` and `crates/suzuri_asked/src/tests/page/guard.rs` |
| 15 | One exam for a note, only I end it, only answers I saw clear a reminder | `crates/suzuri_clock` | none yet; in part: `test_no_other_key_leads_out_of_the_exam`, `a_second_restart_keeps_an_unseen_answer_covered` |
| 16 | A late answer belongs to one question that is still valid; only an intended save writes | `crates/suzuri_asked/src/asked/later.rs` | none yet; in part: `an_answer_that_comes_late_is_dropped` |
| 17 | What the app says about a sign, question, step or number is in the note, or it says nothing | none yet | none yet; in part: `test_nothing_is_taken_over_that_the_file_does_not_say` |
| 18 | A drawn sign, its source and the cursor agree | `crates/math_render`, `mlp/open_row/` | the tests in `mlp/tests/open_row.rs` |

## Rules 19 to 25: the page, the menu and the whole app

| No. | Rule | Home | Test |
| --- | --- | --- | --- |
| 19 | A menu offers what applies to the thing I clicked | the menu's one list, `mlp/note_menu.rs` | the tests in `mlp/tests/note_menu.rs` |
| 20 | The page shows the whole note, cuts no line, and labels can be read | drawing in `crates/markdown_live_preview` | the tests of drawing in `mlp/tests` |
| 21 | The page stays where I was | `crates/editor/src/settled_layout.rs` and `mlp/reading/arrival.rs` within a frame, `crates/editor/src/note_place` from one day to the next | `the_page_stays_where_i_was`, `any_note_and_any_key`; the tests in `mlp/tests/note_place.rs` |
| 22 | At rest nothing is drawn or read again | none yet | none yet; in part: `test_nothing_is_drawn_again_for_nothing`, `test_no_frame_is_asked_for_at_rest` |
| 23 | Only an intended gesture starts a talk; an interruption keeps exactly what was said and shown | `crates/suzuri_voice/src/talk.rs` | the tests in that file |
| 24 | An export writes no file I did not agree to, keeps the last good one when it fails, and changes no formula and no code | `crates/markdown_export` (`output.rs`) | none yet; in part: `an_export_replaces_only_what_the_note_was_exported_to` |
| 25 | Any note opens and any key works without a crash or a hang | all of it | `any_note_and_any_key` |
