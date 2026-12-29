//! Our keys on all three systems. The keymaps are Zed's files, where a later binding wins and an
//! unbinding can vanish without a word, so each row asks the shipped keymap what a key does.

use gpui::{KeyContext, Keystroke, TestAppContext};
use settings::{KeybindSource, KeymapFile, SettingsStore};

#[derive(Clone, Copy, Debug, PartialEq)]
enum System {
    Linux,
    Mac,
    Windows,
}

use System::{Linux, Mac, Windows};

const ALL: &[System] = &[Linux, Mac, Windows];
/// Where Ctrl is the key of commands, and Ctrl+P is also `menu::SelectPrevious`.
const CTRL: &[System] = &[Linux, Windows];

/// What holds the keys, from the window inwards.
type Place = &'static [&'static str];

const NOTE: Place = &[
    "Workspace",
    "Pane",
    "Editor mode=full extension=md markdown_live_preview",
];
/// A Quarto note with the live preview off: only its ending says that it is a note.
const QUARTO: Place = &["Workspace", "Pane", "Editor mode=full extension=qmd"];
const READING: Place = &[
    "Workspace",
    "Pane",
    "Editor mode=full extension=md markdown_live_preview markdown_reading",
];
const SELECTION_IN_READING: Place = &[
    "Workspace",
    "Pane",
    "Editor mode=full extension=md markdown_live_preview markdown_reading",
    "Markdown",
];
const EXAM: Place = &[
    "Workspace",
    "Pane",
    "Editor mode=full extension=md markdown_live_preview markdown_reading markdown_exam",
];
const PAPER: Place = &[
    "Workspace",
    "Pane",
    "Editor mode=full extension=md markdown_live_preview markdown_reading markdown_paper",
];
const TWO_VERSIONS: Place = &[
    "Workspace",
    "Pane",
    "Editor mode=full extension=md markdown_live_preview SuzuriTwoVersions",
];
const CELL: Place = &[
    "Workspace",
    "Pane",
    "Editor mode=full extension=md markdown_live_preview",
    "Editor mode=auto_height",
];
const STAND: Place = &[
    "Workspace",
    "Pane",
    "Editor mode=full extension=md markdown_live_preview markdown_reading",
    "SuzuriStand",
];
const ASKED: Place = &[
    "Workspace",
    "Pane",
    "Editor mode=full extension=md markdown_live_preview markdown_reading",
    "SuzuriAsked",
];
const ASKED_ANSWERED: Place = &[
    "Workspace",
    "Pane",
    "Editor mode=full extension=md markdown_live_preview markdown_reading",
    "SuzuriAsked asked_answered",
];
/// A field whose words would be lost, such as a question to be asked again. It stands over the page.
const DRAFT: Place = &["Workspace", "StudyDraft", "Editor mode=single_line"];
/// The line being worked under a formula. The note's own editor says that it holds one.
const WORKED_LINE: Place = &[
    "Workspace",
    "Pane",
    "Editor mode=full extension=md markdown_live_preview markdown_reading WorkedLine",
];
const LAMP: Place = &["Workspace", "Lamp"];
const THE_LINE: Place = &["Workspace", "TheLine", "Editor mode=single_line"];
const EVENING: Place = &["Workspace", "EveningQuestion", "Editor mode=auto_height"];
const FINDER: Place = &[
    "Workspace",
    "FileFinder",
    "Picker",
    "Editor mode=single_line",
];
const FILES: Place = &["Workspace", "Dock", "ProjectPanel menu not_editing"];
const OUTLINE: Place = &["Workspace", "Dock", "OutlinePanel menu not_editing"];
const COLLAB: Place = &["Workspace", "Dock", "CollabPanel menu not_editing"];
const GIT: Place = &["Workspace", "Dock", "GitPanel menu ChangesList"];
const GIT_HISTORY: Place = &["Workspace", "Dock", "GitPanel menu HistoryList"];
const THREADS: Place = &["Workspace", "Dock", "ThreadsSidebar menu not_searching"];
const CHAT: Place = &["Workspace", "Dock", "AgentPanel", "Editor mode=auto_height"];

enum Does {
    /// These are tried first, in this order. A later one gets the key when the ones before it
    /// find nothing to do.
    First(&'static [&'static str]),
    /// These and nothing else. Empty: the key does nothing, or is typed.
    Only(&'static [&'static str]),
    /// Whatever it does, not this.
    Never(&'static str),
}

use Does::{First, Never, Only};

/// `mod` in a key is Cmd on a Mac and Ctrl elsewhere.
type Row = (&'static [System], Place, &'static str, Does);

