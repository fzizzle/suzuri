use super::*;
use crate::note_files::{
    LinkedFile, Lookup, RESCAN_INTERVAL, decoded, existing_file, find_linked_file, hold_next_scan,
    index_count, link_files, scan_count,
};
use gpui::VisualTestContext;
use project::Fs as _;
use suzuri_note_text::destinations;
use workspace::{MultiWorkspace, Workspace};

/// A vault on disk with one of its notes open. Lookups read the disk itself,
/// so the project's fake file system holds the same files at the same paths.
pub(super) struct Vault<'a> {
    pub(super) folder: PathBuf,
    fs: Arc<project::FakeFs>,
    pub(super) workspace: Entity<Workspace>,
    pub(super) editor: Entity<Editor>,
    pub(super) cx: &'a mut VisualTestContext,
    _directory: tempfile::TempDir,
}

impl<'a> Vault<'a> {
    /// `opened` is what the window was opened on: the vault's folder when
    /// empty, or a path in it.
    pub(super) async fn open(
        cx: &'a mut TestAppContext,
        files: &[(&str, &str)],
        note: &str,
        opened: &str,
    ) -> Self {
        Self::open_folder(cx, files, note, opened, true).await
    }

    /// Without the mark of a vault, nothing tells which folder a note belongs
    /// to but what the window was opened on.
    async fn open_folder(
        cx: &'a mut TestAppContext,
        files: &[(&str, &str)],
        note: &str,
        opened: &str,
        is_vault: bool,
    ) -> Self {
        init_test(cx);
        let directory = tempfile::tempdir().expect("failed to create a temp dir");
        let folder =
            std::fs::canonicalize(directory.path()).expect("the temp dir should canonicalize");
        let fs = project::FakeFs::new(cx.executor());
        if is_vault {
            std::fs::create_dir(folder.join(".obsidian")).expect("failed to mark the vault");
        }
        for (path, content) in files {
            write_file(&fs, &folder.join(path), content).await;
        }
        let opened = if opened.is_empty() {
            folder.clone()
        } else {
            folder.join(opened)
        };
        let project = Project::test(fs.clone(), [opened.as_path()], cx).await;
        let registry = project.read_with(cx, |project, _| project.languages().clone());
        registry.add(language::markdown_lang());
        registry.add(markdown_inline_lang());
        // It draws the modals, which a workspace alone does not.
        let (window, cx) =
            cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
        let workspace = window.read_with(cx, |window, _| window.workspace().clone());
        let editor = workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.open_abs_path(folder.join(note), Default::default(), window, cx)
            })
            .await
            .expect("failed to open the note")
            .downcast::<Editor>()
            .expect("a note opens in an editor");
        cx.run_until_parked();
        Self {
            folder,
            fs,
            workspace,
            editor,
            cx,
            _directory: directory,
        }
    }

    pub(super) async fn write(&self, path: &str, content: &str) {
        write_file(&self.fs, &self.folder.join(path), content).await;
    }

    fn found(&self, path: &str) -> Lookup {
        Lookup::Found(self.folder.join(path))
    }

    fn images(&mut self) -> Vec<Lookup> {
        let editor = self.editor.clone();
        images_in(&editor, self.cx)
    }

    /// Any cursor move draws the note's widgets again.
    fn move_cursor(&mut self) {
        self.editor.update_in(self.cx, |editor, window, cx| {
            editor.move_right(&Default::default(), window, cx);
        });
        self.cx.run_until_parked();
    }

    fn active_file(&mut self) -> Option<PathBuf> {
        self.workspace.read_with(self.cx, |workspace, cx| {
            let editor = workspace.active_item_as::<Editor>(cx)?;
            let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
            buffer.read(cx).file()?.file_system_abs_path(cx)
        })
    }

    async fn linked(&mut self, link: LinkedFile) -> Option<PathBuf> {
        let editor = self.editor.clone();
        let file = self.cx.update(|_, cx| find_linked_file(&editor, link, cx));
        file.await
    }

    /// What the box holds after F2 with the cursor in these words.
    async fn press_f2(&mut self, at: &str) -> Result<Option<String>, String> {
        let asked = self.editor.update_in(self.cx, |editor, window, cx| {
            let place = editor.text(cx).find(at).expect("it is in the note") + 1;
            let place = MultiBufferOffset(place);
            editor.change_selections(Default::default(), window, cx, |selections| {
                selections.select_ranges([place..place])
            });
            editor.rename(&editor::actions::Rename, window, cx)
        });
        if let Some(asked) = asked {
            asked.await.map_err(|error| error.to_string())?;
        }
        self.cx.run_until_parked();
        Ok(self.editor.update(self.cx, |editor, cx| {
            let rename = editor.pending_rename()?;
            Some(rename.editor.read(cx).text(cx))
        }))
    }

    /// Types a name into the box and presses Enter.
    async fn enter(&mut self, name: &str) {
        let renamed = self.editor.update_in(self.cx, |editor, window, cx| {
            let rename = editor.pending_rename().expect("the box is open");
            let field = rename.editor.clone();
            field.update(cx, |field, cx| field.set_text(name, window, cx));
            editor.confirm_rename(&editor::actions::ConfirmRename, window, cx)
        });
        renamed
            .expect("there is something to rename")
            .await
            .expect("the file is renamed");
        self.cx.run_until_parked();
    }

    fn scans(&mut self) -> usize {
        self.cx.update(|_, cx| scan_count(cx))
    }
}

async fn write_file(fs: &Arc<project::FakeFs>, path: &Path, content: &str) {
    let folder = path.parent().expect("a file has a folder");
    std::fs::create_dir_all(folder).expect("failed to create a folder");
    std::fs::write(path, content).expect("failed to write a file");
    fs.create_dir(folder)
        .await
        .expect("failed to create a folder");
    fs.insert_file(path, content.as_bytes().to_vec()).await;
}

