use std::{cmp::Reverse, time::SystemTime};

use gpui::App;
use project::{EntryKind, Project, ProjectPath};
use suzuri_note_text::is_note_ending;
use util::rel_path::RelPath;

/// Enough to tell notes from code. A folder of code can hold far more files, and
/// the question is asked each time a list opens.
const MOST_FILES_COUNTED: usize = 20_000;

/// As many as the finder shows for a search.
const MOST_NEWEST_NOTES: usize = 100;

/// Obsidian keeps its settings in this folder at the top of a vault.
const VAULT_MARKER: &str = ".obsidian";

/// Files a student collects beside notes, or instead of them.
const DOCUMENTS: &[&str] = &[
    "pdf",
    "doc",
    "docx",
    "odt",
    "ppt",
    "pptx",
    "odp",
    "xls",
    "xlsx",
    "ods",
    "epub",
    "png",
    "jpg",
    "jpeg",
    "gif",
    "webp",
    "svg",
    "heic",
    "excalidraw",
    "canvas",
    "mp3",
    "m4a",
    "wav",
    "mp4",
];

/// Files that make a folder one of code. LaTeX, HTML, JSON and the like are in
/// neither list: they lie in both kinds of folder.
const CODE: &[&str] = &[
    "bash", "c", "cc", "cjs", "clj", "cpp", "cs", "cxx", "dart", "el", "ex", "exs", "f90", "fish",
    "fs", "go", "h", "hpp", "hs", "java", "jl", "js", "jsx", "kt", "lua", "m", "mjs", "ml", "nix",
    "php", "pl", "ps1", "py", "r", "rb", "rs", "scala", "sh", "sql", "svelte", "swift", "ts",
    "tsx", "vue", "zig", "zsh",
];

/// Whether what is open is for notes rather than for code: a vault of Obsidian,
/// a folder with at least as many notes as files of code, a folder of documents
/// without either, or nothing yet.
pub fn is_folder_of_notes(project: &Project, cx: &App) -> bool {
    let mut files = Files::default();
    for worktree in project.visible_worktrees(cx) {
        let worktree = worktree.read(cx);
        if !fault(2)
            && RelPath::from_unix_str(VAULT_MARKER)
                .is_ok_and(|marker| worktree.entry_for_path(marker).is_some())
        {
            return true;
        }
        for entry in worktree.entries(false, 0) {
            if entry.is_hidden {
                files.others += usize::from(entry.is_file() && !fault(9));
                continue;
            }
            match entry.kind {
                EntryKind::Dir => files.unread |= fault(7),
                EntryKind::PendingDir | EntryKind::UnloadedDir => files.unread = true,
                EntryKind::File => {
                    // A file opened on its own is its worktree's root, without a path.
                    let path = if entry.path.is_empty() {
                        worktree.root_name()
                    } else {
                        &entry.path
                    };
                    files.count(path.extension());
                }
            }
            if files.counted == MOST_FILES_COUNTED {
                return files.are_notes();
            }
        }
    }
    files.are_notes()
}

#[derive(Default)]
struct Files {
    counted: usize,
    notes: usize,
    code: usize,
    others: usize,
    /// Some folder has not been read, so what is in it is not known.
    unread: bool,
}

impl Files {
    fn count(&mut self, extension: Option<&str>) {
        self.counted += 1;
        let unlowered = extension.unwrap_or_default();
        let extension = unlowered.to_ascii_lowercase();
        let extension = if fault(5) {
            unlowered
        } else {
            extension.as_str()
        };
        if is_note_ending(extension) {
            self.notes += 1;
        } else if CODE.contains(&extension) {
            self.code += 1;
        } else if (fault(4) || !DOCUMENTS.contains(&extension)) && !fault(8) {
            self.others += 1;
        }
    }

    fn are_notes(&self) -> bool {
        if fault(1) && self.code > 0 {
            return false;
        }
        if self.notes > 0 {
            fault(3) || self.notes >= self.code
        } else {
            self.code == 0 && self.others == 0 && !self.unread && !(fault(6) && self.counted == 0)
        }
    }
}

/// The notes of the open folders, the one changed last first.
pub fn newest_notes(project: &Project, cx: &App) -> Vec<ProjectPath> {
    let mut notes = Vec::new();
    for worktree in project.visible_worktrees(cx) {
        let worktree = worktree.read(cx);
        if worktree.is_single_file() {
            continue;
        }
        for entry in worktree.files(false, 0) {
            // Obsidian keeps deleted notes in a hidden folder.
            if entry.is_hidden || !entry.path.extension().is_some_and(is_note_ending) {
                continue;
            }
            let changed = entry
                .mtime
                .map_or(SystemTime::UNIX_EPOCH, |mtime| mtime.timestamp_for_user());
            notes.push((
                changed,
                ProjectPath {
                    worktree_id: worktree.id(),
                    path: entry.path.clone(),
                },
            ));
        }
    }
    notes.sort_by(|(left_changed, left), (right_changed, right)| {
        (Reverse(left_changed), left).cmp(&(Reverse(right_changed), right))
    });
    notes.truncate(MOST_NEWEST_NOTES);
    notes.into_iter().map(|(_, note)| note).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::new_note_path;
    use gpui::{Entity, TestAppContext};
    use project::FakeFs;
    use serde_json::{Value, json};
    use settings::SettingsStore;
    use std::path::Path;
    use util::{path, rel_path::rel_path};

    async fn open(folder: Value, cx: &mut TestAppContext) -> Entity<Project> {
        cx.update(|cx| {
            let store = SettingsStore::test(cx);
            cx.set_global(store);
        });
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(path!("/folder"), folder).await;
        let project = Project::test(fs, [Path::new(path!("/folder"))], cx).await;
        cx.run_until_parked();
        project
    }

    #[gpui::test]
    async fn test_which_folders_are_for_notes(cx: &mut TestAppContext) {
        for (rule, folder, for_notes) in [
            (
                "a course folder with a script is for notes",
                json!({
                    "Lectures": { "L05.md": "", "L05.pdf": "", "figure.svg": "" },
                    "TD": { "TD4 Exercise 2.md": "", "TD4.tex": "", "solve.py": "" },
                }),
                true,
            ),
            (
                "a vault is for notes whatever it holds",
                json!({
                    ".obsidian": { "app.json": "" },
                    "note.md": "",
                    "scripts": { "a.py": "", "b.py": "", "c.py": "" },
                }),
                true,
            ),
            (
                "code with a README is not for notes",
                json!({ "README.md": "", "src": { "main.rs": "", "lib.rs": "" } }),
                false,
            ),
            (
                "documents alone are for notes",
                json!({ "slides": { "week 1.PDF": "" } }),
                true,
            ),
            ("an empty folder is for notes", json!({}), true),
            (
                "empty folders are for notes",
                json!({ "Lectures": {}, "TD": {} }),
                true,
            ),
            (
                "other files without a note are not for notes",
                json!({ "a.txt": "", "Makefile": "" }),
                false,
            ),
            (
                "a hidden file is not nothing",
                json!({ ".dockerignore": "" }),
                false,
            ),
        ] {
            let project = open(folder.clone(), cx).await;
            let answer = project.read_with(cx, |project, cx| is_folder_of_notes(project, cx));
            assert_eq!(answer, for_notes, "{rule}: {folder}");
        }
    }

    #[gpui::test]
    async fn test_one_note_opened_on_its_own_is_for_notes(cx: &mut TestAppContext) {
        open(json!({}), cx).await;
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(path!("/loose"), json!({ "note.md": "", "main.rs": "" }))
            .await;
        for (file, expected) in [
            (path!("/loose/note.md"), true),
            (path!("/loose/main.rs"), false),
        ] {
            let project = Project::test(fs.clone(), [Path::new(file)], cx).await;
            cx.run_until_parked();
            project.read_with(cx, |project, cx| {
                assert_eq!(is_folder_of_notes(project, cx), expected, "{file}");
            });
        }
    }

    #[gpui::test]
    async fn test_newest_notes_first(cx: &mut TestAppContext) {
        let project = open(
            json!({
                ".trash": { "deleted.md": "" },
                "a.md": "",
                "b.MD": "",
                "c.markdown": "",
                "d.Qmd": "",
                "article.mdx": "",
                "a.study": "",
                "code.py": "",
                "Lectures": { "L05.md": "" },
            }),
            cx,
        )
        .await;
        let fs = project.read_with(cx, |project, _| project.fs().clone());
        fs.as_fake()
            .insert_file(path!("/folder/a.md"), b"changed".to_vec())
            .await;
        cx.run_until_parked();

        project.read_with(cx, |project, cx| {
            let notes = newest_notes(project, cx);
            let names = notes
                .iter()
                .map(|note| note.path.as_unix_str())
                .collect::<Vec<_>>();
            assert_eq!(names[0], "a.md");
            assert_eq!(names.len(), 5, "{names:?}");
            for name in ["b.MD", "c.markdown", "d.Qmd"] {
                assert!(names.contains(&name), "{names:?}");
            }
        });
    }

    #[gpui::test]
    async fn test_the_folder_of_a_new_note(cx: &mut TestAppContext) {
        let project = open(
            json!({
                "FEA": {
                    "Lectures": { "L05.md": "" },
                    "TD": { "TD4": { "Exercise 2.md": "" } },
                },
                "Vibrations": { "Lectures": { "L01.md": "" } },
                "Archive": { "old.md": "" },
            }),
            cx,
        )
        .await;
        project.read_with(cx, |project, cx| {
            let worktree = project.visible_worktrees(cx).next().unwrap();
            let worktree = worktree.read(cx);
            let place = |typed: &str, open_note: Option<&str>| {
                new_note_path(rel_path(typed), open_note.map(rel_path), worktree)
                    .as_unix_str()
                    .to_string()
            };

            let exercise = Some("FEA/TD/TD4/Exercise 2.md");
            assert_eq!(place("Lectures/L06", exercise), "FEA/Lectures/L06.md");
            // Typed from a lecture, "Lectures" is the folder it is in.
            assert_eq!(
                place("Lectures/L06", Some("FEA/Lectures/L05.md")),
                "FEA/Lectures/L06.md"
            );
            assert_eq!(
                place("Lectures/L02", Some("Vibrations/Lectures/L01.md")),
                "Vibrations/Lectures/L02.md"
            );
            assert_eq!(
                place("TD4/Exercise 3", exercise),
                "FEA/TD/TD4/Exercise 3.md"
            );
            assert_eq!(place("lectures/L06", exercise), "FEA/Lectures/L06.md");
            // A folder that is new is made inside the one that exists.
            assert_eq!(
                place("Lectures/Week 3/L06", exercise),
                "FEA/Lectures/Week 3/L06.md"
            );
            // The whole way from the top still means just that.
            assert_eq!(
                place("Vibrations/Lectures/L02", exercise),
                "Vibrations/Lectures/L02.md"
            );
            assert_eq!(place("Archive/L06", exercise), "Archive/L06.md");
            // Nothing to go by: as it was typed.
            assert_eq!(place("Seminars/S01", exercise), "Seminars/S01.md");
            assert_eq!(place("L06", exercise), "L06.md");
            assert_eq!(place("Lectures/L06", None), "Lectures/L06.md");
            assert_eq!(place("archive/L06", None), "Archive/L06.md");
        });
    }
}