#[rustfmt::skip]
const KEYS: &[Row] = &[
    // The line. On Linux and Windows a list of choices is asked first and passes the key on.
    (CTRL, NOTE, "mod-p", First(&["menu::SelectPrevious", "the_line::Open"])),
    (&[Mac], NOTE, "mod-p", First(&["the_line::Open"])),
    (CTRL, READING, "mod-p", First(&["menu::SelectPrevious", "the_line::Open"])),
    (&[Mac], READING, "mod-p", First(&["the_line::Open"])),
    (ALL, FILES, "mod-p", First(&["the_line::Open", "file_finder::Toggle"])),
    (ALL, OUTLINE, "mod-p", First(&["the_line::Open", "file_finder::Toggle"])),
    (ALL, COLLAB, "mod-p", First(&["the_line::Open", "file_finder::Toggle"])),
    (ALL, GIT, "mod-p", First(&["the_line::Open", "file_finder::Toggle"])),
    (ALL, GIT_HISTORY, "mod-p", First(&["the_line::Open", "file_finder::Toggle"])),
    (ALL, THREADS, "mod-p", First(&["the_line::Open", "file_finder::Toggle"])),
    (ALL, FINDER, "mod-p", First(&["the_line::Open"])),
    (ALL, THE_LINE, "mod-p", First(&["the_line::Open"])),
    (ALL, EVENING, "mod-p", First(&["the_line::Open"])),

    // F9 is the stand in a note and never a breakpoint, also inside a cell of a table.
    (ALL, NOTE, "f9", Only(&["stand::TheStand"])),
    (ALL, QUARTO, "f9", Only(&["stand::TheStand"])),
    (ALL, READING, "f9", Only(&["stand::TheStand"])),
    (ALL, CELL, "f9", Only(&["stand::TheStand"])),

    // A note, written.
    (ALL, NOTE, "mod-e", First(&["markdown::ToggleReadingMode"])),
    (ALL, QUARTO, "mod-e", First(&["markdown::ToggleReadingMode"])),
    (ALL, NOTE, "f7", First(&["markdown::ToggleSheet"])),
    (ALL, QUARTO, "f7", First(&["markdown::ToggleSheet"])),
    (ALL, NOTE, "shift-f7", First(&["markdown::AskMeLater"])),
    (ALL, NOTE, "mod-shift-v", First(&["markdown::OpenPreview"])),
    (ALL, QUARTO, "mod-shift-v", First(&["markdown::OpenPreview"])),
    (ALL, QUARTO, "mod-k v", First(&["markdown::OpenPreviewToTheSide"])),
    // Bold leaves Ctrl+B and Cmd+B to the left side bar.
    (CTRL, NOTE, "alt-b", First(&["markdown::ToggleBold"])),
    (CTRL, QUARTO, "alt-b", First(&["markdown::ToggleBold"])),
    (&[Mac], NOTE, "cmd-ctrl-b", First(&["markdown::ToggleBold"])),
    (&[Mac], QUARTO, "cmd-ctrl-b", First(&["markdown::ToggleBold"])),
    (ALL, NOTE, "mod-b", First(&["workspace::ToggleLeftDock"])),
    (ALL, NOTE, "mod-i", First(&["markdown::ToggleItalic"])),
    (ALL, QUARTO, "mod-i", First(&["markdown::ToggleItalic"])),
    (&[Linux, Mac], NOTE, "mod-alt-1", First(&["markdown::ToggleHeading1"])),
    (&[Linux, Mac], NOTE, "mod-alt-2", First(&["markdown::ToggleHeading2"])),
    (&[Linux, Mac], NOTE, "mod-alt-3", First(&["markdown::ToggleHeading3"])),
    (&[Linux, Mac], NOTE, "mod-alt-4", First(&["markdown::ToggleHeading4"])),
    (&[Linux, Mac], NOTE, "mod-alt-5", First(&["markdown::ToggleHeading5"])),
    (&[Linux, Mac], NOTE, "mod-alt-6", First(&["markdown::ToggleHeading6"])),
    (&[Linux, Mac], NOTE, "mod-alt-0", First(&["markdown::ClearHeading"])),
    // Not on Windows, where Ctrl+Alt is AltGr and types `}` and the like.
    (&[Windows], NOTE, "ctrl-alt-0", Never("markdown::ClearHeading")),
    // Windows ships none: Ctrl+Alt is AltGr there.
    (&[Linux, Mac], NOTE, "mod-alt-c", First(&["citations::InsertCitation"])),
    (&[Linux, Mac], NOTE, "mod-alt-o", First(&["citations::OpenSource"])),
    // On a Mac it is one stroke.
    (CTRL, NOTE, "ctrl-k ctrl-v", First(&["kept_versions::OpenLast"])),
    (&[Mac], NOTE, "cmd-alt-v", First(&["kept_versions::OpenLast"])),

    // Reading. Space shows how a row of a derivation follows, and turns the page where there is
    // no such row.
    (ALL, READING, "space", First(&["study::LookAtRow", "editor::MovePageDown"])),
    (ALL, READING, "shift-space", First(&["editor::MovePageUp"])),
    (ALL, READING, "tab", First(&["study::NextRow"])),
    (ALL, READING, "enter", First(&["study::KeepLook"])),
    (ALL, READING, "?", First(&["asked::AskHere"])),
    (ALL, READING, "alt-left", First(&["pane::GoBack"])),
    (ALL, READING, "alt-right", First(&["pane::GoForward"])),
    (ALL, READING, "mod-e", First(&["markdown::ToggleReadingMode"])),
    (ALL, SELECTION_IN_READING, "mod-c", First(&["markdown::CopyAsMarkdown"])),
    (&[Linux], SELECTION_IN_READING, "ctrl-insert", First(&["markdown::CopyAsMarkdown"])),
    (&[Linux], SELECTION_IN_READING, "copy", First(&["markdown::CopyAsMarkdown"])),

    (ALL, EXAM, "space", First(&["clock::GoOn"])),
    (ALL, EXAM, "down", First(&["clock::NextQuestion"])),
    (ALL, EXAM, "up", First(&["clock::PreviousQuestion"])),
    (ALL, EXAM, "tab", First(&["clock::MineWasDifferent"])),

    (ALL, PAPER, "space", First(&["paper::UncoverNextStep"])),
    (ALL, PAPER, "tab", First(&["paper::MineWentWrong"])),

    (ALL, TWO_VERSIONS, "tab", First(&["two_versions::Switch"])),
    (ALL, TWO_VERSIONS, "shift-tab", First(&["two_versions::Switch"])),
    (ALL, TWO_VERSIONS, "up", First(&["two_versions::Switch"])),
    (ALL, TWO_VERSIONS, "down", First(&["two_versions::Switch"])),
    (ALL, TWO_VERSIONS, "left", First(&["two_versions::Switch"])),
    (ALL, TWO_VERSIONS, "right", First(&["two_versions::Switch"])),
    (ALL, TWO_VERSIONS, "enter", First(&["two_versions::Keep"])),

    (ALL, STAND, "f9", First(&["stand::TheStand"])),
    (ALL, STAND, "space", First(&["stand::GoOn"])),
    (ALL, STAND, "backspace", First(&["stand::GoBack"])),
    (ALL, STAND, "up", First(&["stand::GoBack"])),
    (ALL, STAND, "left", First(&["stand::GoBack"])),
    (ALL, STAND, "tab", First(&["stand::CoverAgain"])),
    (ALL, STAND, "escape", First(&["stand::Close"])),
    // Not for what lies under the stand.
    (ALL, STAND, "enter", Only(&[])),

    (ALL, ASKED, "tab", First(&["asked::NextSign"])),
    (ALL, ASKED, "right", First(&["asked::NextSign"])),
    (ALL, ASKED, "shift-tab", First(&["asked::PreviousSign"])),
    (ALL, ASKED, "left", First(&["asked::PreviousSign"])),
    (ALL, ASKED, "enter", First(&["asked::Confirm"])),
    (ALL, ASKED, "backspace", First(&["asked::Erase"])),
    (ALL, ASKED, "space", First(&["asked::LookThere"])),
    (ALL, ASKED, "escape", First(&["asked::PutAway"])),
    (ALL, ASKED_ANSWERED, "a", First(&["asked::OpenChat"])),

    (ALL, LAMP, "up", First(&["lamp::Lighter"])),
    (ALL, LAMP, "down", First(&["lamp::Darker"])),
    (ALL, LAMP, "enter", First(&["lamp::Keep"])),
    (ALL, LAMP, "escape", First(&["lamp::Dismiss"])),
    (ALL, LAMP, "space", First(&["lamp::ShowPrinted"])),

    // Words that would be lost keep their field.
    (ALL, DRAFT, "mod-e", Only(&[])),
    (ALL, DRAFT, "mod-n", Only(&[])),
    (ALL, DRAFT, "mod-w", Only(&[])),
    (ALL, DRAFT, "mod-p", Only(&[])),
    (ALL, DRAFT, "ctrl-tab", Only(&[])),
    (ALL, DRAFT, "ctrl-shift-tab", Only(&[])),
    (ALL, DRAFT, "f9", Only(&[])),
    (ALL, THE_LINE, "mod-w", Only(&[])),
    (ALL, THE_LINE, "f9", Only(&[])),
    // A worked line: closing the note would lose it, and `?` is punctuation there.
    (ALL, WORKED_LINE, "mod-w", Only(&[])),
    (ALL, WORKED_LINE, "?", Only(&[])),

    // A chat beside a note.
    (ALL, CHAT, "mod-w", First(&["workspace::CloseActiveDock"])),
    (ALL, CHAT, "mod-e", First(&["markdown::ToggleReadingMode"])),
];

