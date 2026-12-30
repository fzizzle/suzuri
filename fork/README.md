# Where the fork is described

| Crates of the fork | What for |
| --- | --- |
| `markdown_live_preview` | The page: a note shown and edited as it will look, and the reading view |
| `markdown_writing`, `markdown_export`, `citations` | Writing commands, export, references |
| `math_render`, `suzuri_ink` | Formulas and SVG drawings |
| `suzuri_kept`, `suzuri_disk_changes`, `suzuri_sync` | Safe saving, changes from elsewhere, git sync |
| `suzuri_study`, `suzuri_asked`, `suzuri_lines` | Looks at a formula, asking what a sign is, your own line first |
| `suzuri_clock`, `suzuri_stand`, `suzuri_paper` | Practice exam, one step in large type, sheet to print |
| `suzuri_line`, `suzuri_note_text`, `suzuri_notes`, `suzuri_recent_files`, `note_graph` | Finding notes, exercises and commands; reading note text |
| `suzuri_voice`, `suzuri_voice_ui`, `suzuri_voice_helper`, `suzuri_claude` | Talking with Claude about a note |
| `suzuri_lamp`, `suzuri_evening` | Light of the page, Good Night |
| `pdf_viewer`, `typeset_preview`, `json_canvas` | Other files beside a note |
| `suzuri_update`, `suzuri_recovery`, `suzuri_migration` | Updates, crashes, own folders |
| `suzuri_rules` | What a person can count on, rule by rule, tried with the whole app. Start here with a fault |

`simplecss` is our copy of a crate that is not ours, with one mend. Every other crate in `crates/` is
Zed's.

- `suzuri_claude`, `suzuri_voice_ui` and `suzuri_voice_helper` are described in
  `crates/suzuri_voice/FORK.md`.
- `markdown_writing`, `citations`, `suzuri_ink` and `suzuri_lines` have no description yet. Read the
  comments at the top of their files in `src/`.

Below is one line for each entry. Find yours, then read only that entry. Nothing fits? Search the
code; `SUZURI` marks our changes in Zed's files. When you have understood it, add an entry and run
`script/check-rules --write`.

<!-- index: written by script/check-rules --write -->

**`fork/zed-files.md`**

- agent_servers: An agent chat that is gone
- agent_ui: Open Thread in Claude Code
- auto_update: Remote server provisioning on the dev channel
- command_palette: The command palette answers everyday words
- editor: No code actions without a provider
- editor: Lists of results are for looking
- editor: Concealment + highlight hooks live preview needs
- editor: Native per-line typography and visual row geometry
- editor: Bold, italic and heading text in a note wraps at the width it is drawn in
- editor: Native heading search reveal and Vim integration regressions
- editor: Rows of any height
- editor: Blocks are measured before they are drawn
- editor: One baseline for a row
- editor: Lists that hang while writing
- editor: An element drawn over the top of an editor's text, moving none of it
- editor: A search starts with what the reader sees selected
- editor: What the line asks of shared crates, which a merge must not drop
- editor: A change of theme gives the marks of a note their new colours where they stand
- editor: Addons hear of an edit before the ranges it touches are worked out
- editor: The end of a row is the end of its line
- editor: The start of a line is the start of its text
- editor: An addon can take typed text before it goes to the cursor
- editor: Columns selected with the mouse start where the button was pressed
- editor: The mouse can be ahead of the painted page
- editor: Selected text that is pressed and let go elsewhere
- editor: A press on a sign of a drawn formula puts the cursor at that sign in the source
- editor: The right-click menu of a note
- editor: A note is shown only once its layout is right
- editor: Many widgets on a page that get their real height at once
- editor: Lines selected with the mouse stay as they are when the button is let go
- editor: Toggle Comments and Toggle Block Comments beside a character of several bytes
- editor: Typing over a carried right-hand side replaces it, brackets included
- editor: In a note, `>` or a fence at the start of a line does not close the fold above it
- editor: Editable preview navigation
- editor: Markdown attachments
- editor: Unsaved text is never taken out of the database while it is nowhere else
- editor: The line that is written, or the one in the middle of a page that is read
- editor: The place in a note
- editor: Undo of a change that an addon made
- feature_flags: Jupyter notebooks enabled by default
- fs: Saving through either name of a note
- gpui: The height of a new picture in the first frame
- gpui: Inline code in its own font (`markdown_preview.code_font_family`) within a line of prose
- gpui: An SVG makes Suzuri read no file
- gpui: A modifier that is held while an input method writes text is no tap by itself
- gpui: A window can hold a painted page and paint it again up to a level edge
- gpui: What a frame painted, for a test to read
- gpui_linux: A Wayland window can open before the keyboard map arrives
- grammars: Less than in a note
- grammars: No LaTeX colors between the dollars of a note
- language: The test of bracket colors waits for its parser
- language: A table row with nothing in it does not end the tree of a note
- language: What is taken back while a note is being saved stays taken back
- language: Undo of what another program wrote
- languages: Built-in markdown-oxide language server
- markdown: Optional plain block quote geometry
- markdown: The first frame of a text has its words, and the diagrams that were drawn before
- markdown: A Mermaid diagram keeps its picture until the one for the new theme is ready
- mermaid_render: Mermaid's `layered` layout, the stand-in for ELK
- other: The speech program with its real engines
- other: Issue chooser
- outline: Go to Symbol in a note is its contents list
- project: A long selected line builds its search quickly
- project: A folder of notes opens without the "Unrecognized Project" window
- project_panel: Project panel header (file/sort/refresh/collapse) and typeset preview menu entry
- repl: Notebook undo and redo for moving, inserting and deleting cells
- repl: Notebook markdown cells rendered by live preview
- repl: Notebook cell list scrollbar, following the editor's `scrollbar.show`
- settings: Changes of the settings and the keymap go on being noticed after the file was replaced
- settings_content: The bar with the open files can be there only while it is needed
- settings_content: Settings of the voice mode
- settings_content: Settings plumbing, including Zed's telemetry turned off by default
- ui: Application menu tests can read a rebuilt item's state
- ui: A bar with nothing to scroll asks for one more frame, and then rests
- vim: A visual block in Vim goes on past a replaced block, whose lines are all on one row
- workspace: A discard covers only the words in the question
- workspace: A window closes without a question only if its unsaved words come back
- workspace: A note is written at the latest five seconds after its first unsaved letter
- workspace: Quitting waits for no task of the main thread
- worktree: A new file never empties one that is there
- worktree: A window with the note alone follows its file
- worktree: A note renamed at the moment of its save stays the same note
- worktree: A page knows which file it read
- zed: The words of the Mac when it asks for the microphone, which name Suzuri and not Zed
- zed: Preview button for `.typ`/`.tex`
- zed: Document menu (formatting, citations, export) and File → Export
- zed: Branding, CLI name, release infrastructure