fn images_in(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> Vec<Lookup> {
    editor.update(cx, |editor, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let mut images = editor
            .addon::<LivePreviewAddon>()
            .expect("live preview is attached")
            .applied_blocks
            .iter()
            .filter_map(|block| {
                Some((
                    block.range.start.to_offset(&snapshot),
                    block.image_file.clone()?,
                ))
            })
            .collect::<Vec<_>>();
        images.sort_by_key(|(start, _)| *start);
        images.into_iter().map(|(_, file)| file).collect()
    })
}

/// F2 on a link renames the file that it leads to, on plain words the note that is open. The box
/// holds the name of that file.
#[gpui::test]
async fn test_f2_renames_the_note_that_is_meant(cx: &mut TestAppContext) {
    let mut vault = Vault::open(
        cx,
        &[
            (
                "Reader.md",
                "# Reader\n\nSee [[Old|that one]], [[None]] and #tag here.\n",
            ),
            ("sub/Old.md", "old\n"),
            ("sub/Old.study", "{}"),
        ],
        "Reader.md",
        "",
    )
    .await;
    for (at, box_holds) in [
        ("that one", Ok(Some("Old"))),
        ("here", Ok(Some("Reader"))),
        ("None", Err("There is no note “None” yet.")),
        ("tag", Ok(None)),
        ("# Reader", Ok(None)),
    ] {
        let held = vault.press_f2(at).await;
        let held = held.as_ref().map(Option::as_deref).map_err(String::as_str);
        assert_eq!(held, box_holds, "{at}");
    }
    for (at, name, renamed) in [
        ("that one", "New", &["sub/New.md", "sub/New.study"][..]),
        ("here", "Writer.md", &["Writer.md"]),
    ] {
        assert!(vault.press_f2(at).await.is_ok(), "{at}");
        vault.enter(name).await;
        for file in renamed {
            let path = vault.folder.join(file);
            assert!(vault.fs.is_file(&path).await, "{at}: {file}");
        }
    }
}

/// What asks about many links at once reads the files first and must then answer as a click does.
/// Of two notes with one name, the same one is meant each time.
#[gpui::test]
async fn test_the_list_of_files_answers_as_a_click_does(cx: &mut TestAppContext) {
    let mut vault = Vault::open(
        cx,
        &[
            ("courses/week/Note.md", "Intro"),
            ("courses/week/Method.md", ""),
            ("courses/Method.md", ""),
            ("courses/week/Proof.md", ""),
            ("courses/b/Proof.md", ""),
            ("courses/week/deeper/Under.md", ""),
            ("courses/b/Same name.md", ""),
            ("courses/a/Same name.md", ""),
            ("Outside.md", ""),
            ("other/Elsewhere.qmd", ""),
            ("attachments/my plot.png", "png"),
            ("courses/week/Exercise 3.md", ""),
            ("courses/week/Exercise 3.pdf", "pdf"),
            ("courses/week/Exercise 3.png", "png"),
        ],
        "courses/week/Note.md",
        "courses",
    )
    .await;
    let folder = vault.folder.join("courses/week");
    let project = vault
        .workspace
        .read_with(vault.cx, |workspace, _| workspace.project().clone());
    let files = vault
        .cx
        .update(|_, cx| link_files(&project, Some(&folder), cx))
        .await;

    let note = |name: &str| LinkedFile::Note(name.into());
    let file = |path: &str| LinkedFile::File(path.into());
    for (link, expected) in [
        // The whole path from the opened folder comes before the note beside this one.
        (note("Method"), Some("courses/Method.md")),
        (note("Proof"), Some("courses/week/Proof.md")),
        (note("Same name"), Some("courses/a/Same name.md")),
        (note("b/Same name"), Some("courses/b/Same name.md")),
        (note("Outside"), Some("Outside.md")),
        (note("Elsewhere"), Some("other/Elsewhere.qmd")),
        (note("Nothing"), None),
        (file("Method.md"), Some("courses/week/Method.md")),
        (file("../Method.md"), Some("courses/Method.md")),
        (file("Under.md"), Some("courses/week/deeper/Under.md")),
        (file("Same%20name.md"), Some("courses/a/Same name.md")),
        (file("my%20plot.png"), Some("attachments/my plot.png")),
        (file("gone.png"), None),
    ] {
        let expected = expected.map(|path| vault.folder.join(path));
        let listed = match &link {
            LinkedFile::Note(name) => files.note(name, Some(&folder), &existing_file),
            LinkedFile::File(path) => files.file(&decoded(path), Some(&folder), &existing_file),
        };
        assert_eq!(vault.linked(link.clone()).await, expected, "{link:?}");
        assert_eq!(listed, expected, "{link:?}");
    }

    // A note, its PDF and its picture often share a name.
    let links = "[[Exercise 3.pdf#page=2]] ![[Exercise 3.png]] [[Exercise 3]]";
    let followed = destinations(links)
        .iter()
        .map(|link| {
            let target = link.target(links);
            files.follow(&target, link.written, Some(&folder), &existing_file)
        })
        .collect::<Vec<_>>();
    let expected =
        ["pdf", "png", "md"].map(|ending| Some(folder.join("Exercise 3").with_extension(ending)));
    assert_eq!(followed, expected);
}

/// A folder of pictures moves into another folder and back. The first click on a picture by name
/// after it returns opens the picture beside the note, not one of the same name in the other
/// folder.
#[gpui::test]
async fn test_a_picture_is_found_by_name_right_after_its_folder_moves_back(
    cx: &mut TestAppContext,
) {
    let mut vault = Vault::open(
        cx,
        &[
            ("one/Week/Reader.md", "Reader\n"),
            ("one/Flow/Notes.md", "of one\n"),
            ("one/img/pic.png", "of one"),
            ("two/Flow/Notes.md", "of two\n"),
            ("two/img/pic.png", "of two"),
            ("two/sub/keep.txt", "x"),
        ],
        "one/Week/Reader.md",
        "",
    )
    .await;
    let folder = vault.folder.clone();
    assert_eq!(
        vault.linked(file("img/pic.png")).await,
        Some(folder.join("one/img/pic.png"))
    );

    move_vault_folder(&mut vault, "one/img", "two/sub/img").await;
    assert_eq!(
        vault.linked(file("sub/img/pic.png")).await,
        Some(folder.join("two/sub/img/pic.png"))
    );

    move_vault_folder(&mut vault, "two/sub/img", "one/img").await;
    assert_eq!(
        vault.linked(file("img/pic.png")).await,
        Some(folder.join("one/img/pic.png"))
    );
}