/// The keymap that a reader of JetBrains' chooses keeps its own Ctrl+P.
#[rustfmt::skip]
const WITH_JETBRAINS: &[Row] = &[
    (&[Linux, Mac], NOTE, "mod-p", Never("the_line::Open")),
    (&[Linux, Mac], FILES, "mod-p", Never("the_line::Open")),
];

/// Loads the keymaps in the order of the app and says what each row gets instead of its action.
fn wrong(system: System, base: Option<&str>, rows: &[Row], cx: &mut TestAppContext) -> Vec<String> {
    let (folder, default, specific, command) = match system {
        Linux => ("linux", "linux", "specific-overrides", "ctrl"),
        Mac => ("macos", "macos", "specific-overrides-macos", "cmd"),
        Windows => ("", "windows", "specific-overrides", "ctrl"),
    };
    let mut assets = vec![(
        format!("keymaps/default-{default}.json"),
        KeybindSource::Default,
    )];
    if let Some(base) = base {
        assets.push((format!("keymaps/{folder}/{base}.json"), KeybindSource::Base));
    }
    assets.push((format!("keymaps/{specific}.json"), KeybindSource::Default));

    cx.update(|cx| {
        cx.clear_key_bindings();
        for (asset, source) in &assets {
            let mut keys = KeymapFile::load_asset_allow_partial_failure(asset, cx)
                .expect("the keymap is read");
            for key in &mut keys {
                key.set_meta(source.meta());
            }
            cx.bind_keys(keys);
        }
        let keymap = cx.key_bindings();
        let keymap = keymap.borrow();
        rows.iter()
            .filter(|(systems, ..)| systems.contains(&system))
            .filter_map(|(_, place, key, does)| {
                // `Keystroke::parse` takes only what lives as long as the test.
                let key: &'static str = key.replace("mod", command).leak();
                let input = key
                    .split(' ')
                    .map(|key| Keystroke::parse(key).expect("a key"))
                    .collect::<Vec<_>>();
                let stack = place
                    .iter()
                    .map(|context| KeyContext::parse(context).expect("a key context"))
                    .collect::<Vec<_>>();
                let (bindings, pending) = keymap.bindings_for_input(&input, &stack);
                // A later chord that starts like the key makes GPUI hold it back, and a chord
                // is only reached while every stroke before its last is waited for.
                let is_waited_for = (1..input.len())
                    .all(|strokes| keymap.bindings_for_input(&input[..strokes], &stack).1);
                let is_on_time = matches!(does, Never(_)) || (is_waited_for && !pending);
                // A cell matches the bindings of its note too, so an action can be listed twice.
                let mut actions = Vec::new();
                for binding in &bindings {
                    let action = binding.action().name();
                    if !actions.contains(&action) {
                        actions.push(action);
                    }
                }
                let is_right = match does {
                    First(expected) => actions.starts_with(expected),
                    Only(expected) => actions == *expected,
                    Never(action) => !actions.contains(action),
                };
                (!is_right || !is_on_time).then(|| {
                    let under = base
                        .map(|base| format!(" under {base}"))
                        .unwrap_or_default();
                    let inner = place.last().copied().unwrap_or_default();
                    let got = &actions[..actions.len().min(3)];
                    let late = match is_on_time {
                        true => "",
                        false => ", not at once: a chord starts like it or no longer waits",
                    };
                    format!("{system:?}{under}, `{key}` in `{inner}`: {got:?}{late}")
                })
            })
            .collect()
    })
}

#[gpui::test]
fn our_keys_do_what_they_did_on_every_system(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let settings = SettingsStore::test(cx);
        cx.set_global(settings);
    });
    let mut lost = Vec::new();
    for system in [Linux, Mac, Windows] {
        lost.extend(wrong(system, None, KEYS, cx));
    }
    for system in [Linux, Mac] {
        lost.extend(wrong(system, Some("jetbrains"), WITH_JETBRAINS, cx));
    }
    assert!(lost.is_empty(), "\n{}", lost.join("\n"));
}
