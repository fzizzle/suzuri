//! The keys that open the line and the stand, pressed with the real default keymaps over a
//! window, and what then opens.

use std::{path::Path, sync::Arc};

use editor::Editor;
use file_finder::FileFinder;
use gpui::{Entity, Focusable as _, KeyBinding, TestAppContext, VisualTestContext, px, size};
use language::{Language, LanguageConfig};
use markdown_live_preview::reading::{ToggleReadingMode, is_reading};
use multi_buffer::MultiBufferOffset;
use project::Project;
use project_panel::ProjectPanel;
use serde_json::{Value, json};
use settings::{KeybindSource, KeymapFile, SettingsStore};
use util::path;
use workspace::{AppState, MultiWorkspace, Workspace};

use crate::{Open, line::TheLine};

#[derive(Clone, Copy, Debug)]
struct System {
    folder: &'static str,
    keymap: &'static str,
    finds: &'static str,
}

const LINUX: System = System {
    folder: "linux",
    keymap: "keymaps/default-linux.json",
    finds: "ctrl-p",
};
const MACOS: System = System {
    folder: "macos",
    keymap: "keymaps/default-macos.json",
    finds: "cmd-p",
};
const WINDOWS: System = System {
    folder: "windows",
    keymap: "keymaps/default-windows.json",
    finds: "ctrl-p",
};
const SYSTEMS: [System; 2] = [LINUX, MACOS];

const NOTE: &str = "# Kiln\n\nThe wall has two layers.\n\nOne is of brick.\n";

const ROD: &str = "# Rod\n\n## Question\n\nHow far does the end of the rod come down?\n\n\
    ### Step 1: Stress\n\nSpread the force over the section.\n\n### Step 2: End\n\n\
    Every part stretches alike.\n";

struct Desk {
    workspace: Entity<Workspace>,
}

impl Desk {
    /// The files stand in one folder. The keys are the default ones, under `base` if one of
    /// the other keymaps is chosen.
    async fn new<'a>(
        system: System,
        base: Option<&str>,
        files: Value,
        cx: &'a mut TestAppContext,
    ) -> (Self, &'a mut VisualTestContext) {
        Self::with_root(system, base, files, path!("/folder"), cx).await
    }

    async fn with_root<'a>(
        system: System,
        base: Option<&str>,
        files: Value,
        root: &str,
        cx: &'a mut TestAppContext,
    ) -> (Self, &'a mut VisualTestContext) {
        let app_state = cx.update(|cx| {
            zlog::init_test();
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            let state = AppState::test(cx);
            command_palette_hooks::init(cx);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
            markdown_live_preview::init(cx);
            crate::init(cx);
            suzuri_stand::init(cx);
            file_finder::init(cx);
            project_panel::init(cx);
            cx.set_reduce_motion(true);

            let load = |asset: &str, source: KeybindSource, cx: &gpui::App| {
                let mut keys = KeymapFile::load_asset_allow_partial_failure(asset, cx)
                    .expect("the keymap is read");
                for key in &mut keys {
                    key.set_meta(source.meta());
                }
                keys
            };
            let mut keys = load(system.keymap, KeybindSource::Default, cx);
            if let Some(base) = base {
                let asset = format!("keymaps/{}/{base}.json", system.folder);
                keys.extend(load(&asset, KeybindSource::Base, cx));
            }
            cx.bind_keys(keys);
            state
        });
        app_state
            .fs
            .as_fake()
            .insert_tree(path!("/folder"), files)
            .await;
        let project = Project::test(app_state.fs.clone(), [root.as_ref()], cx).await;
        project.read_with(cx, |project, _| {
            project.languages().add(language::markdown_lang());
            project.languages().add(Arc::new(Language::new(
                LanguageConfig {
                    name: "Markdown-Inline".into(),
                    hidden: true,
                    ..LanguageConfig::default()
                },
                Some(tree_sitter_md::INLINE_LANGUAGE.into()),
            )));
        });
        let (root, cx) =
            cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
        let workspace = root.read_with(cx, |root, _| root.workspace().clone());
        cx.simulate_resize(size(px(1200.), px(700.)));
        draw(cx);
        (Self { workspace }, cx)
    }

    async fn open(&self, name: &str, cx: &mut VisualTestContext) -> Entity<Editor> {
        let path = Path::new(path!("/folder")).join(name);
        let item = self
            .workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.open_abs_path(path, workspace::OpenOptions::default(), window, cx)
            })
            .await
            .expect("the file opens");
        draw(cx);
        item.downcast::<Editor>().expect("an editor")
    }

    /// The list of files beside the page, with the keys.
    async fn go_to_the_file_list(&self, cx: &mut VisualTestContext) {
        let workspace = self.workspace.downgrade();
        let list = cx
            .update(|window, cx| {
                window.spawn(cx, async |cx| {
                    ProjectPanel::load(workspace, cx.clone()).await
                })
            })
            .await
            .expect("the list is made");
        self.workspace.update_in(cx, |workspace, window, cx| {
            workspace.add_panel(list, window, cx);
            workspace.toggle_panel_focus::<ProjectPanel>(window, cx);
        });
        draw(cx);
        self.workspace.update_in(cx, |workspace, window, cx| {
            let list = workspace.panel::<ProjectPanel>(cx).expect("the list");
            assert!(list.focus_handle(cx).contains_focused(window, cx));
        });
    }

    fn go_to_the_file_list_again(&self, cx: &mut VisualTestContext) {
        self.workspace.update_in(cx, |workspace, window, cx| {
            workspace.focus_panel::<ProjectPanel>(window, cx);
        });
        draw(cx);
    }

    fn line(&self, cx: &mut VisualTestContext) -> bool {
        self.workspace.read_with(cx, |workspace, cx| {
            workspace.active_modal::<TheLine>(cx).is_some()
        })
    }

    fn finder(&self, cx: &mut VisualTestContext) -> bool {
        self.workspace.read_with(cx, |workspace, cx| {
            workspace.active_modal::<FileFinder>(cx).is_some()
        })
    }

    fn breakpoints(&self, cx: &mut VisualTestContext) -> usize {
        self.workspace.read_with(cx, |workspace, cx| {
            let store = workspace.project().read(cx).breakpoint_store();
            store.read(cx).all_source_breakpoints(cx).len()
        })
    }
}