/// An earlier scan is still pending when Undo puts the folder back. The first click waits for
/// that scan and then for the scan its change asks for, and opens the right picture.
#[gpui::test]
async fn test_a_click_waits_past_an_earlier_scan_for_the_moved_picture(cx: &mut TestAppContext) {
    let mut vault = Vault::open(
        cx,
        &[
            ("one/Week/Reader.md", "Reader\n"),
            ("one/Flow/Notes.md", "of one\n"),
            ("one/img/pic.png", "of one"),
            ("two/Flow/Notes.md", "of two\n"),
            ("two/img/pic.png", "of two"),
            ("two/sub/keep.txt", "x"),
        ],
        "one/Week/Reader.md",
        "",
    )
    .await;
    let folder = vault.folder.clone();
    assert_eq!(
        vault.linked(file("img/pic.png")).await,
        Some(folder.join("one/img/pic.png"))
    );
    move_vault_folder(&mut vault, "one/img", "two/sub/img").await;
    assert_eq!(
        vault.linked(file("sub/img/pic.png")).await,
        Some(folder.join("two/sub/img/pic.png"))
    );

    let release = vault.cx.update(|_, cx| hold_next_scan(cx));
    vault.write("two/sub/other.png", "other").await;
    vault.cx.run_until_parked();
    let editor = vault.editor.clone();
    let earlier = vault
        .cx
        .update(|_, cx| find_linked_file(&editor, file("other.png"), cx));
    vault.cx.run_until_parked();

    move_vault_folder(&mut vault, "two/sub/img", "one/img").await;
    let click = vault
        .cx
        .update(|_, cx| find_linked_file(&editor, file("img/pic.png"), cx));
    release.send(()).unwrap();
    assert_eq!(click.await, Some(folder.join("one/img/pic.png")));
    drop(earlier);
}

/// A picture that is gone stays gone after waiting through an earlier scan and the scan of its
/// removal.
#[gpui::test]
async fn test_a_click_for_a_missing_picture_ends_after_an_earlier_scan(cx: &mut TestAppContext) {
    let mut vault = Vault::open(
        cx,
        &[
            ("one/Week/Reader.md", "Reader\n"),
            ("one/img/pic.png", "of one"),
            ("two/img/pic.png", "of two"),
            ("two/sub/keep.txt", "x"),
        ],
        "one/Week/Reader.md",
        "",
    )
    .await;
    let folder = vault.folder.clone();
    let release = vault.cx.update(|_, cx| hold_next_scan(cx));
    vault.write("two/sub/gone.png", "gone").await;
    vault.cx.run_until_parked();
    let editor = vault.editor.clone();
    let earlier = vault
        .cx
        .update(|_, cx| find_linked_file(&editor, file("gone.png"), cx));
    vault.cx.run_until_parked();

    let path = folder.join("two/sub/gone.png");
    std::fs::remove_file(&path).expect("the picture is removed from disk");
    vault
        .fs
        .remove_file(&path, Default::default())
        .await
        .expect("the picture is removed from the project");
    vault.cx.run_until_parked();
    let click = vault
        .cx
        .update(|_, cx| find_linked_file(&editor, file("gone.png"), cx));
    release.send(()).unwrap();
    assert_eq!(click.await, None);
    drop(earlier);
}

/// A note opened on its own looks for a missing picture again after a while. A click right then
/// waits for that look and opens the picture that arrived.
#[gpui::test]
async fn test_a_click_waits_for_a_missing_picture_to_be_looked_at_again(cx: &mut TestAppContext) {
    let mut vault = Vault::open(
        cx,
        &[("week/Note.md", "Intro\n\n![[plot.png]]\n")],
        "week/Note.md",
        "week/Note.md",
    )
    .await;
    assert_eq!(vault.images(), [Lookup::Missing]);
    vault.write("figures/plot.png", "png").await;
    vault.cx.executor().advance_clock(RESCAN_INTERVAL);
    assert_eq!(
        vault.linked(file("plot.png")).await,
        Some(vault.folder.join("figures/plot.png"))
    );
}

async fn move_vault_folder(vault: &mut Vault<'_>, from: &str, to: &str) {
    std::fs::rename(vault.folder.join(from), vault.folder.join(to))
        .expect("the folder moves on disk");
    let project = vault
        .workspace
        .read_with(vault.cx, |workspace, _| workspace.project().clone());
    let worktree = project.read_with(vault.cx, |project, cx| {
        project.visible_worktrees(cx).next().unwrap().read(cx).id()
    });
    let entry = project.read_with(vault.cx, |project, cx| {
        project
            .entry_for_path(&(worktree, util::rel_path::rel_path(from)).into(), cx)
            .expect("the folder is in the worktree")
            .id
    });
    let moved = project.update(vault.cx, |project, cx| {
        project.rename_entry(entry, (worktree, util::rel_path::rel_path(to)).into(), cx)
    });
    moved.await.expect("the folder moves in the project");
    vault.cx.run_until_parked();
}

#[gpui::test]
async fn test_an_image_in_another_folder_is_found_by_name(cx: &mut TestAppContext) {
    let mut vault = Vault::open(
        cx,
        &[
            (
                "week/Note.md",
                "Intro\n\n![[plot.png|300]]\n\n![a plot](my%20plot.png)\n\n![by label][plot]\n\n[plot]: plot.png\n",
            ),
            ("figures/plot.png", "png"),
            ("figures/my plot.png", "png"),
            (".trash/plot.png", "png"),
        ],
        "week/Note.md",
        "week/Note.md",
    )
    .await;
    let expected = vec![
        vault.found("figures/plot.png"),
        vault.found("figures/my plot.png"),
        vault.found("figures/plot.png"),
    ];
    assert_eq!(vault.images(), expected);
    assert!(vault.cx.debug_bounds("mdlp-missing-file").is_none());
}

