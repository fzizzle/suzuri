//! Lets the command list answer someone who writes notes and does not know what
//! the commands are called. Each command carries a sentence that says what it
//! does: here it is searched, below the names. In a folder of notes the commands
//! that are about programming are left out.

use std::cmp::Reverse;

use fuzzy_nucleo::StringMatch;
use gpui::{App, SharedString};
use project::Project;
use settings::{Settings as _, ShowProgrammingCommands};

use crate::{Command, command_palette_settings::CommandPaletteSettings};

/// The first part of the names of actions that have nothing to do with notes.
const PROGRAMMING: &[&str] = &[
    // Agents and predicted edits
    "agent",
    "agents",
    "agents_sidebar",
    "assistant",
    "bedrock",
    "context_server",
    "copilot",
    "copilot_edit_predictions",
    "edit_prediction",
    "inline_assistant",
    "multi_workspace",
    "skill_creator",
    "zed_predict_onboarding",
    "zeta",
    // Git. `auto_sync`, which keeps notes the same on two computers, stays.
    "branch_picker",
    "git",
    "git_graph",
    "git_panel",
    "git_picker",
    "stash_picker",
    "worktree_picker",
    // Running and debugging
    "console",
    "dap",
    "debug_panel",
    "debugger",
    "new_process_modal",
    "remote_debug",
    "repl",
    "task",
    "variable_list",
    // Writing code together
    "channel_modal",
    "client",
    "collab",
    "collab_panel",
    // Language servers and toolchains
    "call_hierarchy",
    "lsp_command_selector",
    "lsp_tool",
    "toolchain",
    // Working on the editor itself
    "dev",
    "feedback",
    "highlights_tree_view",
    "syntax_tree_view",
];

/// Single actions about programming in families that notes need too.
const PROGRAMMING_ACTIONS: &[&str] = &[
    // The parts of a program's text
    "editor::ConfirmRename",
    "editor::MoveToEndOfLargerSyntaxNode",
    "editor::MoveToStartOfLargerSyntaxNode",
    "editor::Rename",
    "editor::SelectLargerSyntaxNode",
    "editor::SelectNextSyntaxNode",
    "editor::SelectPreviousSyntaxNode",
    "editor::SelectSmallerSyntaxNode",
    "editor::SelectToEndOfLargerSyntaxNode",
    "editor::SelectToStartOfLargerSyntaxNode",
    "editor::ToggleSemanticHighlights",
    "editor::UnwrapSyntaxNode",
    // Encodings
    "editor::ConvertFromBase64",
    "editor::ConvertToBase64",
    "editor::ConvertToRot13",
    "editor::ConvertToRot47",
    "editor::CopyHighlightJson",
    // Git
    "editor::ApplyAllDiffHunks",
    "editor::ApplyDiffHunk",
    "editor::CollapseAllDiffHunks",
    "editor::CopyPermalinkToLine",
    "editor::ExpandAllDiffHunks",
    "editor::GoToHunk",
    "editor::GoToPreviousHunk",
    "editor::OpenPermalinkToLine",
    "editor::ToggleAllDiffHunks",
    "editor::ToggleSelectedDiffHunks",
    // Running and debugging
    "editor::DebuggerHoverCollapseSelected",
    "editor::DebuggerHoverExpandSelected",
    "editor::DebuggerHoverSelectNext",
    "editor::DebuggerHoverSelectPrevious",
    "editor::DisableBreakpoint",
    "editor::EditLogBreakpoint",
    "editor::EnableBreakpoint",
    "editor::ToggleBreakpoint",
    "projects::OpenDevContainer",
];

/// The names that go before others which begin with the same word: who types
/// only "close" means the open note. Who types "pane" does not mean to close it.
const MEANT_FIRST: &[(&str, &str)] = &[("close", "pane: close active item")];

pub(crate) fn is_about_programming(action_name: &str) -> bool {
    PROGRAMMING_ACTIONS.contains(&action_name)
        || action_name
            .split_once("::")
            .is_some_and(|(family, _)| PROGRAMMING.contains(&family))
}

/// Whether the commands about programming are left out of the list for `project`.
pub(crate) fn leaves_out_programming(project: &Project, cx: &App) -> bool {
    match CommandPaletteSettings::get_global(cx).show_programming_commands {
        ShowProgrammingCommands::Auto => suzuri_notes::is_folder_of_notes(project, cx),
        ShowProgrammingCommands::Always => false,
        ShowProgrammingCommands::Never => true,
    }
}