fn draw(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
}

fn key(keys: &str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(keys);
    draw(cx);
}

fn put_cursor(note: &Entity<Editor>, offset: usize, cx: &mut VisualTestContext) {
    note.update_in(cx, |note, window, cx| {
        note.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([MultiBufferOffset(offset)..MultiBufferOffset(offset)]);
        });
    });
    draw(cx);
}

fn cursor(note: &Entity<Editor>, cx: &mut VisualTestContext) -> usize {
    note.update_in(cx, |note, _, cx| {
        let snapshot = note.display_snapshot(cx);
        note.selections
            .newest::<MultiBufferOffset>(&snapshot)
            .head()
            .0
    })
}

fn text(note: &Entity<Editor>, cx: &mut VisualTestContext) -> String {
    note.read_with(cx, |note, cx| note.buffer().read(cx).snapshot(cx).text())
}

fn notes() -> Value {
    json!({ "Kiln.md": NOTE, "Rod.md": ROD, "Beams.md": "# Beams\n" })
}

fn code() -> Value {
    json!({ "main.rs": "fn main() {}\n", "lib.rs": "", "README.md": "# A program\n" })
}

#[gpui::test]
async fn the_key_opens_the_line_in_a_note_and_closes_it_again(cx: &mut TestAppContext) {
    for system in SYSTEMS {
        let (desk, cx) = Desk::new(system, None, notes(), cx).await;
        let note = desk.open("Kiln.md", cx).await;
        put_cursor(&note, 8, cx);

        key(system.finds, cx);
        assert!(desk.line(cx) && !desk.finder(cx), "{system:?}");
        key(system.finds, cx);
        assert!(!desk.line(cx) && !desk.finder(cx), "{system:?}");
        assert_eq!(text(&note, cx), NOTE);
        assert_eq!(cursor(&note, cx), 8);
        note.update_in(cx, |note, window, cx| {
            assert!(note.focus_handle(cx).is_focused(window));
        });

        cx.dispatch_action(ToggleReadingMode);
        draw(cx);
        key(system.finds, cx);
        assert!(desk.line(cx) && !desk.finder(cx), "reading, {system:?}");
        key(system.finds, cx);
        assert!(!desk.line(cx) && !desk.finder(cx), "reading, {system:?}");
        note.read_with(cx, |note, _| assert!(is_reading(note)));
    }
}