**`crates/json_canvas/FORK.md`**

- Read-only JSON Canvas viewer

**`crates/markdown_export/FORK.md`**

- Export: when it may replace a file

**`crates/markdown_live_preview/FORK.md`**

- How it works: marks, hidden source, tables and their cells, blocks
- Moving the page
- Which file holds what
- Where the next key goes
- Leaving a table cell or a property
- Whose question it is ("Ask me later")
- Tests
- Live preview
- `<br>` in a note begins a new line, also in a list item or a box
- Diagrams with a slider in a note
- On a page the keys go on by whole screens, the same ones in both directions
- Derivations set like a page of a book, in reading view only
- Reading mode
- The column of a note, while writing and reading
- What the exam asks live preview
- One place says what is covered
- Zed's own search and outline keep to what shows
- The search in all files leaves covered notes out
- The helper for links quotes nothing while a note is covered
- An older version of a covered note is covered too
- Text from elsewhere uncovers nothing
- What the voice mode asks live preview
- The open row: a formula on lines of its own is edited where it is drawn
- Which row a key acts on (`row_meant`)

**`crates/math_render/FORK.md`**

- LaTeX math rendering for live preview
- Room around operators inside a font command (`\mathrm{A + B \to C}`)
- Where the rows of a drawn derivation are

**`crates/note_graph/FORK.md`**

- Local graph: the notes linked to and from the active note, in a split that follows it

**`crates/pdf_viewer/FORK.md`**

- PDF viewer
- Sheets and figures in the light of the lamp
- A PDF tab comes back when Suzuri starts again

**`crates/simplecss/FORK.md`**

- A deep style rule in a deep drawing comes to an end

**`crates/suzuri_asked/FORK.md`**

- Asking what a sign is

**`crates/suzuri_clock/FORK.md`**

- A practice exam with the questions of a note

**`crates/suzuri_disk_changes/FORK.md`**

- Notes changed or deleted somewhere else while open
- Cancel at Quit keeps every window open
- What came into an open note from elsewhere has a thin stroke beside it until it was read
- A rename keeps the links of notes

**`crates/suzuri_evening/FORK.md`**

- Good Night, and where the pen was

**`crates/suzuri_kept/FORK.md`**

- Safe saving of notes (Markdown and `.study`) and kept versions
- A paragraph that was changed on both sides asks beside itself

**`crates/suzuri_lamp/FORK.md`**

- The lamp

**`crates/suzuri_line/FORK.md`**

- The line (Ctrl+P): find a note, an exercise or a command
- Within reach: the question of a line

**`crates/suzuri_migration/FORK.md`**

- Own config and data folders, separate from Zed's

**`crates/suzuri_note_text/FORK.md`**

- Properties at the head of a note
- The links of a note

**`crates/suzuri_notes/FORK.md`**

- Finding and making notes

**`crates/suzuri_paper/FORK.md`**

- A sheet of an exercise to print

**`crates/suzuri_recent_files/FORK.md`**

- Open Recent File

**`crates/suzuri_recovery/FORK.md`**

- Crash recovery

**`crates/suzuri_rules/FORK.md`**

- The rule tests and the everyday notes
- Rules 1 to 7: typing, keys and saving
- Rules 8 to 12: closing, restarting and files
- Rules 13 to 18: covered words, exams and answers
- Rules 19 to 25: the page, the menu and the whole app

**`crates/suzuri_stand/FORK.md`**

- The stand: one step of an exercise at a time in large type

**`crates/suzuri_study/FORK.md`**

- Study looks: over a note that has a `.study` file beside it
- What a line leans on

**`crates/suzuri_sync/FORK.md`**

- Auto sync with a git remote, SoloMD-style

**`crates/suzuri_update/FORK.md`**

- In-app updates from GitHub releases

**`crates/suzuri_voice/FORK.md`**

- Voice mode: talking with Claude about the open note, aloud or in writing
- Tests of the voice mode that no ordinary run includes

**`crates/typeset_preview/FORK.md`**

- Live Typst/LaTeX preview

**`fork/how-to.md`**

- Traps when you write something new
- Pictures without a screen
- Document menu
- Adding a setting
- Docs, screenshots and other checks
- Commands that are needed less often
- From a branch to the owner

**`fork/merging.md`**

- Upstream merges
- Keeping the vendor surface small
- `SUZURI:` markers
- Contributing fixes upstream
- External contributions
- Jupyter notebooks (temporary fork delta)

**`fork/release.md`**

- Cutting a release