/// What a command does, in one line: the first paragraph of its documentation.
pub(crate) fn sentence(documentation: &str) -> SharedString {
    documentation
        .lines()
        .map(str::trim)
        .skip_while(|line| line.is_empty())
        .take_while(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .replace(['`', '*'], "")
        .into()
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    /// Chosen from the list before, and what was typed is about it.
    Used,
    /// Every word typed begins a word of the name.
    Name,
    /// Every word typed begins a word of the name or of the sentence.
    Sentence,
    /// The letters typed are somewhere in the name.
    Letters,
}

/// Orders what the list shows for `query`. `matches` are the names that hold its
/// letters, in the order Zed gives them; the commands whose sentence answers it
/// are added.
pub(crate) fn rank(
    commands: &[Command],
    query: &str,
    mut matches: Vec<StringMatch>,
) -> Vec<StringMatch> {
    let query = words(query)
        .map(|(_, word)| word.to_lowercase())
        .collect::<Vec<_>>();
    if query.is_empty() {
        return matches;
    }

    let mut has_letters = vec![false; commands.len()];
    for string_match in &matches {
        has_letters[string_match.candidate_id] = true;
    }
    for (candidate_id, command) in commands.iter().enumerate() {
        if !has_letters[candidate_id] && Answer::new(command, &query).is_some() {
            matches.push(StringMatch {
                candidate_id,
                score: 0.0,
                positions: Vec::new(),
                string: command.name.clone(),
            });
        }
    }

    matches.sort_by_cached_key(|string_match| {
        let command = &commands[string_match.candidate_id];
        match Answer::new(command, &query) {
            // The list is sorted by when a command was last used.
            Some(_) if command.usage.is_some() => (Rank::Used, string_match.candidate_id, None),
            Some(answer) if answer.in_name == query.len() => {
                let is_meant = MEANT_FIRST.iter().any(|(word, name)| {
                    command.name == *name && query.iter().any(|typed| begins(word, typed))
                });
                (Rank::Name, usize::from(!is_meant), None)
            }
            Some(answer) => (Rank::Sentence, 0, Some(answer.closeness())),
            None => (Rank::Letters, 0, None),
        }
    });

    for string_match in &mut matches {
        // Letters strewn over a name are not why its sentence answers.
        let command = &commands[string_match.candidate_id];
        if Answer::new(command, &query).is_some_and(|answer| answer.in_name < query.len()) {
            string_match.positions = beginnings(&command.name, &query);
        }
    }
    matches
}

/// How a command answers what was typed, when each word of it begins a word of
/// the command's name or sentence.
struct Answer {
    in_name: usize,
    whole_words: usize,
    /// Which word of the sentence is the first that was typed.
    first_word: usize,
    sentence_len: usize,
}

impl Answer {
    fn new(command: &Command, query: &[String]) -> Option<Self> {
        let mut answer = Self {
            in_name: 0,
            whole_words: 0,
            first_word: usize::MAX,
            sentence_len: command.sentence.len(),
        };
        for typed in query {
            if words(&command.name).any(|(_, word)| begins(word, typed)) {
                answer.in_name += 1;
                continue;
            }
            let (index, word) = words(&command.sentence)
                .map(|(_, word)| word)
                .enumerate()
                .find(|(_, word)| begins(word, typed))?;
            answer.first_word = answer.first_word.min(index);
            if word.chars().count() == typed.chars().count() {
                answer.whole_words += 1;
            }
        }
        Some(answer)
    }

    /// Smaller is better: a word of the name counts for more than one of the
    /// sentence, and what a sentence begins with for more than what it adds.
    fn closeness(&self) -> impl Ord + use<> {
        (
            Reverse(self.in_name),
            Reverse(self.whole_words),
            self.first_word,
            self.sentence_len,
        )
    }
}

/// The letters of `sentence` to mark: those typed for a word the name lacks.
pub(crate) fn marked_letters(name: &str, sentence: &str, query: &str) -> Vec<usize> {
    let missing = words(query)
        .map(|(_, word)| word.to_lowercase())
        .filter(|typed| !words(name).any(|(_, word)| begins(word, typed)))
        .collect::<Vec<_>>();
    beginnings(sentence, &missing)
}

/// Where the letters of `query`'s words stand at the beginnings of `text`'s words.
fn beginnings(text: &str, query: &[String]) -> Vec<usize> {
    words(text)
        .flat_map(|(start, word)| {
            let length = query
                .iter()
                .filter(|typed| begins(word, typed))
                .map(|typed| typed.chars().count())
                .max()
                .unwrap_or(0);
            word.char_indices()
                .take(length)
                .map(move |(offset, _)| start + offset)
        })
        .collect()
}

fn begins(word: &str, typed: &str) -> bool {
    let mut letters = word.chars().flat_map(char::to_lowercase);
    typed.chars().all(|letter| letters.next() == Some(letter))
}

/// The words of `text`, each with the place it begins at.
fn words(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let is_between_words = |character: char| !character.is_alphanumeric();
    let mut end = 0;
    text.split_inclusive(is_between_words)
        .filter_map(move |piece| {
            let start = end;
            end += piece.len();
            let word = piece.trim_end_matches(is_between_words);
            (!word.is_empty()).then_some((start, word))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        CommandPalette, CommandPaletteDB, CommandUsage, Toggle, humanize_action_name,
        normalize_action_query,
    };
    use fuzzy_nucleo::{StringMatchCandidate, StringMatchOptions, match_strings};
    use gpui::{TestAppContext, UpdateGlobal as _, actions};
    use project::Project;
    use serde_json::json;
    use settings::SettingsStore;
    use workspace::{AppState, MultiWorkspace};

    actions!(everyday_words, [Something]);
    actions!(
        git,
        [
            /// Records the changes.
            PretendCommit
        ]
    );

    fn command(action: &str, documentation: &str) -> Command {
        Command {
            name: humanize_action_name(action).into(),
            action: Box::new(Something),
            usage: None,
            sentence: sentence(documentation),
        }
    }

    fn commands() -> Vec<Command> {
        let mut commands = vec![
            command(
                "voice::ToggleTalking",
                "Starts talking with Claude about this note, or ends the talk.",
            ),
            command("buffer_search::Deploy", "Finds text in the open file."),
            command("editor::Backtab", "Removes a tab character or outdents."),
            command("editor::ConvertToRot47", "Applies ROT47 to the selection."),
            command("editor::DisableBreakpoint", "Disables the breakpoint."),
            command("editor::Undo", "Undoes the last edit."),
            command(
                "markdown::ToggleReadingMode",
                "Shows the notes of this window as finished pages to read, or goes back to writing.",
            ),
            command(
                "markdown::ToggleSheet",
                "Covers the note below the cursor, or uncovers all of it.\n\nMore about it.",
            ),
            command(
                "markdown_export::ExportToPdf",
                "Exports the current markdown note to a PDF beside it, to print or to send.",
            ),
            command("pane::GoBack", "Navigates back in history."),
            command(
                "projects::OpenRecentFile",
                "Lists the files opened today, yesterday and before.",
            ),
            command("text_finder::Toggle", "Opens the Project Search Picker."),
            command(
                "theme::ToggleMode",
                "Switches between the light and the dark theme.",
            ),
            command(
                "workspace::ToggleReadOnlyFile",
                "Toggles read-only mode for the active item.",
            ),
        ];
        commands.sort_by_key(|command| command.name.clone());
        commands
    }

    fn answers(commands: &[Command], query: &str) -> Vec<StringMatch> {
        let query = normalize_action_query(query);
        let candidates = commands
            .iter()
            .enumerate()
            .map(|(ix, command)| StringMatchCandidate::new(ix, &command.name))
            .collect::<Vec<_>>();
        let matches = match_strings(&candidates, &query, StringMatchOptions::default());
        rank(commands, &query, matches)
    }

    fn first_answer(commands: &[Command], query: &str) -> Option<String> {
        answers(commands, query)
            .first()
            .map(|answer| answer.string.to_string())
    }

    #[test]
    fn test_a_word_of_the_sentence_finds_the_command() {
        let commands = commands();
        for (typed, expected) in [
            ("cover", "markdown: toggle sheet"),
            ("dark", "theme: toggle mode"),
            ("print", "markdown export: export to pdf"),
            ("yesterday", "projects: open recent file"),
            ("dark theme", "theme: toggle mode"),
            ("print note", "markdown export: export to pdf"),
        ] {
            assert_eq!(
                first_answer(&commands, typed).as_deref(),
                Some(expected),
                "{typed}"
            );
        }
    }

    /// Over the commands there really are, so that a new or renamed one that comes
    /// before the expected one is noticed.
    #[gpui::test]
    fn test_everyday_words_among_all_commands(cx: &mut gpui::App) {
        let names = cx.all_action_names().to_vec();
        for action in PROGRAMMING_ACTIONS {
            assert!(names.contains(action), "there is no {action}");
        }
        let documentation = cx.action_documentation();
        let mut commands = names
            .iter()
            .filter(|name| !is_about_programming(name))
            // Vim's are only there for those who switch it on.
            .filter(|name| !name.starts_with("vim::"))
            .map(|name| command(name, documentation.get(name).copied().unwrap_or_default()))
            // The panels are not in this program either.
            .chain([
                command(
                    "project_panel::Rename",
                    "Renames the selected file or directory.",
                ),
                command("terminal::RenameTerminal", "Renames the terminal tab."),
            ])
            .collect::<Vec<_>>();
        commands.sort_by_key(|command| command.name.clone());
        for (typed, expected) in [
            ("smaller", "zed: decrease buffer font size"),
            ("bigger", "zed: increase buffer font size"),
            ("sidebar", "workspace: toggle left dock"),
            ("side bar", "workspace: toggle left dock"),
            ("list of files", "workspace: toggle left dock"),
            ("close", "pane: close active item"),
            ("close note", "pane: close active item"),
            ("rename", "project panel: rename"),
        ] {
            assert_eq!(
                first_answer(&commands, typed).as_deref(),
                Some(expected),
                "{typed}"
            );
        }
    }

    #[test]
    fn test_names_stay_above_sentences() {
        let commands = commands();
        for (typed, expected) in [
            ("undo", "editor: undo"),
            ("back", "pane: go back"),
            ("find", "text finder: toggle"),
            ("export", "markdown export: export to pdf"),
            ("read", "markdown: toggle reading mode"),
            ("toggle sheet", "markdown: toggle sheet"),
            ("markdown::ToggleSheet", "markdown: toggle sheet"),
            ("tglsheet", "markdown: toggle sheet"),
            ("voice", "voice: toggle talking"),
            ("talk", "voice: toggle talking"),
        ] {
            assert_eq!(
                first_answer(&commands, typed).as_deref(),
                Some(expected),
                "{typed}"
            );
        }
        let names = answers(&commands, "find")
            .iter()
            .map(|answer| answer.string.to_string())
            .collect::<Vec<_>>();
        assert_eq!(names[1], "buffer search: deploy");
    }

    #[test]
    fn test_close_is_the_open_note_and_other_words_are_not() {
        let mut commands = commands();
        commands.push(command("pane::CloseActiveItem", "Closes the open note."));
        commands.push(command("pane::CloseAllItems", "Closes all items."));
        commands.sort_by_key(|command| command.name.clone());
        let close = Some("pane: close active item");
        for typed in ["cl", "close"] {
            assert_eq!(first_answer(&commands, typed).as_deref(), close, "{typed}");
        }
        assert_ne!(first_answer(&commands, "pane").as_deref(), close);
    }

    #[test]
    fn test_what_was_used_before_goes_first_when_it_answers() {
        let mut commands = commands();
        for name in ["pane: go back", "editor: convert to rot47"] {
            let command = commands
                .iter_mut()
                .find(|command| command.name == name)
                .unwrap();
            command.usage = Some(CommandUsage {
                last_invoked: 1,
                invocations: 1,
            });
        }
        commands.sort_by_key(|command| (Reverse(command.usage), command.name.clone()));

        assert_eq!(
            first_answer(&commands, "go").as_deref(),
            Some("pane: go back")
        );
        // Its name holds the letters of "cover", and it is about something else.
        assert_eq!(
            first_answer(&commands, "cover").as_deref(),
            Some("markdown: toggle sheet")
        );
    }

    #[test]
    fn test_the_letters_that_answered_are_marked() {
        let commands = commands();
        let answer = answers(&commands, "toggle dark").remove(0);
        assert_eq!(answer.string, "theme: toggle mode");
        assert_eq!(answer.positions, (7..13).collect::<Vec<_>>());

        let sentence = "Switches between the light and the dark theme.";
        let dark = sentence.find("dark").unwrap();
        assert_eq!(
            marked_letters("theme: toggle mode", sentence, "toggle dark"),
            (dark..dark + 4).collect::<Vec<_>>()
        );
    }

    #[test]
    fn test_a_sentence_is_one_line_without_marks() {
        assert_eq!(
            sentence("\n Toggles a block quote (`> `)\n prefix. **Careful.**\n\n Then more."),
            "Toggles a block quote (> ) prefix. Careful."
        );
        assert_eq!(sentence(""), "");
    }

    /// The names in the list that opens over `folder`.
    async fn listed(
        folder: serde_json::Value,
        show: Option<ShowProgrammingCommands>,
        used: Option<&str>,
        cx: &mut TestAppContext,
    ) -> Vec<String> {
        let app_state = cx.update(|cx| {
            let app_state = AppState::test(cx);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
            workspace::init(app_state.clone(), cx);
            crate::init(cx);
            cx.set_global(db::AppDatabase::test_new());
            cx.on_action(|_: &PretendCommit, _| {});
            cx.on_action(|_: &Something, _| {});
            cx.on_action(|_: &editor::actions::ToggleBreakpoint, _| {});
            SettingsStore::update_global(cx, |store, cx| {
                store.update_user_settings(cx, |settings| {
                    settings
                        .command_palette
                        .get_or_insert_default()
                        .show_programming_commands = show;
                });
            });
            app_state
        });
        if let Some(used) = used {
            let db = cx.update(|cx| CommandPaletteDB::global(cx));
            db.write_command_invocation(used, "").await.unwrap();
        }
        let fs = app_state.fs.as_fake();
        fs.insert_tree(util::path!("/folder"), folder).await;
        let project = Project::test(
            app_state.fs.clone(),
            [std::path::Path::new(util::path!("/folder"))],
            cx,
        )
        .await;
        let (multi_workspace, cx) =
            cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
        let workspace = multi_workspace.read_with(cx, |multi, _| multi.workspace().clone());
        cx.dispatch_action(Toggle);
        cx.run_until_parked();
        workspace.update(cx, |workspace, cx| {
            let palette = workspace.active_modal::<CommandPalette>(cx).unwrap();
            let picker = palette.read(cx).picker.read(cx);
            picker
                .delegate
                .matches
                .iter()
                .map(|listed| listed.string.to_string())
                .collect()
        })
    }

    const GIT: &str = "git: pretend commit";
    const OTHER: &str = "everyday words: something";
    const BREAKPOINT: &str = "editor: toggle breakpoint";

    fn holds(names: &[String], name: &str) -> bool {
        names.iter().any(|listed| listed == name)
    }

    #[gpui::test]
    async fn test_a_folder_of_notes_leaves_out_programming(cx: &mut TestAppContext) {
        let names = listed(json!({ "note.md": "" }), None, None, cx).await;
        assert!(holds(&names, OTHER));
        assert!(!holds(&names, GIT));
        assert!(!holds(&names, BREAKPOINT));
    }

    #[gpui::test]
    async fn test_a_folder_of_code_lists_everything(cx: &mut TestAppContext) {
        let names = listed(json!({ "main.rs": "" }), None, None, cx).await;
        assert!(holds(&names, OTHER));
        assert!(holds(&names, GIT));
        assert!(holds(&names, BREAKPOINT));
    }

    #[gpui::test]
    async fn test_the_setting_decides(cx: &mut TestAppContext) {
        let always = Some(ShowProgrammingCommands::Always);
        assert!(holds(
            &listed(json!({ "note.md": "" }), always, None, cx).await,
            GIT
        ));
    }

    #[gpui::test]
    async fn test_the_setting_can_leave_them_out_of_code(cx: &mut TestAppContext) {
        let never = Some(ShowProgrammingCommands::Never);
        assert!(!holds(
            &listed(json!({ "main.rs": "" }), never, None, cx).await,
            GIT
        ));
    }

    #[gpui::test]
    async fn test_a_command_used_from_the_list_stays_in_it(cx: &mut TestAppContext) {
        let names = listed(json!({ "note.md": "" }), None, Some(GIT), cx).await;
        assert_eq!(names[0], GIT);
    }

    #[test]
    fn test_families_about_programming() {
        for action in [
            "git::Commit",
            "agent::NewThread",
            "debugger::Pause",
            "editor::Rename",
            "projects::OpenDevContainer",
        ] {
            assert!(is_about_programming(action), "{action}");
        }
        for action in [
            "auto_sync::SyncNow",
            "editor::SelectAll",
            "markdown::ToggleSheet",
            "projects::OpenRecentFile",
            "voice::ToggleTalking",
            "workspace::ToggleCenteredLayout",
            "zed::OpenSettings",
        ] {
            assert!(!is_about_programming(action), "{action}");
        }
    }
}