#[gpui::test]
async fn the_key_opens_the_line_from_the_list_of_files(cx: &mut TestAppContext) {
    for system in SYSTEMS {
        let (desk, cx) = Desk::new(system, None, notes(), cx).await;
        key(system.finds, cx);
        assert!(desk.line(cx), "with nothing open, {system:?}");
        key(system.finds, cx);

        desk.go_to_the_file_list(cx).await;
        key(system.finds, cx);
        assert!(desk.line(cx) && !desk.finder(cx), "{system:?}");
        key(system.finds, cx);
        assert!(!desk.line(cx) && !desk.finder(cx), "{system:?}");
    }
}

#[gpui::test]
async fn in_a_folder_of_code_the_key_finds_files(cx: &mut TestAppContext) {
    for system in SYSTEMS {
        let (desk, cx) = Desk::new(system, None, code(), cx).await;
        key(system.finds, cx);
        assert!(
            desk.finder(cx) && !desk.line(cx),
            "nothing open, {system:?}"
        );
        key("escape", cx);

        desk.open("main.rs", cx).await;
        key(system.finds, cx);
        assert!(desk.finder(cx) && !desk.line(cx), "code, {system:?}");
        key("escape", cx);

        // The command opens the line anywhere, and the key closes it.
        cx.dispatch_action(Open::default());
        draw(cx);
        assert!(desk.line(cx), "{system:?}");
        key(system.finds, cx);
        assert!(!desk.line(cx) && !desk.finder(cx), "{system:?}");

        desk.go_to_the_file_list(cx).await;
        key(system.finds, cx);
        assert!(
            desk.finder(cx) && !desk.line(cx),
            "from the list, {system:?}"
        );
        key("escape", cx);

        desk.open("README.md", cx).await;
        key(system.finds, cx);
        assert!(desk.line(cx) && !desk.finder(cx), "a note, {system:?}");
        key(system.finds, cx);
        assert!(!desk.line(cx), "{system:?}");
    }
}

#[gpui::test]
async fn the_key_opens_the_line_over_the_file_finder(cx: &mut TestAppContext) {
    for system in [LINUX, MACOS, WINDOWS] {
        let (desk, cx) = Desk::new(system, None, notes(), cx).await;
        desk.open("Kiln.md", cx).await;
        cx.dispatch_action(workspace::ToggleFileFinder::default());
        draw(cx);
        assert!(desk.finder(cx), "{system:?}");
        key(system.finds, cx);
        assert!(desk.line(cx) && !desk.finder(cx), "{system:?}");
    }
}

#[gpui::test]
async fn in_emacs_mode_ctrl_p_still_moves_up(cx: &mut TestAppContext) {
    for system in SYSTEMS {
        let (desk, cx) = Desk::new(system, Some("emacs"), notes(), cx).await;
        let note = desk.open("Kiln.md", cx).await;
        put_cursor(&note, 8, cx);
        key("ctrl-p", cx);
        assert!(cursor(&note, cx) < 8, "it moved up, {system:?}");
        assert!(!desk.line(cx) && !desk.finder(cx), "{system:?}");
        // Also where there is nothing above.
        put_cursor(&note, 0, cx);
        key("ctrl-p", cx);
        assert!(!desk.line(cx) && !desk.finder(cx), "{system:?}");
    }
}

#[gpui::test]
async fn the_other_keymaps_keep_their_key(cx: &mut TestAppContext) {
    let keymaps = [
        (LINUX, "atom"),
        (LINUX, "emacs"),
        (LINUX, "jetbrains"),
        (LINUX, "sublime_text"),
        (MACOS, "atom"),
        (MACOS, "emacs"),
        (MACOS, "jetbrains"),
        (MACOS, "sublime_text"),
        (MACOS, "textmate"),
    ];
    for (system, base) in keymaps {
        let (desk, cx) = Desk::new(system, Some(base), notes(), cx).await;
        desk.go_to_the_file_list(cx).await;
        key(system.finds, cx);
        assert!(desk.finder(cx) && !desk.line(cx), "{base}, {system:?}");
    }
}

