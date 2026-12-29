# suzuri_voice

Read the entry you need, not the whole file. It describes; the code decides.

## Voice mode: talking with Claude about the open note, aloud or in writing

Shift pressed twice in a note starts a talk with Claude about it, and so does
Document → Talk About This Note. Shift twice ends it, and so do spoken words, by the one
rule of `ending` in `talk/speech.rs`: words that name the listening or the talk ("stop listening",
"microphone off") at the end of the joined speech, even while Claude speaks. Punctuation
does not count. A direct question about how, why or when to stop keeps the talk open,
as does a direct negation like "don't stop listening". A goodbye on its own ends the talk
only while Claude is silent. "Stop" ends only the answer. Echoes of Claude's voice do
not belong to the question. Words that never reached Claude stay on the page, from
the start of the sentence with the first new word. F6 goes to them, arrows and
Page Up or Page Down scroll them, and Copy takes all of them.
With `disable_ai` on there are no commands, no listener
for Shift and no section in the settings. The two entries of the Document menu stay and do
nothing: macOS draws them grey, while the menu that Linux and Windows draw in the window
does not ask whether an action is available.

**Where what is.** The conversation state machine is in `suzuri_voice/src/talk.rs`, with spoken-word rules in
`talk/speech.rs`; neither has a window, clock or network: inputs go in, outputs come out.
`suzuri_voice_ui/src/talking.rs` carries them out, and `apply.rs` is the only file that
knows both the talk and the page. What the student reads is in `sentences.rs`, what
Claude reads in `suzuri_voice/src/context.rs`, `instructions.md`, `folded.md` and `instructions.rs`.
Folded lines are sent with the note, named after Covered in each question and left out
of what is on screen and beside; their rule is added even if the rest of the instructions is
replaced one day. The program of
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

Files: `crates/suzuri_voice/` (the talk, what Claude is sent, the sound), `crates/suzuri_voice_ui/` (what is drawn and the keys), `crates/suzuri_voice_helper/` (the speech program), `Cargo.toml` (three members, three paths), `crates/zed/Cargo.toml` (one dependency), `crates/zed/src/main.rs` (`init`, after `markdown_live_preview::init`), `crates/zed/src/zed/app_menus/document_menu.rs` (two entries)

## Tests of the voice mode that no ordinary run includes

- The real Claude Code. Two of these cost about 0.10 dollars each:
  `SUZURI_REAL_CLAUDE=1 cargo test -p suzuri_voice --lib real_claude -- --ignored --nocapture --test-threads 1`.
  Run them when `instructions.md` or the lines of Claude Code change, and read the answers.
- The real engines, only on GitHub: the job `voice-helper` in
  `.github/workflows/suzuri-study-linux.yml` and in `suzuri-study-mac.yml` runs the
  ignored tests of `crates/suzuri_voice_helper/tests/speech.rs`. The jobs `linux` and
  `mac` check the program again in the finished tarball and disk image, `mac` on a newer
  system than the one it was built on and with the same tests. When `voice-helper` fails,
  `mac` still builds the app, without speech and with that in the name of the artifact.
  These workflows run only for a push to `study-tools`.
- The ordinary tests of the other two crates on a Mac:
  `.github/workflows/suzuri-voice-tests-mac.yml`, after a push that changes one of them.
  GitHub often has no Mac free for a quarter of an hour and then gives up ("not acquired
  by Runner"). That says nothing about the code: run the failed jobs again.