#[gpui::test]
async fn test_a_figure_outside_the_opened_folder_is_found(cx: &mut TestAppContext) {
    let mut vault = Vault::open(
        cx,
        &[
            ("courses/week/Note.md", "Intro\n\n![[plot.png]]\n"),
            ("attachments/plot.png", "png"),
        ],
        "courses/week/Note.md",
        "courses",
    )
    .await;

    let found = vault.found("attachments/plot.png");
    assert_eq!(vault.images(), [found]);
}

#[gpui::test]
async fn test_a_missing_image_shows_its_name(cx: &mut TestAppContext) {
    let mut vault = Vault::open(
        cx,
        &[("Note.md", "Intro\n\n![[figures/plot.png]]\n")],
        "Note.md",
        "Note.md",
    )
    .await;
    assert_eq!(vault.images(), [Lookup::Missing]);
    let bounds = vault
        .cx
        .debug_bounds("mdlp-missing-file")
        .expect("a missing image must not be a blank");
    assert!(bounds.size.width > gpui::px(0.) && bounds.size.height > gpui::px(0.));
    assert_eq!(
        crate::note_files::absent_image_text("figures/plot.png", true),
        "plot.png not found"
    );
    assert_eq!(
        crate::note_files::absent_image_text("figures/my%20plot.png", false),
        "my plot.png"
    );
}

/// The editor gives up on blocks that keep shrinking as it lays them out, and
/// panics in a debug build.
#[gpui::test]
async fn test_a_screenful_of_missing_images_can_be_laid_out(cx: &mut TestAppContext) {
    let note = format!("Intro\n{}", "\n![[plot.png]]\n".repeat(100));
    let mut vault = Vault::open(cx, &[("Note.md", &note)], "Note.md", "Note.md").await;
    assert_eq!(vault.images(), vec![Lookup::Missing; 100]);
}

#[gpui::test]
async fn test_an_image_added_later_appears(cx: &mut TestAppContext) {
    let mut vault = Vault::open(
        cx,
        &[("week/Note.md", "Intro\n\n![[plot.png]]\n")],
        "week/Note.md",
        "week/Note.md",
    )
    .await;
    assert_eq!(vault.images(), [Lookup::Missing]);
    vault.write("figures/plot.png", "png").await;

    // Nothing watches the folder of a note opened on its own, and typing must
    // not read it over and over.
    vault.move_cursor();
    assert_eq!(vault.images(), [Lookup::Missing]);
    assert_eq!(vault.scans(), 1);

    vault.cx.executor().advance_clock(RESCAN_INTERVAL);
    vault.move_cursor();
    let expected = [vault.found("figures/plot.png")];
    assert_eq!(vault.images(), expected);
    assert_eq!(vault.scans(), 2);
}

#[gpui::test]
async fn test_an_image_added_to_the_opened_folder_appears_at_once(cx: &mut TestAppContext) {
    let mut vault = Vault::open(
        cx,
        &[("week/Note.md", "Intro\n\n![[plot.png]]\n")],
        "week/Note.md",
        "",
    )
    .await;
    assert_eq!(vault.images(), [Lookup::Missing]);

    vault.write("figures/other.png", "png").await;
    vault.cx.run_until_parked();
    assert_eq!(vault.scans(), 1, "nothing asked for that name");

    vault.write("figures/plot.png", "png").await;
    vault.cx.run_until_parked();
    let expected = [vault.found("figures/plot.png")];
    assert_eq!(vault.images(), expected);
    assert_eq!(vault.scans(), 2);

    let path = vault.folder.join("figures/plot.png");
    std::fs::remove_file(&path).expect("failed to delete the image");
    vault
        .fs
        .remove_file(&path, Default::default())
        .await
        .expect("failed to delete the image");
    vault.cx.run_until_parked();
    assert_eq!(vault.images(), [Lookup::Missing]);
}

#[gpui::test]
async fn test_three_hundred_images_scan_the_folder_once(cx: &mut TestAppContext) {
    let mut note = "Intro\n".to_string();
    let mut files = Vec::new();
    for index in 0..300 {
        // Spaced out so that only a few are drawn, and so decoded, at once.
        note.push_str(&format!("\n![[plot-{index}.png]]\n{}", "\n".repeat(40)));
        files.push(format!("figures/plot-{index}.png"));
    }
    let mut contents = vec![("week/Note.md", note.as_str())];
    contents.extend(files.iter().map(|file| (file.as_str(), "png")));
    let mut vault = Vault::open(cx, &contents, "week/Note.md", "week/Note.md").await;
    let expected = files
        .iter()
        .map(|file| vault.found(file))
        .collect::<Vec<_>>();
    assert_eq!(vault.images(), expected);
    vault.move_cursor();
    assert_eq!(vault.scans(), 1);
}

#[gpui::test]
async fn test_images_in_callouts_and_embeds_are_found_by_name(cx: &mut TestAppContext) {
    let mut vault = Vault::open(
        cx,
        &[
            (
                "week/Note.md",
                "Intro\n\n> [!note] Plot\n> ![[plot.png]]\n\n![[Method]]\n",
            ),
            (
                "methods/Method.md",
                "Text\n\n![[setup.png]]\n\n![[gone.png]]\n",
            ),
            ("figures/plot.png", "png"),
            ("figures/setup.png", "png"),
        ],
        "week/Note.md",
        "week/Note.md",
    )
    .await;
    let mut images = callout_body_editors(&vault.editor, vault.cx)
        .iter()
        .map(|body| images_in(body, vault.cx))
        .collect::<Vec<_>>();
    images.sort_by_key(Vec::len);
    assert_eq!(
        images,
        [
            vec![vault.found("figures/plot.png")],
            vec![vault.found("figures/setup.png"), Lookup::Missing],
        ]
    );
    assert!(vault.cx.debug_bounds("mdlp-missing-file").is_some());
    assert_eq!(vault.scans(), 1);
}