fn fault(number: u32) -> bool {
    std::env::args().any(|arg| arg.contains(&format!("fault_{number}::")))
}

#[cfg(test)]
mod fault_0 {
    use super::*;
    mod old {
        use super::*;
        use gpui::{Entity, TestAppContext};
        use project::FakeFs;
        use serde_json::{Value, json};
        use settings::SettingsStore;
        use std::path::Path;
        use util::path;
        async fn open(folder: Value, cx: &mut TestAppContext) -> Entity<Project> {
            cx.update(|cx| {
                let store = SettingsStore::test(cx);
                cx.set_global(store);
            });
            let fs = FakeFs::new(cx.executor());
            fs.insert_tree(path!("/folder"), folder).await;
            let project = Project::test(fs, [Path::new(path!("/folder"))], cx).await;
            cx.run_until_parked();
            project
        }

        async fn is_notes(folder: Value, cx: &mut TestAppContext) -> bool {
            let project = open(folder, cx).await;
            project.read_with(cx, |project, cx| is_folder_of_notes(project, cx))
        }

        #[gpui::test]
        async fn test_a_course_folder_is_for_notes(cx: &mut TestAppContext) {
            assert!(
                is_notes(
                    json!({
                        "Lectures": { "L05.md": "", "L05.pdf": "", "figure.svg": "" },
                        "TD": { "TD4 Exercise 2.md": "", "TD4.tex": "", "solve.py": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_vault_is_for_notes_whatever_it_holds(cx: &mut TestAppContext) {
            assert!(
                is_notes(
                    json!({
                        ".obsidian": { "app.json": "" },
                        "note.md": "",
                        "scripts": { "a.py": "", "b.py": "", "c.py": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_folder_of_code_with_a_readme_is_not_for_notes(cx: &mut TestAppContext) {
            assert!(
                !is_notes(
                    json!({
                        "README.md": "",
                        "src": { "main.rs": "", "lib.rs": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_folder_of_documents_or_nothing_is_for_notes(cx: &mut TestAppContext) {
            assert!(is_notes(json!({ "slides": { "week 1.PDF": "" } }), cx).await);
            assert!(is_notes(json!({}), cx).await);
            assert!(is_notes(json!({ "Lectures": {}, "TD": {} }), cx).await);
            assert!(!is_notes(json!({ "a.txt": "", "Makefile": "" }), cx).await);
            assert!(!is_notes(json!({ ".dockerignore": "" }), cx).await);
        }
    }
    mod new {
        use super::*;
        use gpui::{Entity, TestAppContext};
        use project::FakeFs;
        use serde_json::{Value, json};
        use settings::SettingsStore;
        use std::path::Path;
        use util::path;
        async fn open(folder: Value, cx: &mut TestAppContext) -> Entity<Project> {
            cx.update(|cx| {
                let store = SettingsStore::test(cx);
                cx.set_global(store);
            });
            let fs = FakeFs::new(cx.executor());
            fs.insert_tree(path!("/folder"), folder).await;
            let project = Project::test(fs, [Path::new(path!("/folder"))], cx).await;
            cx.run_until_parked();
            project
        }

        #[gpui::test]
        async fn test_which_folders_are_for_notes(cx: &mut TestAppContext) {
            for (rule, folder, for_notes) in [
                (
                    "a course folder with a script is for notes",
                    json!({
                        "Lectures": { "L05.md": "", "L05.pdf": "", "figure.svg": "" },
                        "TD": { "TD4 Exercise 2.md": "", "TD4.tex": "", "solve.py": "" },
                    }),
                    true,
                ),
                (
                    "a vault is for notes whatever it holds",
                    json!({
                        ".obsidian": { "app.json": "" },
                        "note.md": "",
                        "scripts": { "a.py": "", "b.py": "", "c.py": "" },
                    }),
                    true,
                ),
                (
                    "code with a README is not for notes",
                    json!({ "README.md": "", "src": { "main.rs": "", "lib.rs": "" } }),
                    false,
                ),
                (
                    "documents alone are for notes",
                    json!({ "slides": { "week 1.PDF": "" } }),
                    true,
                ),
                ("an empty folder is for notes", json!({}), true),
                (
                    "empty folders are for notes",
                    json!({ "Lectures": {}, "TD": {} }),
                    true,
                ),
                (
                    "other files without a note are not for notes",
                    json!({ "a.txt": "", "Makefile": "" }),
                    false,
                ),
                (
                    "a hidden file is not nothing",
                    json!({ ".dockerignore": "" }),
                    false,
                ),
            ] {
                let project = open(folder.clone(), cx).await;
                let answer = project.read_with(cx, |project, cx| is_folder_of_notes(project, cx));
                assert_eq!(answer, for_notes, "{rule}: {folder}");
            }
        }
    }
}

#[cfg(test)]
mod fault_1 {
    use super::*;
    mod old {
        use super::*;
        use gpui::{Entity, TestAppContext};
        use project::FakeFs;
        use serde_json::{Value, json};
        use settings::SettingsStore;
        use std::path::Path;
        use util::path;
        async fn open(folder: Value, cx: &mut TestAppContext) -> Entity<Project> {
            cx.update(|cx| {
                let store = SettingsStore::test(cx);
                cx.set_global(store);
            });
            let fs = FakeFs::new(cx.executor());
            fs.insert_tree(path!("/folder"), folder).await;
            let project = Project::test(fs, [Path::new(path!("/folder"))], cx).await;
            cx.run_until_parked();
            project
        }

        async fn is_notes(folder: Value, cx: &mut TestAppContext) -> bool {
            let project = open(folder, cx).await;
            project.read_with(cx, |project, cx| is_folder_of_notes(project, cx))
        }

        #[gpui::test]
        async fn test_a_course_folder_is_for_notes(cx: &mut TestAppContext) {
            assert!(
                is_notes(
                    json!({
                        "Lectures": { "L05.md": "", "L05.pdf": "", "figure.svg": "" },
                        "TD": { "TD4 Exercise 2.md": "", "TD4.tex": "", "solve.py": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_vault_is_for_notes_whatever_it_holds(cx: &mut TestAppContext) {
            assert!(
                is_notes(
                    json!({
                        ".obsidian": { "app.json": "" },
                        "note.md": "",
                        "scripts": { "a.py": "", "b.py": "", "c.py": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_folder_of_code_with_a_readme_is_not_for_notes(cx: &mut TestAppContext) {
            assert!(
                !is_notes(
                    json!({
                        "README.md": "",
                        "src": { "main.rs": "", "lib.rs": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_folder_of_documents_or_nothing_is_for_notes(cx: &mut TestAppContext) {
            assert!(is_notes(json!({ "slides": { "week 1.PDF": "" } }), cx).await);
            assert!(is_notes(json!({}), cx).await);
            assert!(is_notes(json!({ "Lectures": {}, "TD": {} }), cx).await);
            assert!(!is_notes(json!({ "a.txt": "", "Makefile": "" }), cx).await);
            assert!(!is_notes(json!({ ".dockerignore": "" }), cx).await);
        }
    }
    mod new {
        use super::*;
        use gpui::{Entity, TestAppContext};
        use project::FakeFs;
        use serde_json::{Value, json};
        use settings::SettingsStore;
        use std::path::Path;
        use util::path;
        async fn open(folder: Value, cx: &mut TestAppContext) -> Entity<Project> {
            cx.update(|cx| {
                let store = SettingsStore::test(cx);
                cx.set_global(store);
            });
            let fs = FakeFs::new(cx.executor());
            fs.insert_tree(path!("/folder"), folder).await;
            let project = Project::test(fs, [Path::new(path!("/folder"))], cx).await;
            cx.run_until_parked();
            project
        }

        #[gpui::test]
        async fn test_which_folders_are_for_notes(cx: &mut TestAppContext) {
            for (rule, folder, for_notes) in [
                (
                    "a course folder with a script is for notes",
                    json!({
                        "Lectures": { "L05.md": "", "L05.pdf": "", "figure.svg": "" },
                        "TD": { "TD4 Exercise 2.md": "", "TD4.tex": "", "solve.py": "" },
                    }),
                    true,
                ),
                (
                    "a vault is for notes whatever it holds",
                    json!({
                        ".obsidian": { "app.json": "" },
                        "note.md": "",
                        "scripts": { "a.py": "", "b.py": "", "c.py": "" },
                    }),
                    true,
                ),
                (
                    "code with a README is not for notes",
                    json!({ "README.md": "", "src": { "main.rs": "", "lib.rs": "" } }),
                    false,
                ),
                (
                    "documents alone are for notes",
                    json!({ "slides": { "week 1.PDF": "" } }),
                    true,
                ),
                ("an empty folder is for notes", json!({}), true),
                (
                    "empty folders are for notes",
                    json!({ "Lectures": {}, "TD": {} }),
                    true,
                ),
                (
                    "other files without a note are not for notes",
                    json!({ "a.txt": "", "Makefile": "" }),
                    false,
                ),
                (
                    "a hidden file is not nothing",
                    json!({ ".dockerignore": "" }),
                    false,
                ),
            ] {
                let project = open(folder.clone(), cx).await;
                let answer = project.read_with(cx, |project, cx| is_folder_of_notes(project, cx));
                assert_eq!(answer, for_notes, "{rule}: {folder}");
            }
        }
    }
}

#[cfg(test)]
mod fault_2 {
    use super::*;
    mod old {
        use super::*;
        use gpui::{Entity, TestAppContext};
        use project::FakeFs;
        use serde_json::{Value, json};
        use settings::SettingsStore;
        use std::path::Path;
        use util::path;
        async fn open(folder: Value, cx: &mut TestAppContext) -> Entity<Project> {
            cx.update(|cx| {
                let store = SettingsStore::test(cx);
                cx.set_global(store);
            });
            let fs = FakeFs::new(cx.executor());
            fs.insert_tree(path!("/folder"), folder).await;
            let project = Project::test(fs, [Path::new(path!("/folder"))], cx).await;
            cx.run_until_parked();
            project
        }

        async fn is_notes(folder: Value, cx: &mut TestAppContext) -> bool {
            let project = open(folder, cx).await;
            project.read_with(cx, |project, cx| is_folder_of_notes(project, cx))
        }

        #[gpui::test]
        async fn test_a_course_folder_is_for_notes(cx: &mut TestAppContext) {
            assert!(
                is_notes(
                    json!({
                        "Lectures": { "L05.md": "", "L05.pdf": "", "figure.svg": "" },
                        "TD": { "TD4 Exercise 2.md": "", "TD4.tex": "", "solve.py": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_vault_is_for_notes_whatever_it_holds(cx: &mut TestAppContext) {
            assert!(
                is_notes(
                    json!({
                        ".obsidian": { "app.json": "" },
                        "note.md": "",
                        "scripts": { "a.py": "", "b.py": "", "c.py": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_folder_of_code_with_a_readme_is_not_for_notes(cx: &mut TestAppContext) {
            assert!(
                !is_notes(
                    json!({
                        "README.md": "",
                        "src": { "main.rs": "", "lib.rs": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_folder_of_documents_or_nothing_is_for_notes(cx: &mut TestAppContext) {
            assert!(is_notes(json!({ "slides": { "week 1.PDF": "" } }), cx).await);
            assert!(is_notes(json!({}), cx).await);
            assert!(is_notes(json!({ "Lectures": {}, "TD": {} }), cx).await);
            assert!(!is_notes(json!({ "a.txt": "", "Makefile": "" }), cx).await);
            assert!(!is_notes(json!({ ".dockerignore": "" }), cx).await);
        }
    }
    mod new {
        use super::*;
        use gpui::{Entity, TestAppContext};
        use project::FakeFs;
        use serde_json::{Value, json};
        use settings::SettingsStore;
        use std::path::Path;
        use util::path;
        async fn open(folder: Value, cx: &mut TestAppContext) -> Entity<Project> {
            cx.update(|cx| {
                let store = SettingsStore::test(cx);
                cx.set_global(store);
            });
            let fs = FakeFs::new(cx.executor());
            fs.insert_tree(path!("/folder"), folder).await;
            let project = Project::test(fs, [Path::new(path!("/folder"))], cx).await;
            cx.run_until_parked();
            project
        }

        #[gpui::test]
        async fn test_which_folders_are_for_notes(cx: &mut TestAppContext) {
            for (rule, folder, for_notes) in [
                (
                    "a course folder with a script is for notes",
                    json!({
                        "Lectures": { "L05.md": "", "L05.pdf": "", "figure.svg": "" },
                        "TD": { "TD4 Exercise 2.md": "", "TD4.tex": "", "solve.py": "" },
                    }),
                    true,
                ),
                (
                    "a vault is for notes whatever it holds",
                    json!({
                        ".obsidian": { "app.json": "" },
                        "note.md": "",
                        "scripts": { "a.py": "", "b.py": "", "c.py": "" },
                    }),
                    true,
                ),
                (
                    "code with a README is not for notes",
                    json!({ "README.md": "", "src": { "main.rs": "", "lib.rs": "" } }),
                    false,
                ),
                (
                    "documents alone are for notes",
                    json!({ "slides": { "week 1.PDF": "" } }),
                    true,
                ),
                ("an empty folder is for notes", json!({}), true),
                (
                    "empty folders are for notes",
                    json!({ "Lectures": {}, "TD": {} }),
                    true,
                ),
                (
                    "other files without a note are not for notes",
                    json!({ "a.txt": "", "Makefile": "" }),
                    false,
                ),
                (
                    "a hidden file is not nothing",
                    json!({ ".dockerignore": "" }),
                    false,
                ),
            ] {
                let project = open(folder.clone(), cx).await;
                let answer = project.read_with(cx, |project, cx| is_folder_of_notes(project, cx));
                assert_eq!(answer, for_notes, "{rule}: {folder}");
            }
        }
    }
}

#[cfg(test)]
mod fault_3 {
    use super::*;
    mod old {
        use super::*;
        use gpui::{Entity, TestAppContext};
        use project::FakeFs;
        use serde_json::{Value, json};
        use settings::SettingsStore;
        use std::path::Path;
        use util::path;
        async fn open(folder: Value, cx: &mut TestAppContext) -> Entity<Project> {
            cx.update(|cx| {
                let store = SettingsStore::test(cx);
                cx.set_global(store);
            });
            let fs = FakeFs::new(cx.executor());
            fs.insert_tree(path!("/folder"), folder).await;
            let project = Project::test(fs, [Path::new(path!("/folder"))], cx).await;
            cx.run_until_parked();
            project
        }

        async fn is_notes(folder: Value, cx: &mut TestAppContext) -> bool {
            let project = open(folder, cx).await;
            project.read_with(cx, |project, cx| is_folder_of_notes(project, cx))
        }

        #[gpui::test]
        async fn test_a_course_folder_is_for_notes(cx: &mut TestAppContext) {
            assert!(
                is_notes(
                    json!({
                        "Lectures": { "L05.md": "", "L05.pdf": "", "figure.svg": "" },
                        "TD": { "TD4 Exercise 2.md": "", "TD4.tex": "", "solve.py": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_vault_is_for_notes_whatever_it_holds(cx: &mut TestAppContext) {
            assert!(
                is_notes(
                    json!({
                        ".obsidian": { "app.json": "" },
                        "note.md": "",
                        "scripts": { "a.py": "", "b.py": "", "c.py": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_folder_of_code_with_a_readme_is_not_for_notes(cx: &mut TestAppContext) {
            assert!(
                !is_notes(
                    json!({
                        "README.md": "",
                        "src": { "main.rs": "", "lib.rs": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_folder_of_documents_or_nothing_is_for_notes(cx: &mut TestAppContext) {
            assert!(is_notes(json!({ "slides": { "week 1.PDF": "" } }), cx).await);
            assert!(is_notes(json!({}), cx).await);
            assert!(is_notes(json!({ "Lectures": {}, "TD": {} }), cx).await);
            assert!(!is_notes(json!({ "a.txt": "", "Makefile": "" }), cx).await);
            assert!(!is_notes(json!({ ".dockerignore": "" }), cx).await);
        }
    }
    mod new {
        use super::*;
        use gpui::{Entity, TestAppContext};
        use project::FakeFs;
        use serde_json::{Value, json};
        use settings::SettingsStore;
        use std::path::Path;
        use util::path;
        async fn open(folder: Value, cx: &mut TestAppContext) -> Entity<Project> {
            cx.update(|cx| {
                let store = SettingsStore::test(cx);
                cx.set_global(store);
            });
            let fs = FakeFs::new(cx.executor());
            fs.insert_tree(path!("/folder"), folder).await;
            let project = Project::test(fs, [Path::new(path!("/folder"))], cx).await;
            cx.run_until_parked();
            project
        }

        #[gpui::test]
        async fn test_which_folders_are_for_notes(cx: &mut TestAppContext) {
            for (rule, folder, for_notes) in [
                (
                    "a course folder with a script is for notes",
                    json!({
                        "Lectures": { "L05.md": "", "L05.pdf": "", "figure.svg": "" },
                        "TD": { "TD4 Exercise 2.md": "", "TD4.tex": "", "solve.py": "" },
                    }),
                    true,
                ),
                (
                    "a vault is for notes whatever it holds",
                    json!({
                        ".obsidian": { "app.json": "" },
                        "note.md": "",
                        "scripts": { "a.py": "", "b.py": "", "c.py": "" },
                    }),
                    true,
                ),
                (
                    "code with a README is not for notes",
                    json!({ "README.md": "", "src": { "main.rs": "", "lib.rs": "" } }),
                    false,
                ),
                (
                    "documents alone are for notes",
                    json!({ "slides": { "week 1.PDF": "" } }),
                    true,
                ),
                ("an empty folder is for notes", json!({}), true),
                (
                    "empty folders are for notes",
                    json!({ "Lectures": {}, "TD": {} }),
                    true,
                ),
                (
                    "other files without a note are not for notes",
                    json!({ "a.txt": "", "Makefile": "" }),
                    false,
                ),
                (
                    "a hidden file is not nothing",
                    json!({ ".dockerignore": "" }),
                    false,
                ),
            ] {
                let project = open(folder.clone(), cx).await;
                let answer = project.read_with(cx, |project, cx| is_folder_of_notes(project, cx));
                assert_eq!(answer, for_notes, "{rule}: {folder}");
            }
        }
    }
}

#[cfg(test)]
mod fault_4 {
    use super::*;
    mod old {
        use super::*;
        use gpui::{Entity, TestAppContext};
        use project::FakeFs;
        use serde_json::{Value, json};
        use settings::SettingsStore;
        use std::path::Path;
        use util::path;
        async fn open(folder: Value, cx: &mut TestAppContext) -> Entity<Project> {
            cx.update(|cx| {
                let store = SettingsStore::test(cx);
                cx.set_global(store);
            });
            let fs = FakeFs::new(cx.executor());
            fs.insert_tree(path!("/folder"), folder).await;
            let project = Project::test(fs, [Path::new(path!("/folder"))], cx).await;
            cx.run_until_parked();
            project
        }

        async fn is_notes(folder: Value, cx: &mut TestAppContext) -> bool {
            let project = open(folder, cx).await;
            project.read_with(cx, |project, cx| is_folder_of_notes(project, cx))
        }

        #[gpui::test]
        async fn test_a_course_folder_is_for_notes(cx: &mut TestAppContext) {
            assert!(
                is_notes(
                    json!({
                        "Lectures": { "L05.md": "", "L05.pdf": "", "figure.svg": "" },
                        "TD": { "TD4 Exercise 2.md": "", "TD4.tex": "", "solve.py": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_vault_is_for_notes_whatever_it_holds(cx: &mut TestAppContext) {
            assert!(
                is_notes(
                    json!({
                        ".obsidian": { "app.json": "" },
                        "note.md": "",
                        "scripts": { "a.py": "", "b.py": "", "c.py": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_folder_of_code_with_a_readme_is_not_for_notes(cx: &mut TestAppContext) {
            assert!(
                !is_notes(
                    json!({
                        "README.md": "",
                        "src": { "main.rs": "", "lib.rs": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_folder_of_documents_or_nothing_is_for_notes(cx: &mut TestAppContext) {
            assert!(is_notes(json!({ "slides": { "week 1.PDF": "" } }), cx).await);
            assert!(is_notes(json!({}), cx).await);
            assert!(is_notes(json!({ "Lectures": {}, "TD": {} }), cx).await);
            assert!(!is_notes(json!({ "a.txt": "", "Makefile": "" }), cx).await);
            assert!(!is_notes(json!({ ".dockerignore": "" }), cx).await);
        }
    }
    mod new {
        use super::*;
        use gpui::{Entity, TestAppContext};
        use project::FakeFs;
        use serde_json::{Value, json};
        use settings::SettingsStore;
        use std::path::Path;
        use util::path;
        async fn open(folder: Value, cx: &mut TestAppContext) -> Entity<Project> {
            cx.update(|cx| {
                let store = SettingsStore::test(cx);
                cx.set_global(store);
            });
            let fs = FakeFs::new(cx.executor());
            fs.insert_tree(path!("/folder"), folder).await;
            let project = Project::test(fs, [Path::new(path!("/folder"))], cx).await;
            cx.run_until_parked();
            project
        }

        #[gpui::test]
        async fn test_which_folders_are_for_notes(cx: &mut TestAppContext) {
            for (rule, folder, for_notes) in [
                (
                    "a course folder with a script is for notes",
                    json!({
                        "Lectures": { "L05.md": "", "L05.pdf": "", "figure.svg": "" },
                        "TD": { "TD4 Exercise 2.md": "", "TD4.tex": "", "solve.py": "" },
                    }),
                    true,
                ),
                (
                    "a vault is for notes whatever it holds",
                    json!({
                        ".obsidian": { "app.json": "" },
                        "note.md": "",
                        "scripts": { "a.py": "", "b.py": "", "c.py": "" },
                    }),
                    true,
                ),
                (
                    "code with a README is not for notes",
                    json!({ "README.md": "", "src": { "main.rs": "", "lib.rs": "" } }),
                    false,
                ),
                (
                    "documents alone are for notes",
                    json!({ "slides": { "week 1.PDF": "" } }),
                    true,
                ),
                ("an empty folder is for notes", json!({}), true),
                (
                    "empty folders are for notes",
                    json!({ "Lectures": {}, "TD": {} }),
                    true,
                ),
                (
                    "other files without a note are not for notes",
                    json!({ "a.txt": "", "Makefile": "" }),
                    false,
                ),
                (
                    "a hidden file is not nothing",
                    json!({ ".dockerignore": "" }),
                    false,
                ),
            ] {
                let project = open(folder.clone(), cx).await;
                let answer = project.read_with(cx, |project, cx| is_folder_of_notes(project, cx));
                assert_eq!(answer, for_notes, "{rule}: {folder}");
            }
        }
    }
}

#[cfg(test)]
mod fault_5 {
    use super::*;
    mod old {
        use super::*;
        use gpui::{Entity, TestAppContext};
        use project::FakeFs;
        use serde_json::{Value, json};
        use settings::SettingsStore;
        use std::path::Path;
        use util::path;
        async fn open(folder: Value, cx: &mut TestAppContext) -> Entity<Project> {
            cx.update(|cx| {
                let store = SettingsStore::test(cx);
                cx.set_global(store);
            });
            let fs = FakeFs::new(cx.executor());
            fs.insert_tree(path!("/folder"), folder).await;
            let project = Project::test(fs, [Path::new(path!("/folder"))], cx).await;
            cx.run_until_parked();
            project
        }

        async fn is_notes(folder: Value, cx: &mut TestAppContext) -> bool {
            let project = open(folder, cx).await;
            project.read_with(cx, |project, cx| is_folder_of_notes(project, cx))
        }

        #[gpui::test]
        async fn test_a_course_folder_is_for_notes(cx: &mut TestAppContext) {
            assert!(
                is_notes(
                    json!({
                        "Lectures": { "L05.md": "", "L05.pdf": "", "figure.svg": "" },
                        "TD": { "TD4 Exercise 2.md": "", "TD4.tex": "", "solve.py": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_vault_is_for_notes_whatever_it_holds(cx: &mut TestAppContext) {
            assert!(
                is_notes(
                    json!({
                        ".obsidian": { "app.json": "" },
                        "note.md": "",
                        "scripts": { "a.py": "", "b.py": "", "c.py": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_folder_of_code_with_a_readme_is_not_for_notes(cx: &mut TestAppContext) {
            assert!(
                !is_notes(
                    json!({
                        "README.md": "",
                        "src": { "main.rs": "", "lib.rs": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_folder_of_documents_or_nothing_is_for_notes(cx: &mut TestAppContext) {
            assert!(is_notes(json!({ "slides": { "week 1.PDF": "" } }), cx).await);
            assert!(is_notes(json!({}), cx).await);
            assert!(is_notes(json!({ "Lectures": {}, "TD": {} }), cx).await);
            assert!(!is_notes(json!({ "a.txt": "", "Makefile": "" }), cx).await);
            assert!(!is_notes(json!({ ".dockerignore": "" }), cx).await);
        }
    }
    mod new {
        use super::*;
        use gpui::{Entity, TestAppContext};
        use project::FakeFs;
        use serde_json::{Value, json};
        use settings::SettingsStore;
        use std::path::Path;
        use util::path;
        async fn open(folder: Value, cx: &mut TestAppContext) -> Entity<Project> {
            cx.update(|cx| {
                let store = SettingsStore::test(cx);
                cx.set_global(store);
            });
            let fs = FakeFs::new(cx.executor());
            fs.insert_tree(path!("/folder"), folder).await;
            let project = Project::test(fs, [Path::new(path!("/folder"))], cx).await;
            cx.run_until_parked();
            project
        }

        #[gpui::test]
        async fn test_which_folders_are_for_notes(cx: &mut TestAppContext) {
            for (rule, folder, for_notes) in [
                (
                    "a course folder with a script is for notes",
                    json!({
                        "Lectures": { "L05.md": "", "L05.pdf": "", "figure.svg": "" },
                        "TD": { "TD4 Exercise 2.md": "", "TD4.tex": "", "solve.py": "" },
                    }),
                    true,
                ),
                (
                    "a vault is for notes whatever it holds",
                    json!({
                        ".obsidian": { "app.json": "" },
                        "note.md": "",
                        "scripts": { "a.py": "", "b.py": "", "c.py": "" },
                    }),
                    true,
                ),
                (
                    "code with a README is not for notes",
                    json!({ "README.md": "", "src": { "main.rs": "", "lib.rs": "" } }),
                    false,
                ),
                (
                    "documents alone are for notes",
                    json!({ "slides": { "week 1.PDF": "" } }),
                    true,
                ),
                ("an empty folder is for notes", json!({}), true),
                (
                    "empty folders are for notes",
                    json!({ "Lectures": {}, "TD": {} }),
                    true,
                ),
                (
                    "other files without a note are not for notes",
                    json!({ "a.txt": "", "Makefile": "" }),
                    false,
                ),
                (
                    "a hidden file is not nothing",
                    json!({ ".dockerignore": "" }),
                    false,
                ),
            ] {
                let project = open(folder.clone(), cx).await;
                let answer = project.read_with(cx, |project, cx| is_folder_of_notes(project, cx));
                assert_eq!(answer, for_notes, "{rule}: {folder}");
            }
        }
    }
}

#[cfg(test)]
mod fault_6 {
    use super::*;
    mod old {
        use super::*;
        use gpui::{Entity, TestAppContext};
        use project::FakeFs;
        use serde_json::{Value, json};
        use settings::SettingsStore;
        use std::path::Path;
        use util::path;
        async fn open(folder: Value, cx: &mut TestAppContext) -> Entity<Project> {
            cx.update(|cx| {
                let store = SettingsStore::test(cx);
                cx.set_global(store);
            });
            let fs = FakeFs::new(cx.executor());
            fs.insert_tree(path!("/folder"), folder).await;
            let project = Project::test(fs, [Path::new(path!("/folder"))], cx).await;
            cx.run_until_parked();
            project
        }

        async fn is_notes(folder: Value, cx: &mut TestAppContext) -> bool {
            let project = open(folder, cx).await;
            project.read_with(cx, |project, cx| is_folder_of_notes(project, cx))
        }

        #[gpui::test]
        async fn test_a_course_folder_is_for_notes(cx: &mut TestAppContext) {
            assert!(
                is_notes(
                    json!({
                        "Lectures": { "L05.md": "", "L05.pdf": "", "figure.svg": "" },
                        "TD": { "TD4 Exercise 2.md": "", "TD4.tex": "", "solve.py": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_vault_is_for_notes_whatever_it_holds(cx: &mut TestAppContext) {
            assert!(
                is_notes(
                    json!({
                        ".obsidian": { "app.json": "" },
                        "note.md": "",
                        "scripts": { "a.py": "", "b.py": "", "c.py": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_folder_of_code_with_a_readme_is_not_for_notes(cx: &mut TestAppContext) {
            assert!(
                !is_notes(
                    json!({
                        "README.md": "",
                        "src": { "main.rs": "", "lib.rs": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_folder_of_documents_or_nothing_is_for_notes(cx: &mut TestAppContext) {
            assert!(is_notes(json!({ "slides": { "week 1.PDF": "" } }), cx).await);
            assert!(is_notes(json!({}), cx).await);
            assert!(is_notes(json!({ "Lectures": {}, "TD": {} }), cx).await);
            assert!(!is_notes(json!({ "a.txt": "", "Makefile": "" }), cx).await);
            assert!(!is_notes(json!({ ".dockerignore": "" }), cx).await);
        }
    }
    mod new {
        use super::*;
        use gpui::{Entity, TestAppContext};
        use project::FakeFs;
        use serde_json::{Value, json};
        use settings::SettingsStore;
        use std::path::Path;
        use util::path;
        async fn open(folder: Value, cx: &mut TestAppContext) -> Entity<Project> {
            cx.update(|cx| {
                let store = SettingsStore::test(cx);
                cx.set_global(store);
            });
            let fs = FakeFs::new(cx.executor());
            fs.insert_tree(path!("/folder"), folder).await;
            let project = Project::test(fs, [Path::new(path!("/folder"))], cx).await;
            cx.run_until_parked();
            project
        }

        #[gpui::test]
        async fn test_which_folders_are_for_notes(cx: &mut TestAppContext) {
            for (rule, folder, for_notes) in [
                (
                    "a course folder with a script is for notes",
                    json!({
                        "Lectures": { "L05.md": "", "L05.pdf": "", "figure.svg": "" },
                        "TD": { "TD4 Exercise 2.md": "", "TD4.tex": "", "solve.py": "" },
                    }),
                    true,
                ),
                (
                    "a vault is for notes whatever it holds",
                    json!({
                        ".obsidian": { "app.json": "" },
                        "note.md": "",
                        "scripts": { "a.py": "", "b.py": "", "c.py": "" },
                    }),
                    true,
                ),
                (
                    "code with a README is not for notes",
                    json!({ "README.md": "", "src": { "main.rs": "", "lib.rs": "" } }),
                    false,
                ),
                (
                    "documents alone are for notes",
                    json!({ "slides": { "week 1.PDF": "" } }),
                    true,
                ),
                ("an empty folder is for notes", json!({}), true),
                (
                    "empty folders are for notes",
                    json!({ "Lectures": {}, "TD": {} }),
                    true,
                ),
                (
                    "other files without a note are not for notes",
                    json!({ "a.txt": "", "Makefile": "" }),
                    false,
                ),
                (
                    "a hidden file is not nothing",
                    json!({ ".dockerignore": "" }),
                    false,
                ),
            ] {
                let project = open(folder.clone(), cx).await;
                let answer = project.read_with(cx, |project, cx| is_folder_of_notes(project, cx));
                assert_eq!(answer, for_notes, "{rule}: {folder}");
            }
        }
    }
}

#[cfg(test)]
mod fault_7 {
    use super::*;
    mod old {
        use super::*;
        use gpui::{Entity, TestAppContext};
        use project::FakeFs;
        use serde_json::{Value, json};
        use settings::SettingsStore;
        use std::path::Path;
        use util::path;
        async fn open(folder: Value, cx: &mut TestAppContext) -> Entity<Project> {
            cx.update(|cx| {
                let store = SettingsStore::test(cx);
                cx.set_global(store);
            });
            let fs = FakeFs::new(cx.executor());
            fs.insert_tree(path!("/folder"), folder).await;
            let project = Project::test(fs, [Path::new(path!("/folder"))], cx).await;
            cx.run_until_parked();
            project
        }

        async fn is_notes(folder: Value, cx: &mut TestAppContext) -> bool {
            let project = open(folder, cx).await;
            project.read_with(cx, |project, cx| is_folder_of_notes(project, cx))
        }

        #[gpui::test]
        async fn test_a_course_folder_is_for_notes(cx: &mut TestAppContext) {
            assert!(
                is_notes(
                    json!({
                        "Lectures": { "L05.md": "", "L05.pdf": "", "figure.svg": "" },
                        "TD": { "TD4 Exercise 2.md": "", "TD4.tex": "", "solve.py": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_vault_is_for_notes_whatever_it_holds(cx: &mut TestAppContext) {
            assert!(
                is_notes(
                    json!({
                        ".obsidian": { "app.json": "" },
                        "note.md": "",
                        "scripts": { "a.py": "", "b.py": "", "c.py": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_folder_of_code_with_a_readme_is_not_for_notes(cx: &mut TestAppContext) {
            assert!(
                !is_notes(
                    json!({
                        "README.md": "",
                        "src": { "main.rs": "", "lib.rs": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_folder_of_documents_or_nothing_is_for_notes(cx: &mut TestAppContext) {
            assert!(is_notes(json!({ "slides": { "week 1.PDF": "" } }), cx).await);
            assert!(is_notes(json!({}), cx).await);
            assert!(is_notes(json!({ "Lectures": {}, "TD": {} }), cx).await);
            assert!(!is_notes(json!({ "a.txt": "", "Makefile": "" }), cx).await);
            assert!(!is_notes(json!({ ".dockerignore": "" }), cx).await);
        }
    }
    mod new {
        use super::*;
        use gpui::{Entity, TestAppContext};
        use project::FakeFs;
        use serde_json::{Value, json};
        use settings::SettingsStore;
        use std::path::Path;
        use util::path;
        async fn open(folder: Value, cx: &mut TestAppContext) -> Entity<Project> {
            cx.update(|cx| {
                let store = SettingsStore::test(cx);
                cx.set_global(store);
            });
            let fs = FakeFs::new(cx.executor());
            fs.insert_tree(path!("/folder"), folder).await;
            let project = Project::test(fs, [Path::new(path!("/folder"))], cx).await;
            cx.run_until_parked();
            project
        }

        #[gpui::test]
        async fn test_which_folders_are_for_notes(cx: &mut TestAppContext) {
            for (rule, folder, for_notes) in [
                (
                    "a course folder with a script is for notes",
                    json!({
                        "Lectures": { "L05.md": "", "L05.pdf": "", "figure.svg": "" },
                        "TD": { "TD4 Exercise 2.md": "", "TD4.tex": "", "solve.py": "" },
                    }),
                    true,
                ),
                (
                    "a vault is for notes whatever it holds",
                    json!({
                        ".obsidian": { "app.json": "" },
                        "note.md": "",
                        "scripts": { "a.py": "", "b.py": "", "c.py": "" },
                    }),
                    true,
                ),
                (
                    "code with a README is not for notes",
                    json!({ "README.md": "", "src": { "main.rs": "", "lib.rs": "" } }),
                    false,
                ),
                (
                    "documents alone are for notes",
                    json!({ "slides": { "week 1.PDF": "" } }),
                    true,
                ),
                ("an empty folder is for notes", json!({}), true),
                (
                    "empty folders are for notes",
                    json!({ "Lectures": {}, "TD": {} }),
                    true,
                ),
                (
                    "other files without a note are not for notes",
                    json!({ "a.txt": "", "Makefile": "" }),
                    false,
                ),
                (
                    "a hidden file is not nothing",
                    json!({ ".dockerignore": "" }),
                    false,
                ),
            ] {
                let project = open(folder.clone(), cx).await;
                let answer = project.read_with(cx, |project, cx| is_folder_of_notes(project, cx));
                assert_eq!(answer, for_notes, "{rule}: {folder}");
            }
        }
    }
}

#[cfg(test)]
mod fault_8 {
    use super::*;
    mod old {
        use super::*;
        use gpui::{Entity, TestAppContext};
        use project::FakeFs;
        use serde_json::{Value, json};
        use settings::SettingsStore;
        use std::path::Path;
        use util::path;
        async fn open(folder: Value, cx: &mut TestAppContext) -> Entity<Project> {
            cx.update(|cx| {
                let store = SettingsStore::test(cx);
                cx.set_global(store);
            });
            let fs = FakeFs::new(cx.executor());
            fs.insert_tree(path!("/folder"), folder).await;
            let project = Project::test(fs, [Path::new(path!("/folder"))], cx).await;
            cx.run_until_parked();
            project
        }

        async fn is_notes(folder: Value, cx: &mut TestAppContext) -> bool {
            let project = open(folder, cx).await;
            project.read_with(cx, |project, cx| is_folder_of_notes(project, cx))
        }

        #[gpui::test]
        async fn test_a_course_folder_is_for_notes(cx: &mut TestAppContext) {
            assert!(
                is_notes(
                    json!({
                        "Lectures": { "L05.md": "", "L05.pdf": "", "figure.svg": "" },
                        "TD": { "TD4 Exercise 2.md": "", "TD4.tex": "", "solve.py": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_vault_is_for_notes_whatever_it_holds(cx: &mut TestAppContext) {
            assert!(
                is_notes(
                    json!({
                        ".obsidian": { "app.json": "" },
                        "note.md": "",
                        "scripts": { "a.py": "", "b.py": "", "c.py": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_folder_of_code_with_a_readme_is_not_for_notes(cx: &mut TestAppContext) {
            assert!(
                !is_notes(
                    json!({
                        "README.md": "",
                        "src": { "main.rs": "", "lib.rs": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_folder_of_documents_or_nothing_is_for_notes(cx: &mut TestAppContext) {
            assert!(is_notes(json!({ "slides": { "week 1.PDF": "" } }), cx).await);
            assert!(is_notes(json!({}), cx).await);
            assert!(is_notes(json!({ "Lectures": {}, "TD": {} }), cx).await);
            assert!(!is_notes(json!({ "a.txt": "", "Makefile": "" }), cx).await);
            assert!(!is_notes(json!({ ".dockerignore": "" }), cx).await);
        }
    }
    mod new {
        use super::*;
        use gpui::{Entity, TestAppContext};
        use project::FakeFs;
        use serde_json::{Value, json};
        use settings::SettingsStore;
        use std::path::Path;
        use util::path;
        async fn open(folder: Value, cx: &mut TestAppContext) -> Entity<Project> {
            cx.update(|cx| {
                let store = SettingsStore::test(cx);
                cx.set_global(store);
            });
            let fs = FakeFs::new(cx.executor());
            fs.insert_tree(path!("/folder"), folder).await;
            let project = Project::test(fs, [Path::new(path!("/folder"))], cx).await;
            cx.run_until_parked();
            project
        }

        #[gpui::test]
        async fn test_which_folders_are_for_notes(cx: &mut TestAppContext) {
            for (rule, folder, for_notes) in [
                (
                    "a course folder with a script is for notes",
                    json!({
                        "Lectures": { "L05.md": "", "L05.pdf": "", "figure.svg": "" },
                        "TD": { "TD4 Exercise 2.md": "", "TD4.tex": "", "solve.py": "" },
                    }),
                    true,
                ),
                (
                    "a vault is for notes whatever it holds",
                    json!({
                        ".obsidian": { "app.json": "" },
                        "note.md": "",
                        "scripts": { "a.py": "", "b.py": "", "c.py": "" },
                    }),
                    true,
                ),
                (
                    "code with a README is not for notes",
                    json!({ "README.md": "", "src": { "main.rs": "", "lib.rs": "" } }),
                    false,
                ),
                (
                    "documents alone are for notes",
                    json!({ "slides": { "week 1.PDF": "" } }),
                    true,
                ),
                ("an empty folder is for notes", json!({}), true),
                (
                    "empty folders are for notes",
                    json!({ "Lectures": {}, "TD": {} }),
                    true,
                ),
                (
                    "other files without a note are not for notes",
                    json!({ "a.txt": "", "Makefile": "" }),
                    false,
                ),
                (
                    "a hidden file is not nothing",
                    json!({ ".dockerignore": "" }),
                    false,
                ),
            ] {
                let project = open(folder.clone(), cx).await;
                let answer = project.read_with(cx, |project, cx| is_folder_of_notes(project, cx));
                assert_eq!(answer, for_notes, "{rule}: {folder}");
            }
        }
    }
}

#[cfg(test)]
mod fault_9 {
    use super::*;
    mod old {
        use super::*;
        use gpui::{Entity, TestAppContext};
        use project::FakeFs;
        use serde_json::{Value, json};
        use settings::SettingsStore;
        use std::path::Path;
        use util::path;
        async fn open(folder: Value, cx: &mut TestAppContext) -> Entity<Project> {
            cx.update(|cx| {
                let store = SettingsStore::test(cx);
                cx.set_global(store);
            });
            let fs = FakeFs::new(cx.executor());
            fs.insert_tree(path!("/folder"), folder).await;
            let project = Project::test(fs, [Path::new(path!("/folder"))], cx).await;
            cx.run_until_parked();
            project
        }

        async fn is_notes(folder: Value, cx: &mut TestAppContext) -> bool {
            let project = open(folder, cx).await;
            project.read_with(cx, |project, cx| is_folder_of_notes(project, cx))
        }

        #[gpui::test]
        async fn test_a_course_folder_is_for_notes(cx: &mut TestAppContext) {
            assert!(
                is_notes(
                    json!({
                        "Lectures": { "L05.md": "", "L05.pdf": "", "figure.svg": "" },
                        "TD": { "TD4 Exercise 2.md": "", "TD4.tex": "", "solve.py": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_vault_is_for_notes_whatever_it_holds(cx: &mut TestAppContext) {
            assert!(
                is_notes(
                    json!({
                        ".obsidian": { "app.json": "" },
                        "note.md": "",
                        "scripts": { "a.py": "", "b.py": "", "c.py": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_folder_of_code_with_a_readme_is_not_for_notes(cx: &mut TestAppContext) {
            assert!(
                !is_notes(
                    json!({
                        "README.md": "",
                        "src": { "main.rs": "", "lib.rs": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_folder_of_documents_or_nothing_is_for_notes(cx: &mut TestAppContext) {
            assert!(is_notes(json!({ "slides": { "week 1.PDF": "" } }), cx).await);
            assert!(is_notes(json!({}), cx).await);
            assert!(is_notes(json!({ "Lectures": {}, "TD": {} }), cx).await);
            assert!(!is_notes(json!({ "a.txt": "", "Makefile": "" }), cx).await);
            assert!(!is_notes(json!({ ".dockerignore": "" }), cx).await);
        }
    }
    mod new {
        use super::*;
        use gpui::{Entity, TestAppContext};
        use project::FakeFs;
        use serde_json::{Value, json};
        use settings::SettingsStore;
        use std::path::Path;
        use util::path;
        async fn open(folder: Value, cx: &mut TestAppContext) -> Entity<Project> {
            cx.update(|cx| {
                let store = SettingsStore::test(cx);
                cx.set_global(store);
            });
            let fs = FakeFs::new(cx.executor());
            fs.insert_tree(path!("/folder"), folder).await;
            let project = Project::test(fs, [Path::new(path!("/folder"))], cx).await;
            cx.run_until_parked();
            project
        }

        #[gpui::test]
        async fn test_which_folders_are_for_notes(cx: &mut TestAppContext) {
            for (rule, folder, for_notes) in [
                (
                    "a course folder with a script is for notes",
                    json!({
                        "Lectures": { "L05.md": "", "L05.pdf": "", "figure.svg": "" },
                        "TD": { "TD4 Exercise 2.md": "", "TD4.tex": "", "solve.py": "" },
                    }),
                    true,
                ),
                (
                    "a vault is for notes whatever it holds",
                    json!({
                        ".obsidian": { "app.json": "" },
                        "note.md": "",
                        "scripts": { "a.py": "", "b.py": "", "c.py": "" },
                    }),
                    true,
                ),
                (
                    "code with a README is not for notes",
                    json!({ "README.md": "", "src": { "main.rs": "", "lib.rs": "" } }),
                    false,
                ),
                (
                    "documents alone are for notes",
                    json!({ "slides": { "week 1.PDF": "" } }),
                    true,
                ),
                ("an empty folder is for notes", json!({}), true),
                (
                    "empty folders are for notes",
                    json!({ "Lectures": {}, "TD": {} }),
                    true,
                ),
                (
                    "other files without a note are not for notes",
                    json!({ "a.txt": "", "Makefile": "" }),
                    false,
                ),
                (
                    "a hidden file is not nothing",
                    json!({ ".dockerignore": "" }),
                    false,
                ),
            ] {
                let project = open(folder.clone(), cx).await;
                let answer = project.read_with(cx, |project, cx| is_folder_of_notes(project, cx));
                assert_eq!(answer, for_notes, "{rule}: {folder}");
            }
        }
    }
}

#[cfg(test)]
mod fault_10 {
    use super::*;
    mod old {
        use super::*;
        use gpui::{Entity, TestAppContext};
        use project::FakeFs;
        use serde_json::{Value, json};
        use settings::SettingsStore;
        use std::path::Path;
        use util::path;
        async fn open(folder: Value, cx: &mut TestAppContext) -> Entity<Project> {
            cx.update(|cx| {
                let store = SettingsStore::test(cx);
                cx.set_global(store);
            });
            let fs = FakeFs::new(cx.executor());
            fs.insert_tree(path!("/folder"), folder).await;
            let project = Project::test(fs, [Path::new(path!("/folder"))], cx).await;
            cx.run_until_parked();
            project
        }

        async fn is_notes(folder: Value, cx: &mut TestAppContext) -> bool {
            let project = open(folder, cx).await;
            project.read_with(cx, |project, cx| is_folder_of_notes(project, cx))
        }

        #[gpui::test]
        async fn test_a_course_folder_is_for_notes(cx: &mut TestAppContext) {
            assert!(
                is_notes(
                    json!({
                        "Lectures": { "L05.md": "", "L05.pdf": "", "figure.svg": "" },
                        "TD": { "TD4 Exercise 2.md": "", "TD4.tex": "", "solve.py": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_vault_is_for_notes_whatever_it_holds(cx: &mut TestAppContext) {
            assert!(
                is_notes(
                    json!({
                        ".obsidian": { "app.json": "" },
                        "note.md": "",
                        "scripts": { "a.py": "", "b.py": "", "c.py": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_folder_of_code_with_a_readme_is_not_for_notes(cx: &mut TestAppContext) {
            assert!(
                !is_notes(
                    json!({
                        "README.md": "",
                        "src": { "main.rs": "", "lib.rs": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_folder_of_documents_or_nothing_is_for_notes(cx: &mut TestAppContext) {
            assert!(is_notes(json!({ "slides": { "week 1.PDF": "" } }), cx).await);
            assert!(is_notes(json!({}), cx).await);
            assert!(is_notes(json!({ "Lectures": {}, "TD": {} }), cx).await);
            assert!(!is_notes(json!({ "a.txt": "", "Makefile": "" }), cx).await);
            assert!(!is_notes(json!({ ".dockerignore": "" }), cx).await);
        }
    }
    mod new {
        use super::*;
        use gpui::{Entity, TestAppContext};
        use project::FakeFs;
        use serde_json::{Value, json};
        use settings::SettingsStore;
        use std::path::Path;
        use util::path;
        async fn open(folder: Value, cx: &mut TestAppContext) -> Entity<Project> {
            cx.update(|cx| {
                let store = SettingsStore::test(cx);
                cx.set_global(store);
            });
            let fs = FakeFs::new(cx.executor());
            fs.insert_tree(path!("/folder"), folder).await;
            let project = Project::test(fs, [Path::new(path!("/folder"))], cx).await;
            cx.run_until_parked();
            project
        }

        #[gpui::test]
        async fn test_which_folders_are_for_notes(cx: &mut TestAppContext) {
            for (rule, folder, for_notes) in [
                (
                    "a course folder with a script is for notes",
                    json!({
                        "Lectures": { "L05.md": "", "L05.pdf": "", "figure.svg": "" },
                        "TD": { "TD4 Exercise 2.md": "", "TD4.tex": "", "solve.py": "" },
                    }),
                    true,
                ),
                (
                    "a vault is for notes whatever it holds",
                    json!({
                        ".obsidian": { "app.json": "" },
                        "note.md": "",
                        "scripts": { "a.py": "", "b.py": "", "c.py": "" },
                    }),
                    true,
                ),
                (
                    "code with a README is not for notes",
                    json!({ "README.md": "", "src": { "main.rs": "", "lib.rs": "" } }),
                    false,
                ),
                (
                    "documents alone are for notes",
                    json!({ "slides": { "week 1.PDF": "" } }),
                    true,
                ),
                ("an empty folder is for notes", json!({}), true),
                (
                    "empty folders are for notes",
                    json!({ "Lectures": {}, "TD": {} }),
                    true,
                ),
                (
                    "other files without a note are not for notes",
                    json!({ "a.txt": "", "Makefile": "" }),
                    false,
                ),
                (
                    "a hidden file is not nothing",
                    json!({ ".dockerignore": "" }),
                    false,
                ),
            ] {
                let project = open(folder.clone(), cx).await;
                let answer = project.read_with(cx, |project, cx| is_folder_of_notes(project, cx));
                assert_eq!(answer, for_notes, "{rule}: {folder}");
            }
        }
    }
}

#[cfg(test)]
mod fault_11 {
    use super::*;
    mod old {
        use super::*;
        use gpui::{Entity, TestAppContext};
        use project::FakeFs;
        use serde_json::{Value, json};
        use settings::SettingsStore;
        use std::path::Path;
        use util::path;
        async fn open(folder: Value, cx: &mut TestAppContext) -> Entity<Project> {
            cx.update(|cx| {
                let store = SettingsStore::test(cx);
                cx.set_global(store);
            });
            let fs = FakeFs::new(cx.executor());
            fs.insert_tree(path!("/folder"), folder).await;
            let project = Project::test(fs, [Path::new(path!("/folder"))], cx).await;
            cx.run_until_parked();
            project
        }

        async fn is_notes(folder: Value, cx: &mut TestAppContext) -> bool {
            let project = open(folder, cx).await;
            project.read_with(cx, |project, cx| is_folder_of_notes(project, cx))
        }

        #[gpui::test]
        async fn test_a_course_folder_is_for_notes(cx: &mut TestAppContext) {
            assert!(
                is_notes(
                    json!({
                        "Lectures": { "L05.md": "", "L05.pdf": "", "figure.svg": "" },
                        "TD": { "TD4 Exercise 2.md": "", "TD4.tex": "", "solve.py": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_vault_is_for_notes_whatever_it_holds(cx: &mut TestAppContext) {
            assert!(
                is_notes(
                    json!({
                        ".obsidian": { "app.json": "" },
                        "note.md": "",
                        "scripts": { "a.py": "", "b.py": "", "c.py": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_folder_of_code_with_a_readme_is_not_for_notes(cx: &mut TestAppContext) {
            assert!(
                !is_notes(
                    json!({
                        "README.md": "",
                        "src": { "main.rs": "", "lib.rs": "" },
                    }),
                    cx
                )
                .await
            );
        }

        #[gpui::test]
        async fn test_a_folder_of_documents_or_nothing_is_for_notes(cx: &mut TestAppContext) {
            assert!(is_notes(json!({ "slides": { "week 1.PDF": "" } }), cx).await);
            assert!(is_notes(json!({}), cx).await);
            assert!(is_notes(json!({ "Lectures": {}, "TD": {} }), cx).await);
            assert!(!is_notes(json!({ "a.txt": "", "Makefile": "" }), cx).await);
            assert!(!is_notes(json!({ ".dockerignore": "" }), cx).await);
        }
    }
    mod new {
        use super::*;
        use gpui::{Entity, TestAppContext};
        use project::FakeFs;
        use serde_json::{Value, json};
        use settings::SettingsStore;
        use std::path::Path;
        use util::path;
        async fn open(folder: Value, cx: &mut TestAppContext) -> Entity<Project> {
            cx.update(|cx| {
                let store = SettingsStore::test(cx);
                cx.set_global(store);
            });
            let fs = FakeFs::new(cx.executor());
            fs.insert_tree(path!("/folder"), folder).await;
            let project = Project::test(fs, [Path::new(path!("/folder"))], cx).await;
            cx.run_until_parked();
            project
        }

        #[gpui::test]
        async fn test_which_folders_are_for_notes(cx: &mut TestAppContext) {
            for (rule, folder, for_notes) in [
                (
                    "a course folder with a script is for notes",
                    json!({
                        "Lectures": { "L05.md": "", "L05.pdf": "", "figure.svg": "" },
                        "TD": { "TD4 Exercise 2.md": "", "TD4.tex": "", "solve.py": "" },
                    }),
                    true,
                ),
                (
                    "a vault is for notes whatever it holds",
                    json!({
                        ".obsidian": { "app.json": "" },
                        "note.md": "",
                        "scripts": { "a.py": "", "b.py": "", "c.py": "" },
                    }),
                    true,
                ),
                (
                    "code with a README is not for notes",
                    json!({ "README.md": "", "src": { "main.rs": "", "lib.rs": "" } }),
                    false,
                ),
                (
                    "documents alone are for notes",
                    json!({ "slides": { "week 1.PDF": "" } }),
                    true,
                ),
                ("an empty folder is for notes", json!({}), true),
                (
                    "empty folders are for notes",
                    json!({ "Lectures": {}, "TD": {} }),
                    true,
                ),
                (
                    "other files without a note are not for notes",
                    json!({ "a.txt": "", "Makefile": "" }),
                    false,
                ),
                (
                    "a hidden file is not nothing",
                    json!({ ".dockerignore": "" }),
                    false,
                ),
            ] {
                let project = open(folder.clone(), cx).await;
                let answer = project.read_with(cx, |project, cx| is_folder_of_notes(project, cx));
                assert_eq!(answer, for_notes, "{rule}: {folder}");
            }
        }
    }
}