#[gpui::test]
async fn f9_opens_the_stand_in_a_note_and_never_sets_a_breakpoint(cx: &mut TestAppContext) {
    for system in SYSTEMS {
        let mut files = notes();
        files["main.rs"] = json!("fn main() {}\n");
        let (desk, cx) = Desk::new(system, None, files, cx).await;
        let stand = |cx: &mut VisualTestContext| cx.debug_bounds("stand").is_some();

        let note = desk.open("Rod.md", cx).await;
        // From writing, one press turns the page and opens the stand on it.
        key("f9", cx);
        assert!(stand(cx), "{system:?}");
        key("f9", cx);
        assert!(!stand(cx), "it closes, {system:?}");
        assert_eq!(desk.breakpoints(cx), 0, "{system:?}");
        assert_eq!(text(&note, cx), ROD);

        // The note is read now.
        key("f9", cx);
        assert!(stand(cx), "{system:?}");
        key("f9", cx);
        assert!(!stand(cx), "it closes, {system:?}");
        assert_eq!(desk.breakpoints(cx), 0, "{system:?}");

        // Without steps there is nothing to show, read or written.
        desk.open("Beams.md", cx).await;
        key("f9", cx);
        cx.dispatch_action(ToggleReadingMode);
        draw(cx);
        key("f9", cx);
        assert!(!stand(cx), "{system:?}");
        assert_eq!(desk.breakpoints(cx), 0, "{system:?}");

        cx.dispatch_action(ToggleReadingMode);
        draw(cx);
        desk.open("main.rs", cx).await;
        key("f9", cx);
        assert_eq!(desk.breakpoints(cx), 1, "in code as before, {system:?}");
    }
}

/// What a list of commands writes beside one is the last key that would run it. On Linux the key
/// of the line is not found so, as that of the file finder never was: `menu::SelectPrevious` is
/// first in line for Ctrl+P, and passes it on where there is no list.
#[gpui::test]
async fn the_commands_show_their_keys(cx: &mut TestAppContext) {
    for system in SYSTEMS {
        let (desk, cx) = Desk::new(system, None, notes(), cx).await;
        desk.open("Kiln.md", cx).await;
        cx.dispatch_action(ToggleReadingMode);
        draw(cx);
        let mut shown = |action: &dyn gpui::Action| {
            cx.update(|window, cx| {
                let focus = window.focused(cx).expect("the note has the keys");
                let binding = window.highest_precedence_binding_for_action_in(action, &focus)?;
                Some(binding.keystrokes().first()?.inner().key.clone())
            })
        };
        assert_eq!(shown(&suzuri_stand::TheStand).as_deref(), Some("f9"));
        if system.folder == "macos" {
            assert_eq!(shown(&Open::default()).as_deref(), Some("p"));
        }
    }
}

#[gpui::test]
async fn test_help_tells_the_keys_that_are_set(cx: &mut TestAppContext) {
    for system in SYSTEMS {
        let (desk, cx) = Desk::new(system, None, notes(), cx).await;
        desk.open("Kiln.md", cx).await;
        cx.dispatch_action(ToggleReadingMode);
        draw(cx);

        let key_of = |word: &str, cx: &mut VisualTestContext| {
            let line = desk
                .workspace
                .read_with(cx, |workspace, cx| workspace.active_modal::<TheLine>(cx))
                .expect("the line is open");
            line.read_with(cx, |line, _| {
                line.help_items()
                    .into_iter()
                    .find(|item| item.word == word)
                    .and_then(|item| item.key)
            })
        };

        cx.dispatch_action(Open::default());
        draw(cx);
        cx.simulate_input("?");
        draw(cx);

        assert_eq!(key_of("stand", cx).as_deref(), Some("F9"), "{system:?}");
        let is_mac = cx.update(|_, cx| cx.platform_info().is_mac());
        let expected_read = match (system.folder, is_mac) {
            ("macos", true) => "Cmd+E",
            ("macos", false) => "Super+E",
            _ => "Ctrl+E",
        };
        assert_eq!(
            key_of("read", cx).as_deref(),
            Some(expected_read),
            "{system:?}"
        );
        let expected_new = match (system.folder, is_mac) {
            ("macos", true) => "Cmd+N",
            ("macos", false) => "Super+N",
            _ => "Ctrl+N",
        };
        assert_eq!(
            key_of("new note", cx).as_deref(),
            Some(expected_new),
            "{system:?}"
        );
        // And `key_text` for the target system spells it with Cmd on Mac and Ctrl on Linux.
        let read_binding = cx.update(|window, cx| {
            let note = desk
                .workspace
                .read(cx)
                .active_item_as::<Editor>(cx)
                .expect("a note");
            window
                .highest_precedence_binding_for_action_in(
                    &ToggleReadingMode,
                    &note.focus_handle(cx),
                )
                .expect("reading binding")
        });
        assert_eq!(
            crate::help::key_text(&read_binding, system.folder == "macos"),
            if system.folder == "macos" {
                "Cmd+E"
            } else {
                "Ctrl+E"
            }
        );

        key("escape", cx);
        cx.update(|_, cx| {
            cx.bind_keys([KeyBinding::new(
                "f10",
                suzuri_stand::TheStand,
                Some("Editor && extension == md"),
            )]);
        });
        draw(cx);

        cx.dispatch_action(Open::default());
        draw(cx);
        cx.simulate_input("?");
        draw(cx);
        assert_eq!(key_of("stand", cx).as_deref(), Some("F10"), "{system:?}");
        key("escape", cx);
    }
}

