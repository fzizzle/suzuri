//! SUZURI: A page opened with Ctrl+N in a folder of notes is a note from its first letter: written
//! in Markdown, and called what its first line says. Zed opens plain text there, whose name keeps
//! the marks of a heading and has no ending. What happens to a name typed without an ending is in
//! `note_ending.rs` of the workspace.

use std::{future::Future, sync::Arc};

use gpui::{App, AsyncApp, Entity, SharedString};
use language::{Buffer, Language};
use project::Project;
use util::ResultExt as _;

use crate::Editor;

const MARKDOWN: &str = "Markdown";
const ENDING: &str = "md";

/// The language of a new page. Without one it is chosen as Zed does.
pub(crate) fn language_of_new_page(
    project: &Entity<Project>,
    cx: &App,
) -> impl Future<Output = Option<Arc<Language>>> + use<> {
    let project = project.read(cx);
    let markdown = suzuri_notes::is_folder_of_notes(project, cx)
        .then(|| project.languages().language_for_name(MARKDOWN));
    async move { markdown?.await.log_err() }
}

pub(crate) fn set_language(
    page: &Entity<Buffer>,
    language: Option<Arc<Language>>,
    cx: &mut AsyncApp,
) {
    if let Some(language) = language {
        page.update(cx, |page, cx| {
            // Nothing is left to find out from what is written.
            page.set_content_language_detection_enabled(false);
            page.set_language(Some(language), cx);
        });
    }
}