fn draw(vault: &mut Vault) {
    for _ in 0..3 {
        vault.cx.run_until_parked();
        vault.cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    vault.cx.run_until_parked();
}

/// A link that leads nowhere looks a little different, and a click on it says so and makes nothing.
#[gpui::test]
async fn test_a_link_to_a_missing_note(cx: &mut TestAppContext) {
    for link in ["[[Method]]", "[how](Method.md)"] {
        for opened in ["", "Note.md"] {
            let note = format!("top\n\nSee {link} and [[Other#Part]].\n");
            let files = [("Note.md", note.as_str()), ("Other.md", "Other\n")];
            let mut vault = Vault::open(cx, &files, "Note.md", opened).await;
            draw(&mut vault);
            assert!(vault.cx.debug_bounds("mdlp-link").is_some());
            let missing = vault
                .cx
                .debug_bounds("mdlp-missing-link")
                .unwrap_or_else(|| panic!("{link} looks as if it led somewhere"));
            vault
                .cx
                .simulate_click(missing.center(), gpui::Modifiers::none());
            vault.cx.run_until_parked();
            let id = if link.starts_with("[[") {
                "markdown-live-preview-wikilink"
            } else {
                "markdown-live-preview-link"
            };
            let id = workspace::notifications::NotificationId::Named(id.into());
            assert!(
                vault
                    .workspace
                    .read_with(vault.cx, |workspace, _| workspace.has_notification(&id))
            );
            assert_eq!(vault.active_file(), Some(vault.folder.join("Note.md")));
            assert!(!vault.folder.join("Method.md").exists());
        }
    }
}

/// The links of a note are looked for once, and again when a file with such a name comes.
#[gpui::test]
async fn test_a_link_leads_to_a_note_that_came_later(cx: &mut TestAppContext) {
    let files = [("Note.md", "top\n\nSee [[Method]].\n")];
    let mut vault = Vault::open(cx, &files, "Note.md", "").await;
    draw(&mut vault);
    assert!(vault.cx.debug_bounds("mdlp-missing-link").is_some());
    vault.write("Method.md", "Method\n").await;
    draw(&mut vault);
    assert!(vault.cx.debug_bounds("mdlp-missing-link").is_none());
    assert!(vault.cx.debug_bounds("mdlp-link").is_some());
}

#[gpui::test]
async fn test_a_note_opened_alone_follows_a_wikilink(cx: &mut TestAppContext) {
    let mut vault = Vault::open(
        cx,
        &[
            ("week/Note.md", "See [[Method]]\n"),
            ("methods/Method.md", "# Method\n\n## Sampling\n"),
            ("methods/Other.md", "Other\n"),
        ],
        "week/Note.md",
        "week/Note.md",
    )
    .await;
    let note = vault.folder.join("week/Note.md");
    let link = vault.editor.downgrade();

    vault
        .cx
        .update(|window, cx| open_wikilink(&link, "Nowhere", window, cx));
    vault.cx.run_until_parked();
    assert_eq!(vault.active_file(), Some(note));
    let toast =
        workspace::notifications::NotificationId::Named("markdown-live-preview-wikilink".into());
    assert!(
        vault
            .workspace
            .read_with(vault.cx, |workspace, _| workspace.has_notification(&toast))
    );

    vault
        .cx
        .update(|window, cx| open_wikilink(&link, "Method#Sampling", window, cx));
    vault.cx.run_until_parked();
    let method = vault.folder.join("methods/Method.md");
    assert_eq!(vault.active_file(), Some(method));
    let cursor = vault.workspace.read_with(vault.cx, |workspace, cx| {
        let editor = workspace
            .active_item_as::<Editor>(cx)
            .expect("an editor is active")
            .read(cx);
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        editor.selections.newest_anchor().head().to_point(&snapshot)
    });
    assert_eq!(cursor, Point::new(2, 0));

    // A markdown link to a file that is not where it says is found the same way.
    vault
        .cx
        .update(|window, cx| open_markdown_link(&link, "Other.md", window, cx));
    vault.cx.run_until_parked();
    let other = vault.folder.join("methods/Other.md");
    assert_eq!(vault.active_file(), Some(other));
}

fn note(name: &str) -> LinkedFile {
    LinkedFile::Note(name.to_string())
}

fn file(destination: &str) -> LinkedFile {
    LinkedFile::File(destination.to_string())
}

#[gpui::test]
async fn test_a_linked_note_is_the_one_a_click_opens(cx: &mut TestAppContext) {
    let mut vault = Vault::open(
        cx,
        &[
            ("week/Note.md", "See [[Method]]\n"),
            ("Method.md", "top\n"),
            ("week/Method.md", "beside\n"),
            ("other/Proof.md", "elsewhere\n"),
        ],
        "week/Note.md",
        "",
    )
    .await;
    for name in ["Method", "week/Method", "Method.md", "Proof", "Proof#Step"] {
        let link = vault.editor.downgrade();
        vault
            .cx
            .update(|window, cx| open_wikilink(&link, name, window, cx));
        vault.cx.run_until_parked();
        let opened = vault.active_file();
        assert_ne!(opened, Some(vault.folder.join("week/Note.md")), "{name}");
        assert_eq!(vault.linked(note(name)).await, opened, "{name}");
    }
    for name in ["Nowhere", "", "#Step"] {
        assert_eq!(vault.linked(note(name)).await, None, "{name}");
    }
}

#[gpui::test]
async fn test_a_linked_file_is_found_by_name_and_by_path(cx: &mut TestAppContext) {
    let mut vault = Vault::open(
        cx,
        &[
            ("week/Note.md", "Intro\n"),
            ("figures/my plot.png", "png"),
            ("figures/plot.png", "png"),
        ],
        "week/Note.md",
        "week/Note.md",
    )
    .await;
    for (destination, path) in [
        ("../figures/my%20plot.png", "figures/my plot.png"),
        ("plot.png", "figures/plot.png"),
    ] {
        let expected = vault.folder.join(path);
        assert_eq!(vault.linked(file(destination)).await, Some(expected));
    }
    for destination in ["gone.png", "", "https://example.com/plot.png"] {
        assert_eq!(vault.linked(file(destination)).await, None, "{destination}");
    }
}

#[gpui::test]
async fn test_a_note_opened_alone_finds_its_neighbours(cx: &mut TestAppContext) {
    let mut vault = Vault::open_folder(
        cx,
        &[
            ("week/Note.md", "See [[Other]] and [[Above]]\n"),
            ("week/Other.md", "beside\n"),
            ("Above.md", "above\n"),
        ],
        "week/Note.md",
        "week/Note.md",
        false,
    )
    .await;
    let other = vault.folder.join("week/Other.md");
    assert_eq!(vault.linked(note("Other")).await, Some(other));
    assert_eq!(vault.linked(note("Above")).await, None);
}

#[gpui::test]
async fn test_a_note_opened_alone_finds_markdown_neighbours(cx: &mut TestAppContext) {
    let mut vault = Vault::open_folder(
        cx,
        &[
            ("week/Note.md", "See [[Other]] and [[Both]]\n"),
            ("week/Other.markdown", "beside\n"),
            ("week/Both.md", "first\n"),
            ("week/Both.qmd", "second\n"),
            ("week/Both.markdown", "third\n"),
        ],
        "week/Note.md",
        "week/Note.md",
        false,
    )
    .await;
    for (name, path) in [
        ("Other", "week/Other.markdown"),
        ("Both", "week/Both.md"),
        ("Both.qmd", "week/Both.qmd"),
        ("Both.markdown", "week/Both.markdown"),
    ] {
        let expected = vault.folder.join(path);
        assert_eq!(vault.linked(note(name)).await, Some(expected), "{name}");
    }
}

#[gpui::test]
async fn test_closing_the_last_note_drops_the_index(cx: &mut TestAppContext) {
    let vault = Vault::open(
        cx,
        &[
            ("week/Note.md", "Intro\n\n> [!note] Plot\n> ![[plot.png]]\n"),
            ("figures/plot.png", "png"),
        ],
        "week/Note.md",
        "week/Note.md",
    )
    .await;
    let bodies = callout_body_editors(&vault.editor, vault.cx);
    assert_eq!(bodies.len(), 1);
    drop(bodies);

    // A body that scrolled away leaves the index to its note.
    vault.editor.update(vault.cx, |editor, _| {
        for body in &editor
            .addon::<LivePreviewAddon>()
            .expect("live preview is attached")
            .callout_bodies
        {
            body.state.lock().editor = None;
        }
    });
    vault.cx.run_until_parked();
    assert_eq!(vault.cx.update(|_, cx| index_count(cx)), 1);

    let Vault {
        workspace,
        editor,
        cx,
        ..
    } = vault;
    drop(editor);
    workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.active_pane().update(cx, |pane, cx| {
                pane.close_all_items(&Default::default(), window, cx)
            })
        })
        .await
        .expect("failed to close the note");
    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| index_count(cx)), 0);
}