#[gpui::test]
async fn study_keys_keep_a_query_until_it_is_dismissed(cx: &mut TestAppContext) {
    let windows = System {
        folder: "windows",
        keymap: "keymaps/default-windows.json",
        finds: "ctrl-p",
    };
    for system in [LINUX, windows, MACOS] {
        let (desk, cx) = Desk::new(system, None, notes(), cx).await;
        desk.open("Kiln.md", cx).await;
        key(system.finds, cx);
        key("a b", cx);
        let keys = if system.finds == "cmd-p" {
            ["cmd-e", "cmd-n", "cmd-w", "ctrl-tab", "f9", "cmd-p"]
        } else {
            ["ctrl-e", "ctrl-n", "ctrl-w", "ctrl-tab", "f9", "ctrl-p"]
        };
        for press in keys {
            key(press, cx);
            assert!(desk.line(cx) && !desk.finder(cx), "{system:?} {press}");
        }
        cx.dispatch_action(editor::actions::SelectAll);
        cx.dispatch_action(editor::actions::Copy);
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some("ab"),
            "{system:?}"
        );
        key("escape", cx);
        assert!(!desk.line(cx));
    }
}

/// They are done to the note that is open, whatever is chosen in the list of files.
#[gpui::test]
async fn the_open_note_is_renamed_and_deleted_from_the_line(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(LINUX, None, notes(), cx).await;
    desk.go_to_the_file_list(cx).await;
    desk.open("Kiln.md", cx).await;
    desk.go_to_the_file_list_again(cx);
    key("end", cx);
    desk.workspace.update_in(cx, |workspace, window, cx| {
        let pane = workspace.active_pane().clone();
        window.focus(&pane.focus_handle(cx), cx);
    });
    draw(cx);
    let is_there = |name: &str, cx: &mut VisualTestContext| {
        desk.workspace.read_with(cx, |workspace, cx| {
            let project = workspace.project().read(cx);
            let folder = project.worktrees(cx).next().expect("the folder").read(cx);
            let name = util::rel_path::rel_path(name);
            folder.entry_for_path(name).is_some()
        })
    };
    let ask = |word: &str, cx: &mut VisualTestContext| {
        key(LINUX.finds, cx);
        cx.simulate_input(word);
        draw(cx);
        key("enter", cx);
        assert!(!desk.line(cx), "{word}");
    };

    ask("rename", cx);
    cx.simulate_input("Oven");
    key("enter", cx);
    assert!(is_there("Oven.md", cx) && !is_there("Kiln.md", cx));
    assert!(is_there("Rod.md", cx) && is_there("Beams.md", cx));

    desk.open("Oven.md", cx).await;
    for (answer, is_kept) in [("Cancel", true), ("Trash", false)] {
        ask("delete", cx);
        let (question, _) = cx.pending_prompt().expect("it is asked first");
        assert!(question.contains("Oven.md"), "{question}");
        assert!(is_there("Oven.md", cx));
        cx.simulate_prompt_answer(answer);
        draw(cx);
        assert_eq!(is_there("Oven.md", cx), is_kept, "{answer}");
        assert!(is_there("Rod.md", cx) && is_there("Beams.md", cx));
    }
}

fn file_command(word: &str, cx: &mut VisualTestContext) {
    key(LINUX.finds, cx);
    cx.simulate_input(word);
    draw(cx);
    key("enter", cx);
}

fn rename_to(name: &str, cx: &mut VisualTestContext) {
    file_command("rename", cx);
    key("ctrl-a", cx);
    cx.simulate_input(name);
    key("enter", cx);
}