/// What a note that was never saved is called when it is.
pub(crate) fn suggested_filename(editor: &Editor, cx: &App) -> Option<SharedString> {
    let buffer = editor.buffer.read(cx).as_singleton()?.read(cx);
    let is_note = buffer.file().is_none()
        && buffer
            .language()
            .is_some_and(|language| language.name().as_ref() == MARKDOWN);
    if !is_note || !suzuri_notes::is_folder_of_notes(editor.project.as_ref()?.read(cx), cx) {
        return None;
    }
    let first_line = buffer
        .chars_at(0)
        .skip_while(|character| character.is_whitespace())
        .take_while(|character| *character != '\n')
        .take(500)
        .collect::<String>();
    let name = suzuri_notes::name_from_line(&first_line);
    let name = name.as_deref().unwrap_or("untitled");
    Some(format!("{name}.{ENDING}").into())
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::editor_tests::init_test;
    use fs::{FakeFs, Fs as _};
    use gpui::{TestAppContext, VisualTestContext};
    use language::PLAIN_TEXT;
    use serde_json::{Value, json};
    use util::path;
    use workspace::{Item, MultiWorkspace, SaveIntent, SplitDirection, Workspace};

    async fn open_folder(
        folder: Value,
        cx: &mut TestAppContext,
    ) -> (Arc<FakeFs>, Entity<Workspace>, VisualTestContext) {
        init_test(cx, |_| {});
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(path!("/folder"), folder).await;
        let project = Project::test(fs.clone(), [Path::new(path!("/folder"))], cx).await;
        project.update(cx, |project, _| {
            project.languages().add(language::markdown_lang());
        });
        let (multi_workspace, cx) =
            cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
        let workspace = multi_workspace.read_with(cx, |multi, _| multi.workspace().clone());
        (fs, workspace, cx.clone())
    }

    /// Ctrl+N, then `text`.
    fn write(
        workspace: &Entity<Workspace>,
        text: &str,
        cx: &mut VisualTestContext,
    ) -> Entity<Editor> {
        workspace.update_in(cx, |workspace, window, cx| {
            Editor::new_file(workspace, &workspace::NewFile, window, cx);
        });
        cx.run_until_parked();
        let editor = active_editor(workspace, cx);
        editor.update_in(cx, |editor, window, cx| editor.insert(text, window, cx));
        editor
    }

    fn active_editor(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<Editor> {
        workspace.update(cx, |workspace, cx| {
            workspace.active_item_as::<Editor>(cx).unwrap()
        })
    }

    /// Saves the active page as `name`, and answers what is asked then.
    async fn save_as(
        workspace: &Entity<Workspace>,
        name: &str,
        answer: Option<&str>,
        cx: &mut VisualTestContext,
    ) {
        save(SaveIntent::Save, workspace, name, answer, cx).await;
    }

    async fn save(
        intent: SaveIntent,
        workspace: &Entity<Workspace>,
        name: &str,
        answer: Option<&str>,
        cx: &mut VisualTestContext,
    ) {
        let save = workspace.update_in(cx, |workspace, window, cx| {
            workspace.save_active_item(intent, window, cx)
        });
        cx.run_until_parked();
        let path = PathBuf::from(path!("/folder")).join(name);
        cx.simulate_new_path_selection(|_| Some(path));
        cx.run_until_parked();
        assert_eq!(cx.has_pending_prompt(), answer.is_some(), "{name}");
        if let Some(answer) = answer {
            cx.simulate_prompt_answer(answer);
        }
        save.await.unwrap();
        cx.run_until_parked();
    }

    /// Without the line break that saving puts at the end.
    async fn on_disk(fs: &FakeFs, name: &str) -> Option<String> {
        let text = fs.load(&Path::new(path!("/folder")).join(name)).await;
        Some(text.ok()?.trim_end().to_string())
    }

    #[gpui::test]
    async fn test_a_new_page_among_notes_is_a_note(cx: &mut TestAppContext) {
        let (fs, workspace, mut cx) = open_folder(json!({ "L05.md": "old" }), cx).await;
        let cx = &mut cx;
        let page = write(&workspace, "", cx);
        page.read_with(cx, |page, cx| {
            let page = page.buffer.read(cx).as_singleton().unwrap().read(cx);
            assert_eq!(page.language().unwrap().name().as_ref(), MARKDOWN);
            assert!(!page.content_language_detection_enabled());
        });
        for (text, name) in [
            ("", "untitled.md"),
            ("---", "untitled.md"),
            (
                "\n# Gauss points: 1/2\n\nFormula $x^2$ here",
                "Gauss points 1 2.md",
            ),
        ] {
            page.update_in(cx, |page, window, cx| page.set_text(text, window, cx));
            page.read_with(cx, |page, cx| {
                assert_eq!(Item::suggested_filename(page, cx).as_ref(), name);
            });
        }

        // The other way to a new page, beside this one.
        workspace.update_in(cx, |workspace, window, cx| {
            Editor::new_file_split(
                workspace,
                &workspace::NewFileSplit(SplitDirection::Right),
                window,
                cx,
            );
        });
        cx.run_until_parked();
        let beside = active_editor(&workspace, cx);
        assert_ne!(beside, page);
        beside.read_with(cx, |page, cx| {
            assert_eq!(Item::suggested_filename(page, cx).as_ref(), "untitled.md");
        });

        beside.update_in(cx, |page, window, cx| page.set_text("words", window, cx));
        save_as(&workspace, "plain name", None, cx).await;
        assert_eq!(on_disk(&fs, "plain name.md").await.unwrap(), "words");
        assert!(on_disk(&fs, "plain name").await.is_none());
    }

    #[gpui::test]
    async fn test_a_name_without_an_ending_takes_no_note_away(cx: &mut TestAppContext) {
        let (fs, workspace, mut cx) = open_folder(
            json!({ "L05.md": "old", "L05 2.md": "older", "L07.md": "old", "README": "old" }),
            cx,
        )
        .await;
        let cx = &mut cx;

        let page = write(&workspace, "new", cx);
        save_as(&workspace, "L05", Some("Cancel"), cx).await;
        assert!(page.read_with(cx, |page, cx| page.is_dirty(cx)));
        assert_eq!(on_disk(&fs, "L05.md").await.unwrap(), "old");
        assert!(on_disk(&fs, "L05").await.is_none());

        save_as(&workspace, "L05", Some("Keep both"), cx).await;
        assert_eq!(on_disk(&fs, "L05.md").await.unwrap(), "old");
        assert_eq!(on_disk(&fs, "L05 2.md").await.unwrap(), "older");
        assert_eq!(on_disk(&fs, "L05 3.md").await.unwrap(), "new");

        write(&workspace, "newer", cx);
        save_as(&workspace, "L07", Some("Replace"), cx).await;
        assert_eq!(on_disk(&fs, "L07.md").await.unwrap(), "newer");

        // The dialog has asked about these two names already.
        write(&workspace, "newest", cx);
        save_as(&workspace, "README", None, cx).await;
        assert_eq!(on_disk(&fs, "README").await.unwrap(), "newest");
        write(&workspace, "newest", cx);
        save_as(&workspace, "L05.md", None, cx).await;
        assert_eq!(on_disk(&fs, "L05.md").await.unwrap(), "newest");
    }

    async fn open(
        workspace: &Entity<Workspace>,
        name: &str,
        cx: &mut VisualTestContext,
    ) -> Entity<Editor> {
        let opened = workspace.update_in(cx, |workspace, window, cx| {
            let path = Path::new(path!("/folder")).join(name);
            let path = workspace.project().read(cx).find_project_path(path, cx);
            workspace.open_path(path.unwrap(), None, true, window, cx)
        });
        opened.await.unwrap();
        active_editor(workspace, cx)
    }

    /// A note made in the finder is not on the disk before it is saved. Its tab was closed, with
    /// what was in it, when another page was saved under its name.
    #[gpui::test]
    async fn test_the_name_of_an_unsaved_note_leaves_it_there(cx: &mut TestAppContext) {
        let (fs, workspace, mut cx) = open_folder(json!({ "L05.md": "old" }), cx).await;
        let cx = &mut cx;
        let unsaved = open(&workspace, "L06.md", cx).await;
        unsaved.update_in(cx, |note, window, cx| note.insert("unsaved", window, cx));

        for (typed, name) in [("L06", "L06 2.md"), ("L06.md", "L06 3.md")] {
            write(&workspace, typed, cx);
            save_as(&workspace, typed, Some("Keep both"), cx).await;
            assert_eq!(on_disk(&fs, name).await.unwrap(), typed);
        }
        assert!(on_disk(&fs, "L06.md").await.is_none());
        workspace.update(cx, |workspace, cx| {
            assert!(
                workspace
                    .items_of_type::<Editor>(cx)
                    .any(|item| item == unsaved)
            );
        });
        assert_eq!(unsaved.read_with(cx, |note, cx| note.text(cx)), "unsaved");
    }

    /// Its tab was closed as the one that is replaced.
    #[gpui::test]
    async fn test_a_note_saved_under_its_own_name_stays_open(cx: &mut TestAppContext) {
        let (fs, workspace, mut cx) = open_folder(json!({ "L05.md": "" }), cx).await;
        let cx = &mut cx;
        for (name, typed, answer) in [
            ("L05.md", "L05.md", None),
            ("L05.md", "L05", Some("Replace")),
            // This one was never saved, and is not in its own way.
            ("L06.md", "L06.md", None),
        ] {
            let note = open(&workspace, name, cx).await;
            note.update_in(cx, |note, window, cx| note.set_text(typed, window, cx));
            save(SaveIntent::SaveAs, &workspace, typed, answer, cx).await;
            assert_eq!(on_disk(&fs, name).await.unwrap(), typed);
            assert_eq!(active_editor(&workspace, cx), note, "{name} as {typed}");
        }
    }

    #[gpui::test]
    async fn test_a_new_page_among_code_stays_as_it_was(cx: &mut TestAppContext) {
        let (fs, workspace, mut cx) = open_folder(json!({ "main.rs": "" }), cx).await;
        let cx = &mut cx;
        let page = write(&workspace, "# Gauss points", cx);
        page.read_with(cx, |editor, cx| {
            let page = editor.buffer.read(cx).as_singleton().unwrap().read(cx);
            assert!(
                page.language()
                    .is_none_or(|language| *language == *PLAIN_TEXT)
            );
            assert!(page.content_language_detection_enabled());
            let name = Item::suggested_filename(editor, cx);
            assert_eq!(name.as_ref(), "# Gauss points");
        });
        save_as(&workspace, "Makefile", None, cx).await;
        assert_eq!(on_disk(&fs, "Makefile").await.unwrap(), "# Gauss points");
    }
}