/// macOS writes an accent as a character of its own after the letter, and
/// notes hold the two as one. Both are the same name.
#[gpui::test]
async fn test_accented_names_are_found_however_they_are_written(cx: &mut TestAppContext) {
    let mut vault = Vault::open(
        cx,
        &[
            (
                "week/Note.md",
                "Intro\n\n![[sch\u{e9}ma.png]]\n\n![[SCH\u{c9}MA.png]]\n\n![[caf\u{e9}/plan.png]]\n\n![[re\u{301}sume\u{301}.png]]\n\n![[\u{e9}tude]]\n",
            ),
            ("figures/sche\u{301}ma.png", "png"),
            ("cafe\u{301}/plan.png", "png"),
            ("figures/r\u{e9}sum\u{e9}.png", "png"),
            ("notes/e\u{301}tude.md", "Read this\n"),
        ],
        "week/Note.md",
        "week/Note.md",
    )
    .await;
    let expected = [
        vault.found("figures/sche\u{301}ma.png"),
        vault.found("figures/sche\u{301}ma.png"),
        vault.found("cafe\u{301}/plan.png"),
        vault.found("figures/r\u{e9}sum\u{e9}.png"),
    ];
    assert_eq!(vault.images(), expected);
    let bodies = callout_body_editors(&vault.editor, vault.cx);
    assert_eq!(bodies.len(), 1, "the embedded note is drawn");
}

#[gpui::test]
async fn test_an_accented_file_added_to_the_opened_folder_appears_at_once(cx: &mut TestAppContext) {
    let mut vault = Vault::open(
        cx,
        &[("week/Note.md", "Intro\n\n![[sch\u{e9}ma.png]]\n")],
        "week/Note.md",
        "",
    )
    .await;
    assert_eq!(vault.images(), [Lookup::Missing]);
    vault.write("figures/sche\u{301}ma.png", "png").await;
    vault.cx.run_until_parked();
    let found = vault.found("figures/sche\u{301}ma.png");
    assert_eq!(vault.images(), [found]);
}

#[gpui::test]
async fn test_a_name_as_it_is_written_wins_over_another_spelling(cx: &mut TestAppContext) {
    let mut vault = Vault::open(
        cx,
        &[
            (
                "week/Note.md",
                "Intro\n\n![[sch\u{e9}ma.png]]\n\n![[sche\u{301}ma.png]]\n\n![[Plan.png]]\n\n![[plan.png]]\n",
            ),
            ("figures/sch\u{e9}ma.png", "png"),
            ("figures/sche\u{301}ma.png", "png"),
            ("figures/plan.png", "png"),
        ],
        "week/Note.md",
        "",
    )
    .await;
    // Some disks take the two spellings as one name. There is one file then, and both find it.
    let pictures = std::fs::read_dir(vault.folder.join("figures")).expect("the folder is there");
    let respelled = if pictures.count() == 2 {
        "figures/sch\u{e9}ma.png"
    } else {
        "figures/sche\u{301}ma.png"
    };
    let expected = [
        vault.found("figures/sch\u{e9}ma.png"),
        vault.found(respelled),
        vault.found("figures/plan.png"),
        vault.found("figures/plan.png"),
    ];
    assert_eq!(vault.images(), expected);
}