#[gpui::test]
async fn line_file_rename_with_edit_and_case_change(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(LINUX, None, notes(), cx).await;
    desk.go_to_the_file_list(cx).await;
    let note = desk.open("Kiln.md", cx).await;
    note.update_in(cx, |note, window, cx| note.insert("New words.", window, cx));
    let fs = desk.workspace.read_with(cx, |workspace, cx| {
        workspace.project().read(cx).fs().clone()
    });
    rename_to("kiln", cx);
    assert!(text(&note, cx).contains("New words."));
    assert!(fs.is_file(Path::new(path!("/folder/kiln.md"))).await);
    assert!(!fs.is_file(Path::new(path!("/folder/Kiln.md"))).await);
    assert_eq!(
        fs.load(Path::new(path!("/folder/Rod.md"))).await.unwrap(),
        ROD
    );
}

#[gpui::test]
async fn line_file_rename_cannot_replace_the_other_note(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(LINUX, None, notes(), cx).await;
    desk.go_to_the_file_list(cx).await;
    let note = desk.open("Kiln.md", cx).await;
    let fs = desk.workspace.read_with(cx, |workspace, cx| {
        workspace.project().read(cx).fs().clone()
    });
    rename_to("Rod", cx);
    assert_eq!(
        fs.load(Path::new(path!("/folder/Rod.md"))).await.unwrap(),
        ROD
    );
    assert_eq!(
        fs.load(Path::new(path!("/folder/Kiln.md"))).await.unwrap(),
        NOTE
    );
    assert_eq!(text(&note, cx), NOTE);
}

#[gpui::test]
async fn line_file_rename_with_parent_components(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(LINUX, None, notes(), cx).await;
    desk.go_to_the_file_list(cx).await;
    desk.open("Kiln.md", cx).await;
    let fs = desk.workspace.read_with(cx, |workspace, cx| {
        workspace.project().read(cx).fs().clone()
    });
    rename_to("../Rod.md", cx);
    assert_eq!(
        fs.load(Path::new(path!("/folder/Kiln.md"))).await.unwrap(),
        NOTE
    );
    assert_eq!(
        fs.load(Path::new(path!("/folder/Rod.md"))).await.unwrap(),
        ROD
    );
}

#[gpui::test]
async fn line_file_does_not_trash_the_marked_note_for_an_unsaved_one(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(LINUX, None, notes(), cx).await;
    desk.go_to_the_file_list(cx).await;
    desk.open("Rod.md", cx).await;
    desk.workspace.update_in(cx, |workspace, window, cx| {
        Editor::new_file(workspace, &workspace::NewFile, window, cx)
    });
    draw(cx);
    cx.simulate_input("New words.");
    draw(cx);
    file_command("delete", cx);
    assert!(!cx.has_pending_prompt());
    let note = desk.workspace.read_with(cx, |workspace, cx| {
        workspace.active_item_as::<Editor>(cx).unwrap()
    });
    let before = text(&note, cx);
    file_command("rename", cx);
    assert!(desk.line(cx));
    key("ctrl-a", cx);
    cx.simulate_input("Bridge");
    draw(cx);
    assert_eq!(text(&note, cx), before);
    let fs = desk.workspace.read_with(cx, |workspace, cx| {
        workspace.project().read(cx).fs().clone()
    });
    assert_eq!(
        fs.load(Path::new(path!("/folder/Rod.md"))).await.unwrap(),
        ROD
    );
}

#[gpui::test]
async fn line_file_rename_outside_the_open_folder(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(LINUX, None, notes(), cx).await;
    desk.go_to_the_file_list(cx).await;
    let fs = desk.workspace.read_with(cx, |workspace, cx| {
        workspace.project().read(cx).fs().clone()
    });
    fs.as_fake()
        .insert_tree(path!("/outside"), json!({"Bar.md": NOTE}))
        .await;
    let note = desk.open(path!("/outside/Bar.md"), cx).await;
    file_command("rename", cx);
    assert!(
        desk.line(cx),
        "keep the explanation and the keys in the line"
    );
    key("ctrl-a", cx);
    cx.simulate_input("Bridge");
    draw(cx);
    assert_eq!(text(&note, cx), NOTE);
    assert!(!fs.is_file(Path::new(path!("/folder/Bridge.md"))).await);
    assert!(fs.is_file(Path::new(path!("/outside/Bar.md"))).await);
}