/// A note that was never saved has no place that a link could begin at. It is answered all the same.
#[gpui::test]
async fn test_a_link_in_a_note_that_was_never_saved(cx: &mut TestAppContext) {
    for opened in ["", "Note.md"] {
        let files = [("Note.md", "top\n"), ("Other.md", "Other\n")];
        let mut vault = Vault::open(cx, &files, "Note.md", opened).await;
        vault.cx.dispatch_action(workspace::NewFile);
        vault.cx.run_until_parked();
        let note = vault
            .workspace
            .read_with(vault.cx, |workspace, cx| {
                workspace.active_item_as::<Editor>(cx)
            })
            .expect("a new note");
        let markdown = vault.workspace.read_with(vault.cx, |workspace, cx| {
            let languages = workspace.project().read(cx).languages().clone();
            languages.language_for_name("Markdown")
        });
        let markdown = markdown.await.expect("the language is there");
        note.update_in(vault.cx, |note, window, cx| {
            note.set_text(
                "top\n\nSee [how](nowhere.md) and [it](Other.md).\n",
                window,
                cx,
            );
            let buffer = note.buffer().read(cx).as_singleton().expect("one text");
            buffer.update(cx, |buffer, cx| buffer.set_language(Some(markdown), cx));
        });
        draw(&mut vault);
        let link = note.downgrade();
        let follow = |target: &'static str, vault: &mut Vault| {
            vault
                .cx
                .update(|window, cx| crate::links::open_markdown_link(&link, target, window, cx));
            vault.cx.run_until_parked();
        };
        let missing = vault.cx.debug_bounds("mdlp-missing-link");
        assert!(missing.is_some(), "it looks as if it led somewhere");
        assert_eq!(
            vault.cx.debug_bounds("mdlp-link").is_some(),
            opened.is_empty()
        );
        follow("nowhere.md", &mut vault);
        let toast =
            workspace::notifications::NotificationId::Named("markdown-live-preview-link".into());
        assert!(
            vault
                .workspace
                .read_with(vault.cx, |workspace, _| workspace.has_notification(&toast))
        );
        assert_eq!(vault.active_file(), None);
        if opened.is_empty() {
            follow("Other.md", &mut vault);
            assert_eq!(vault.active_file(), Some(vault.folder.join("Other.md")));
        }
    }
}

/// Sixty lines of this text, so that a caret on line `n` is at `n * LINE.len()`.
const LINE: &str = "a line of the long note\n";

#[derive(Clone, Copy)]
struct PastedPicture {
    what: &'static str,
    format: gpui::ImageFormat,
    size: (u32, u32),
    caret_line: usize,
    /// The height of the window in pixels.
    window: f32,
    /// The picture fits the window, so it has to be in sight with the caret.
    fits: bool,
    /// The page does not move at all.
    stays: bool,
}

const PASTED_PICTURES: [PastedPicture; 5] = [
    PastedPicture {
        what: "at the foot",
        format: gpui::ImageFormat::Png,
        size: (300, 400),
        caret_line: 60,
        window: 700.,
        fits: true,
        stays: false,
    },
    PastedPicture {
        what: "at the foot, as an svg",
        format: gpui::ImageFormat::Svg,
        size: (300, 400),
        caret_line: 60,
        window: 700.,
        fits: true,
        stays: false,
    },
    PastedPicture {
        what: "taller than the window",
        format: gpui::ImageFormat::Png,
        size: (300, 1600),
        caret_line: 60,
        window: 700.,
        fits: false,
        stays: false,
    },
    PastedPicture {
        what: "in a window of about five lines",
        format: gpui::ImageFormat::Png,
        size: (300, 400),
        caret_line: 60,
        window: 130.,
        fits: false,
        stays: false,
    },
    PastedPicture {
        what: "in the middle, where all fits",
        format: gpui::ImageFormat::Png,
        size: (300, 400),
        caret_line: 1,
        window: 700.,
        fits: true,
        stays: true,
    },
];

/// The window as the reader sees it: the picture and the caret as lines, the lines in sight and
/// where the page stands.
#[derive(Debug)]
struct Sight {
    height: Option<u32>,
    picture: std::ops::Range<f64>,
    caret: std::ops::Range<f64>,
    viewport: std::ops::Range<f64>,
    y: f64,
    line_px: f32,
}

fn is_in_sight(range: &std::ops::Range<f64>, viewport: &std::ops::Range<f64>) -> bool {
    range.start >= viewport.start && range.end <= viewport.end
}

fn picture(format: gpui::ImageFormat, (width, height): (u32, u32)) -> gpui::Image {
    let bytes = match format {
        gpui::ImageFormat::Svg => format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}"><rect width="{width}" height="{height}"/></svg>"#
        )
        .into_bytes(),
        _ => {
            let mut bytes = Vec::new();
            image::RgbaImage::from_pixel(width, height, image::Rgba([200, 60, 60, 255]))
                .write_to(
                    &mut std::io::Cursor::new(&mut bytes),
                    image::ImageFormat::Png,
                )
                .expect("a picture is encoded");
            bytes
        }
    };
    gpui::Image::from_bytes(format, bytes)
}

async fn open_note(cx: &mut TestAppContext, window: f32) -> Vault<'_> {
    let note = LINE.repeat(60);
    let vault = Vault::open(cx, &[("Note.md", &note)], "Note.md", "Note.md").await;
    vault
        .cx
        .simulate_resize(gpui::size(gpui::px(900.), gpui::px(window)));
    vault
}

fn put_caret(vault: &mut Vault, line: usize) {
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        let at = multi_buffer::MultiBufferOffset(line * LINE.len());
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([at..at]);
        });
    });
}

/// Pastes as the app does, where the picture is read after the paste: the paste is dispatched
/// and one frame is drawn before the test lets the background work run.
/// `dispatch_action` would run that work first, and the picture would have its height at once.
fn paste(vault: &mut Vault, picture: &gpui::Image) {
    vault
        .cx
        .update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_image(picture)));
    vault
        .cx
        .update(|window, cx| window.dispatch_action(Box::new(editor::actions::Paste), cx));
    vault.cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

fn sight(vault: &mut Vault) -> Sight {
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        let map = editor.display_snapshot(cx);
        let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
        // Before the paste has been read, there is no picture yet.
        let picture_block = addon
            .applied_blocks
            .iter()
            .find(|block| matches!(block.kind, BlockRenderKind::Image { .. }))
            .map(|block| (block.block_id, block.range.start));
        let height = picture_block
            .and_then(|(block_id, _)| map.block_for_id(BlockId::Custom(block_id)))
            .map(|block| block.height());
        let line_height = editor
            .style(cx)
            .text
            .line_height_in_pixels(window.rem_size());
        let caret = editor.selections.newest_anchor().head();
        let caret = editor.text_span(caret, None, &map, line_height, window, cx);
        let start = match picture_block {
            Some((_, start)) => {
                editor
                    .text_span(start, None, &map, line_height, window, cx)
                    .start
            }
            None => caret.start,
        };
        let y = editor.scroll_position(cx).y;
        let top = map.visual_y_for_row(y);
        let bottom = top + editor.visible_line_count().expect("the note is drawn");
        Sight {
            height,
            picture: start..start + f64::from(height.unwrap_or(0)),
            caret,
            viewport: top..bottom,
            y,
            line_px: f32::from(line_height),
        }
    })
}

async fn paste_at_a_line(cx: &mut TestAppContext, case: PastedPicture) -> Result<(), String> {
    let mut vault = open_note(cx, case.window).await;
    put_caret(&mut vault, case.caret_line);
    draw(&mut vault);
    let before = sight(&mut vault).y;

    paste(&mut vault, &picture(case.format, case.size));
    let first = sight(&mut vault);
    draw(&mut vault);
    let last = sight(&mut vault);

    let mut problems = Vec::new();
    if first.height == last.height {
        problems.push(format!(
            "the height was final in the first frame: {first:?}"
        ));
    }
    if case.stays && last.y != before {
        problems.push(format!("the page moved from {before} to {}", last.y));
    }
    if !is_in_sight(&last.caret, &last.viewport) {
        problems.push("the caret is out of sight".to_string());
    }
    if case.fits && !is_in_sight(&last.picture, &last.viewport) {
        problems.push("the picture is out of sight".to_string());
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!("{}: {}; {last:?}", case.what, problems.join(", ")))
    }
}

#[gpui::test]
async fn test_a_pasted_picture_and_the_caret_are_seen(cx: &mut TestAppContext) {
    let mut failures = Vec::new();
    for case in PASTED_PICTURES {
        if let Err(failure) = paste_at_a_line(cx, case).await {
            failures.push(failure);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn scroll_away(vault: &mut Vault) {
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        editor.set_scroll_position(gpui::point(0., 0.), window, cx);
    });
}

fn click_another_line(vault: &mut Vault) {
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        editor.change_selections(
            editor::SelectionEffects::no_scroll(),
            window,
            cx,
            |selections| {
                selections.select_ranges([
                    multi_buffer::MultiBufferOffset(0)..multi_buffer::MultiBufferOffset(0)
                ]);
            },
        );
    });
}

/// The reader acts after the paste and before the picture has its height; the page stays where
/// the reader put it, and the picture gets its height afterwards.
async fn leave_before_the_height(
    cx: &mut TestAppContext,
    leave: fn(&mut Vault),
) -> Result<(), String> {
    let mut vault = open_note(cx, 700.).await;
    put_caret(&mut vault, 60);
    draw(&mut vault);

    paste(&mut vault, &picture(gpui::ImageFormat::Png, (300, 400)));
    let at_leave = sight(&mut vault);
    leave(&mut vault);
    let left = sight(&mut vault).y;
    draw(&mut vault);
    let last = sight(&mut vault);

    let mut problems = Vec::new();
    if at_leave.height == last.height {
        problems.push(format!(
            "the height was final before the reader left: {at_leave:?}"
        ));
    }
    if last.height.is_none() {
        problems.push("the picture never got its height".to_string());
    }
    if last.y != left {
        problems.push(format!("the page moved from {left} to {}", last.y));
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!("{}; {last:?}", problems.join(", ")))
    }
}

#[gpui::test]
async fn test_a_reader_who_leaves_before_the_height_stays(cx: &mut TestAppContext) {
    let rows: [(&str, fn(&mut Vault)); 2] = [
        ("scrolls away", scroll_away),
        ("clicks another line", click_another_line),
    ];
    let mut failures = Vec::new();
    for (what, leave) in rows {
        if let Err(failure) = leave_before_the_height(cx, leave).await {
            failures.push(format!("{what}: {failure}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A picture is pasted, and then the reader types one letter: the page does not move at that letter.
async fn type_after_a_paste(cx: &mut TestAppContext, window: f32) -> Result<(), String> {
    let mut vault = open_note(cx, window).await;
    put_caret(&mut vault, 60);
    draw(&mut vault);
    paste(&mut vault, &picture(gpui::ImageFormat::Png, (300, 400)));
    draw(&mut vault);
    let before = sight(&mut vault);

    vault.editor.update_in(vault.cx, |editor, window, cx| {
        editor.insert("x", window, cx);
    });
    draw(&mut vault);
    let after = sight(&mut vault);

    let mut problems = Vec::new();
    if !is_in_sight(&before.caret, &before.viewport) {
        problems.push("the caret was out of sight after the paste".to_string());
    }
    if after.y != before.y {
        problems.push(format!(
            "typing moved the page by {} pixels",
            (after.y - before.y) * f64::from(before.line_px)
        ));
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!("{}; {after:?}", problems.join(", ")))
    }
}

#[gpui::test]
async fn test_typing_after_a_pasted_picture_does_not_move_the_page(cx: &mut TestAppContext) {
    let rows = [
        ("at the foot", 700.),
        ("in a window of about five lines", 130.),
    ];
    let mut failures = Vec::new();
    for (what, window) in rows {
        if let Err(failure) = type_after_a_paste(cx, window).await {
            failures.push(format!("{what}: {failure}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