#[gpui::test]
async fn line_file_rename_never_turns_an_absolute_path_into_a_relative_one(
    cx: &mut TestAppContext,
) {
    let (desk, cx) = Desk::new(LINUX, None, notes(), cx).await;
    desk.go_to_the_file_list(cx).await;
    desk.open("Kiln.md", cx).await;
    let fs = desk.workspace.read_with(cx, |workspace, cx| {
        workspace.project().read(cx).fs().clone()
    });
    rename_to("/elsewhere/Oven.md", cx);
    assert!(
        !fs.is_file(Path::new(path!("/folder/elsewhere/Oven.md")))
            .await
    );
    assert_eq!(
        fs.load(Path::new(path!("/folder/Kiln.md"))).await.unwrap(),
        NOTE
    );
}

#[gpui::test]
async fn line_file_trash_asks_about_the_changed_page(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(LINUX, None, notes(), cx).await;
    desk.go_to_the_file_list(cx).await;
    let note = desk.open("Kiln.md", cx).await;
    note.update_in(cx, |note, window, cx| note.insert("New words.", window, cx));
    file_command("delete", cx);
    let (question, _) = cx.pending_prompt().expect("a question");
    assert!(
        question.contains("Kiln.md") && question.contains("unsaved"),
        "{question}"
    );
    cx.simulate_prompt_answer("Cancel");
    draw(cx);
    assert!(text(&note, cx).contains("New words."));
    let fs = desk.workspace.read_with(cx, |workspace, cx| {
        workspace.project().read(cx).fs().clone()
    });
    assert!(fs.is_file(Path::new(path!("/folder/Kiln.md"))).await);
}

#[gpui::test]
async fn line_file_trash_does_not_discard_words_written_after_the_question(
    cx: &mut TestAppContext,
) {
    let (desk, cx) = Desk::new(LINUX, None, notes(), cx).await;
    desk.go_to_the_file_list(cx).await;
    let note = desk.open("Kiln.md", cx).await;
    file_command("delete", cx);
    assert!(cx.has_pending_prompt());
    note.update_in(cx, |note, window, cx| note.insert("New words.", window, cx));
    cx.simulate_prompt_answer("Trash");
    draw(cx);
    let fs = desk.workspace.read_with(cx, |workspace, cx| {
        workspace.project().read(cx).fs().clone()
    });
    assert!(fs.is_file(Path::new(path!("/folder/Kiln.md"))).await);
    assert!(
        desk.workspace
            .read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx)
                == Some(note.clone()))
    );
    assert!(text(&note, cx).contains("New words."));
}

#[gpui::test]
async fn line_file_opened_by_itself(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::with_root(LINUX, None, notes(), path!("/folder/Kiln.md"), cx).await;
    desk.go_to_the_file_list(cx).await;
    let note = desk.open("Kiln.md", cx).await;
    let fs = desk.workspace.read_with(cx, |workspace, cx| {
        workspace.project().read(cx).fs().clone()
    });
    file_command("delete", cx);
    assert!(!cx.has_pending_prompt());
    assert!(fs.is_file(Path::new(path!("/folder/Kiln.md"))).await);
    file_command("rename", cx);
    let refused = desk.line(cx);
    key("ctrl-a", cx);
    cx.simulate_input("Oven");
    if !refused {
        key("enter", cx);
    }
    assert_eq!(text(&note, cx), NOTE);
    let name = if refused {
        path!("/folder/Kiln.md")
    } else {
        path!("/folder/Oven.md")
    };
    assert!(fs.is_file(Path::new(name)).await);
}

#[gpui::test]
async fn line_file_trash_does_not_apply_to_a_later_save(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(LINUX, None, notes(), cx).await;
    desk.go_to_the_file_list(cx).await;
    let note = desk.open("Kiln.md", cx).await;
    file_command("delete", cx);
    assert!(cx.has_pending_prompt());
    note.update_in(cx, |note, window, cx| note.insert("New words.", window, cx));
    desk.workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.save_active_item(workspace::SaveIntent::Save, window, cx)
        })
        .await
        .unwrap();
    draw(cx);
    let fs = desk.workspace.read_with(cx, |workspace, cx| {
        workspace.project().read(cx).fs().clone()
    });
    let path = Path::new(path!("/folder/Kiln.md"));
    assert!(fs.load(path).await.unwrap().contains("New words."));
    cx.simulate_prompt_answer("Trash");
    draw(cx);
    assert!(fs.is_file(path).await);
    assert!(fs.load(path).await.unwrap().contains("New words."));
}

#[gpui::test]
async fn line_file_rename_before_the_file_list_is_ready(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(LINUX, None, notes(), cx).await;
    let note = desk.open("Kiln.md", cx).await;
    rename_to("Bridge", cx);
    assert_eq!(text(&note, cx), NOTE);
}

#[gpui::test]
#[cfg(unix)]
async fn line_file_rename_in_a_relative_folder(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(LINUX, None, notes(), cx).await;
    desk.go_to_the_file_list(cx).await;
    let note = desk.open("Kiln.md", cx).await;
    rename_to("Week/Beam: shear", cx);
    let fs = desk.workspace.read_with(cx, |workspace, cx| {
        workspace.project().read(cx).fs().clone()
    });
    assert_eq!(
        fs.load(Path::new("/folder/Week/Beam: shear.md"))
            .await
            .unwrap(),
        NOTE
    );
    assert_eq!(text(&note, cx), NOTE);
}

#[gpui::test]
async fn line_file_rename_when_the_note_vanishes_before_enter(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(LINUX, None, notes(), cx).await;
    desk.go_to_the_file_list(cx).await;
    let note = desk.open("Kiln.md", cx).await;
    key(LINUX.finds, cx);
    cx.simulate_input("rename");
    draw(cx);
    let fs = desk.workspace.read_with(cx, |workspace, cx| {
        workspace.project().read(cx).fs().clone()
    });
    fs.remove_file(Path::new(path!("/folder/Kiln.md")), Default::default())
        .await
        .unwrap();
    draw(cx);
    key("enter", cx);
    key("ctrl-a", cx);
    cx.simulate_input("Bridge");
    draw(cx);
    assert_eq!(text(&note, cx), NOTE);
    assert!(desk.line(cx));
}

#[gpui::test]
async fn study_move_from_the_line(cx: &mut TestAppContext) {
    let mut files = notes();
    files["Kiln.study"] = json!("The list");
    let (desk, cx) = Desk::new(LINUX, None, files, cx).await;
    desk.go_to_the_file_list(cx).await;
    desk.open("Kiln.md", cx).await;
    rename_to("Oven", cx);
    let fs = desk.workspace.read_with(cx, |workspace, cx| {
        workspace.project().read(cx).fs().clone()
    });
    assert_eq!(
        fs.load(Path::new(path!("/folder/Oven.md"))).await.unwrap(),
        NOTE
    );
    assert_eq!(
        fs.load(Path::new(path!("/folder/Oven.study")))
            .await
            .unwrap(),
        "The list"
    );
    assert!(!fs.is_file(Path::new(path!("/folder/Kiln.study"))).await);
}

#[gpui::test]
async fn restoring_tabs_is_not_a_visit(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(LINUX, None, notes(), cx).await;
    let reader = desk.workspace.update(cx, |workspace, cx| {
        workspace.set_restoring_workspace(true);
        crate::reader::reader_of(workspace.project(), cx)
    });
    desk.open("Rod.md", cx).await;
    desk.open("Kiln.md", cx).await;
    desk.workspace
        .update(cx, |workspace, _| workspace.set_restoring_workspace(false));
    assert!(reader.read_with(cx, |reader, _| reader.visited().is_empty()));
    desk.open("Beams.md", cx).await;
    assert_eq!(reader.read_with(cx, |reader, _| reader.visited().len()), 1);
}

#[gpui::test]
async fn first_save_when_renaming_from_the_line(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(LINUX, None, notes(), cx).await;
    desk.go_to_the_file_list(cx).await;
    let note = desk.open("Pond.md", cx).await;
    let fs = desk.workspace.read_with(cx, |workspace, cx| {
        workspace.project().read(cx).fs().clone()
    });
    let words = "An island.  \nOne tree.";
    note.update_in(cx, |note, window, cx| note.insert(words, window, cx));
    assert!(!fs.is_file(Path::new(path!("/folder/Pond.md"))).await);
    fs.write(Path::new(path!("/folder/Pond.study")), b"{}")
        .await
        .unwrap();
    draw(cx);
    rename_to("Island", cx);
    assert!(text(&note, cx).contains("An island."));
    let saved = fs
        .load(Path::new(path!("/folder/Island.md")))
        .await
        .unwrap();
    assert_eq!(saved, words);
    assert_eq!(text(&note, cx), words);
    assert_eq!(
        fs.load(Path::new(path!("/folder/Island.study")))
            .await
            .unwrap(),
        "{}"
    );
    assert!(!fs.is_file(Path::new(path!("/folder/Pond.md"))).await);
    assert!(!fs.is_file(Path::new(path!("/folder/Pond.study"))).await);
}
