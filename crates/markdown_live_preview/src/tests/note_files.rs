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

    // Even the header arrives after the first frame in this case.
    vault.cx.executor().set_block_on_ticks(0..=0);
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
async fn a_picture_header_alone_keeps_the_caret_still(cx: &mut TestAppContext) {
    for case in PASTED_PICTURES {
        let mut vault = open_note(cx, case.window).await;
        put_caret(&mut vault, case.caret_line);
        draw(&mut vault);
        vault
            .cx
            .executor()
            .set_block_on_ticks(usize::MAX..=usize::MAX);
        paste(&mut vault, &picture(case.format, case.size));
        let first = sight(&mut vault);
        draw(&mut vault);
        let last = sight(&mut vault);
        assert!(last.height.is_some_and(|rows| rows > 1), "{}", case.what);
        assert_eq!(first.height, last.height, "{}", case.what);
        assert_eq!(first.caret, last.caret, "{}", case.what);
        assert_eq!(first.viewport, last.viewport, "{}", case.what);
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

    // Even the header arrives after the first frame in this case.
    vault.cx.executor().set_block_on_ticks(0..=0);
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

// A picture pasted over marked words. The note is LINE.repeat(60), so line 58 starts at FOOT.

const FOOT: usize = 58 * LINE.len();

/// Words marked near the foot, and the padding the picture gets in front of it and behind it.
#[derive(Clone, Copy)]
struct Marked {
    what: &'static str,
    from: usize,
    to: usize,
    before: &'static str,
    after: &'static str,
}

const MARKED: [Marked; 4] = [
    Marked {
        what: "words inside a line",
        from: FOOT + 2,
        to: FOOT + 7,
        before: "\n\n",
        after: "\n",
    },
    Marked {
        what: "one whole line",
        from: FOOT,
        to: FOOT + LINE.len(),
        before: "\n",
        after: "\n",
    },
    Marked {
        what: "words over two lines",
        from: FOOT + 5,
        to: FOOT + LINE.len() + 5,
        before: "\n\n",
        after: "\n",
    },
    Marked {
        what: "words up to the very end of the note",
        from: FOOT + 5,
        to: 60 * LINE.len(),
        before: "\n\n",
        after: "",
    },
];

fn note_text(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> String {
    editor.read_with(cx, |editor, cx| editor.text(cx))
}

/// Marks each range as a selection with the caret at its start when `backwards`. The last range
/// is the newest.
fn mark_words(
    editor: &Entity<Editor>,
    cx: &mut VisualTestContext,
    marks: &[(std::ops::Range<usize>, bool)],
) {
    editor.update_in(cx, |editor, window, cx| {
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select(
                marks
                    .iter()
                    .enumerate()
                    .map(|(id, (range, backwards))| text::Selection {
                        id,
                        start: multi_buffer::MultiBufferOffset(range.start),
                        end: multi_buffer::MultiBufferOffset(range.end),
                        reversed: *backwards,
                        goal: text::SelectionGoal::None,
                    })
                    .collect(),
            );
        });
    });
}

/// The newest selection: its start, its end, and whether the caret is at the start.
fn newest_mark(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> (usize, usize, bool) {
    editor.update_in(cx, |editor, _, cx| {
        let map = editor.display_snapshot(cx);
        let selection = editor
            .selections
            .newest::<multi_buffer::MultiBufferOffset>(&map);
        (selection.start.0, selection.end.0, selection.reversed)
    })
}

/// Pastes what is on the clipboard with the Paste action, as `paste` does.
fn paste_item(vault: &mut Vault, item: ClipboardItem) {
    vault.cx.update(|_, cx| cx.write_to_clipboard(item));
    vault
        .cx
        .update(|window, cx| window.dispatch_action(Box::new(editor::actions::Paste), cx));
    vault.cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

/// The note's text with the time taken out of the picture's name, so that the rest can be compared.
fn without_stamp(text: &str) -> String {
    let start = text.find("pasted-image-").expect("a pasted picture");
    let end = start + text[start..].find(".png").expect("a png picture");
    format!("{}pasted-image-STAMP{}", &text[..start], &text[end..])
}

/// The note once the picture has taken the place of the words `from..to` in `old`.
fn with_picture(old: &str, marked: Marked) -> String {
    format!(
        "{}{}![](attachments/pasted-image-STAMP.png)\n{}{}",
        &old[..marked.from],
        marked.before,
        marked.after,
        &old[marked.to..]
    )
}

/// What a failed paste must leave behind: the same text, and the same words marked.
fn kept(
    editor: &Entity<Editor>,
    cx: &mut VisualTestContext,
    old: &str,
    marks: (usize, usize, bool),
) -> Vec<String> {
    let mut problems = Vec::new();
    let new = note_text(editor, cx);
    if new != old {
        problems.push(format!("the text is {new:?}"));
    }
    let now = newest_mark(editor, cx);
    if now != marks {
        problems.push(format!("the marks are {now:?}, not {marks:?}"));
    }
    problems
}

async fn paste_over_words(
    cx: &mut TestAppContext,
    marked: Marked,
    backwards: bool,
) -> Result<(), String> {
    let mut vault = open_note(cx, 700.).await;
    mark_words(
        &vault.editor,
        vault.cx,
        &[(marked.from..marked.to, backwards)],
    );
    draw(&mut vault);
    let old = note_text(&vault.editor, vault.cx);
    // Even the header arrives after the first frame in this case.
    vault.cx.executor().set_block_on_ticks(0..=0);
    paste_item(
        &mut vault,
        ClipboardItem::new_image(&picture(gpui::ImageFormat::Png, (300, 400))),
    );
    let first = sight(&mut vault);
    draw(&mut vault);
    let last = sight(&mut vault);
    let new = note_text(&vault.editor, vault.cx);
    let caret = newest_mark(&vault.editor, vault.cx);

    let mut problems = Vec::new();
    if without_stamp(&new) != with_picture(&old, marked) {
        problems.push(format!("the text is {new:?}"));
    }
    if first.height == last.height {
        problems.push("the height was final in the first frame".to_string());
    }
    let caret_at = new.len() - (old.len() - marked.to);
    if (caret.0, caret.1) != (caret_at, caret_at) {
        problems.push(format!("the caret is at {caret:?}, not behind the picture"));
    }
    if !is_in_sight(&last.caret, &last.viewport) {
        problems.push("the caret is out of sight".to_string());
    }
    if !is_in_sight(&last.picture, &last.viewport) {
        problems.push("the picture is out of sight".to_string());
    }

    vault.cx.dispatch_action(editor::actions::Undo);
    draw(&mut vault);
    if note_text(&vault.editor, vault.cx) != old {
        problems.push("one Undo did not give the old text".to_string());
    }
    let undone = newest_mark(&vault.editor, vault.cx);
    if undone != (marked.from, marked.to, backwards) {
        problems.push(format!("after Undo the marks are {undone:?}"));
    }
    vault.cx.dispatch_action(editor::actions::Redo);
    draw(&mut vault);
    if note_text(&vault.editor, vault.cx) != new {
        problems.push("one Redo did not give the picture again".to_string());
    }

    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{}, backwards {backwards}: {}",
            marked.what,
            problems.join(", ")
        ))
    }
}

#[gpui::test]
async fn test_a_picture_takes_the_place_of_words_marked_left_to_right(cx: &mut TestAppContext) {
    let mut failures = Vec::new();
    for marked in MARKED {
        if let Err(failure) = paste_over_words(cx, marked, false).await {
            failures.push(failure);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[gpui::test]
async fn test_a_picture_takes_the_place_of_words_marked_right_to_left(cx: &mut TestAppContext) {
    let mut failures = Vec::new();
    for marked in MARKED {
        if let Err(failure) = paste_over_words(cx, marked, true).await {
            failures.push(failure);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[gpui::test]
async fn test_a_letter_typed_before_the_paste_stays_after_one_undo(cx: &mut TestAppContext) {
    let mut vault = open_note(cx, 700.).await;
    group_edits(&mut vault);
    put_caret(&mut vault, 58);
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        editor.insert("Q", window, cx)
    });
    draw(&mut vault);
    let typed = note_text(&vault.editor, vault.cx);
    assert_eq!(typed.as_bytes()[FOOT], b'Q', "the letter is typed");
    mark_words(&vault.editor, vault.cx, &[(FOOT + 3..FOOT + 8, false)]);
    draw(&mut vault);
    paste_item(
        &mut vault,
        ClipboardItem::new_image(&picture(gpui::ImageFormat::Png, (300, 400))),
    );
    vault.cx.dispatch_action(editor::actions::Undo);
    draw(&mut vault);
    assert_eq!(
        note_text(&vault.editor, vault.cx),
        typed,
        "one Undo leaves the letter"
    );
}

async fn never_saved(cx: &mut TestAppContext) -> Result<(), String> {
    let old = "top\n\nsome words here\n";
    let mut vault = unsaved_note(cx, old).await;
    let at = old.find("words").expect("the word");
    let marks = (at, at + 5, false);
    mark_words(&vault.editor, vault.cx, &[(at..at + 5, false)]);
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        window.focus(&editor.focus_handle(cx), cx)
    });
    paste_item(
        &mut vault,
        ClipboardItem::new_image(&picture(gpui::ImageFormat::Png, (300, 400))),
    );
    let problems = kept(&vault.editor, vault.cx, old, marks);
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join(", "))
    }
}

async fn missing_file(cx: &mut TestAppContext) -> Result<(), String> {
    let mut vault = open_note(cx, 700.).await;
    let marked = MARKED[0];
    mark_words(&vault.editor, vault.cx, &[(marked.from..marked.to, false)]);
    draw(&mut vault);
    let old = note_text(&vault.editor, vault.cx);
    let marks = newest_mark(&vault.editor, vault.cx);
    let gone = vault.folder.join("gone.png");
    let item = ClipboardItem {
        entries: vec![gpui::ClipboardEntry::ExternalPaths(gpui::ExternalPaths(
            [gone].into_iter().collect(),
        ))],
    };
    paste_item(&mut vault, item);
    vault.cx.run_until_parked();
    draw(&mut vault);
    let problems = kept(&vault.editor, vault.cx, &old, marks);
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join(", "))
    }
}

async fn picture_without_bytes(cx: &mut TestAppContext) -> Result<(), String> {
    let mut vault = open_note(cx, 700.).await;
    let marked = MARKED[0];
    mark_words(&vault.editor, vault.cx, &[(marked.from..marked.to, false)]);
    draw(&mut vault);
    let old = note_text(&vault.editor, vault.cx);
    let marks = newest_mark(&vault.editor, vault.cx);
    let empty = gpui::Image::from_bytes(gpui::ImageFormat::Png, Vec::new());
    paste_item(&mut vault, ClipboardItem::new_image(&empty));
    vault.cx.run_until_parked();
    draw(&mut vault);
    let problems = kept(&vault.editor, vault.cx, &old, marks);
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join(", "))
    }
}

/// An attachments folder that cannot be made, in a note with no folder beside it: nothing can
/// be saved, and the words stay.
async fn folder_blocked_beside_no_folder(cx: &mut TestAppContext) -> Result<(), String> {
    let mut vault = open_note(cx, 700.).await;
    std::fs::write(vault.folder.join("attachments"), "a file, not a folder").expect("a file");
    let marked = MARKED[0];
    mark_words(&vault.editor, vault.cx, &[(marked.from..marked.to, false)]);
    draw(&mut vault);
    let old = note_text(&vault.editor, vault.cx);
    let marks = newest_mark(&vault.editor, vault.cx);
    paste_item(
        &mut vault,
        ClipboardItem::new_image(&picture(gpui::ImageFormat::Png, (300, 400))),
    );
    vault.cx.run_until_parked();
    draw(&mut vault);
    let problems = kept(&vault.editor, vault.cx, &old, marks);
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join(", "))
    }
}

async fn marked_cell(cx: &mut TestAppContext) -> Result<(), String> {
    use crate::cells::start_cell_edit;
    const TABLE: &str = "top\n\n| a | b |\n| --- | --- |\n| word | 2 |\n";
    let mut vault = Vault::open(cx, &[("Note.md", TABLE)], "Note.md", "Note.md").await;
    draw(&mut vault);
    let row = TABLE.find("| word").expect("the row");
    let at = multi_buffer::MultiBufferOffset(row + 2);
    let cell = vault.editor.read_with(vault.cx, |editor, cx| {
        let text = editor.buffer().read(cx).snapshot(cx);
        text.anchor_before(at)..text.anchor_after(at)
    });
    let weak = vault.editor.downgrade();
    vault
        .cx
        .update(|window, cx| start_cell_edit(weak, cell, None, window, cx));
    draw(&mut vault);
    let cell_editor = vault.editor.read_with(vault.cx, |editor, _| {
        editor
            .addon::<LivePreviewAddon>()
            .expect("it is a note")
            .open_cell()
            .expect("a cell is open")
            .editor
            .clone()
    });
    let cell_text = note_text(&cell_editor, vault.cx);
    let inner = cell_text.find("word").expect("the word in the cell");
    let cell_marks = (inner, inner + 4, false);
    mark_words(&cell_editor, vault.cx, &[(inner..inner + 4, false)]);
    cell_editor.update_in(vault.cx, |editor, window, cx| {
        window.focus(&editor.focus_handle(cx), cx)
    });
    let note_marks = newest_mark(&vault.editor, vault.cx);
    paste_item(
        &mut vault,
        ClipboardItem::new_image(&picture(gpui::ImageFormat::Png, (300, 400))),
    );
    let mut problems = kept(&cell_editor, vault.cx, &cell_text, cell_marks);
    problems.extend(kept(&vault.editor, vault.cx, TABLE, note_marks));
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join(", "))
    }
}

#[gpui::test]
async fn test_no_words_are_lost_when_a_paste_fails(cx: &mut TestAppContext) {
    let mut failures = Vec::new();
    for (what, result) in [
        ("a note never saved", never_saved(cx).await),
        ("a copied file that is gone", missing_file(cx).await),
        ("a picture without bytes", picture_without_bytes(cx).await),
        ("marked words in a table cell", marked_cell(cx).await),
        (
            "an attachments folder that cannot be made, in a note with no folder beside it",
            folder_blocked_beside_no_folder(cx).await,
        ),
    ] {
        if let Err(failure) = result {
            failures.push(format!("{what}: {failure}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[gpui::test]
async fn test_the_words_become_a_saved_link_when_the_attachments_folder_cannot_be_made(
    cx: &mut TestAppContext,
) {
    let note = LINE.repeat(60);
    let mut vault = Vault::open(cx, &[("Note.md", &note)], "Note.md", "").await;
    std::fs::write(vault.folder.join("attachments"), "a file, not a folder").expect("a file");
    let marked = MARKED[0];
    mark_words(&vault.editor, vault.cx, &[(marked.from..marked.to, false)]);
    draw(&mut vault);
    let old = note_text(&vault.editor, vault.cx);
    paste_item(
        &mut vault,
        ClipboardItem::new_image(&picture(gpui::ImageFormat::Png, (300, 400))),
    );
    vault.cx.run_until_parked();
    draw(&mut vault);
    let new = note_text(&vault.editor, vault.cx);

    let middle = new
        .strip_prefix(&old[..marked.from])
        .and_then(|rest| rest.strip_suffix(&old[marked.to..]));
    let target = middle.and_then(|link| link.strip_prefix("![](")?.strip_suffix(')'));
    let mut problems = Vec::new();
    match target {
        Some(target) => {
            if !vault.fs.is_file(&vault.folder.join(target)).await {
                problems.push(format!("no file was saved for {target:?}"));
            }
        }
        None => problems.push(format!("the words are not replaced by a link: {new:?}")),
    }
    assert!(problems.is_empty(), "{}", problems.join(", "));
}

const DELAYED_NOTE: &str = "top\n\nalpha words here\n\nbeta words later\n\nomega end\n";

fn word_range(text: &str, word: &str) -> std::ops::Range<usize> {
    let start = text.find(word).expect("the word is in the note");
    start..start + word.len()
}

/// The note with the words at `range` replaced by a link to a picture saved beside the note.
fn beside_picture(old: &str, range: std::ops::Range<usize>) -> String {
    format!("{}![](image.png){}", &old[..range.start], &old[range.end..])
}

/// Pastes a picture whose attachments folder cannot be made, so the regular paste saves it
/// beside the note after a wait. The save is still on its way when this returns.
fn start_beside_paste(vault: &mut Vault) {
    std::fs::write(vault.folder.join("attachments"), "a file, not a folder").expect("a file");
    paste_item(
        vault,
        ClipboardItem::new_image(&picture(gpui::ImageFormat::Png, (30, 40))),
    );
}

/// After the delayed paste has finished, the words at `alpha` are the picture, the words at
/// `beta` and the marks on them stay, and one Undo gives the original note and marks back.
async fn check_delayed_paste_with_newer_marks(
    vault: &mut Vault<'_>,
    alpha: std::ops::Range<usize>,
    beta: std::ops::Range<usize>,
) -> Vec<String> {
    let mut problems = Vec::new();
    let expected = beside_picture(DELAYED_NOTE, alpha);
    let new = note_text(&vault.editor, vault.cx);
    if new != expected {
        problems.push(format!("the text is {new:?}, not {expected:?}"));
    }
    if !vault.fs.is_file(&vault.folder.join("image.png")).await {
        problems.push("the picture is not beside the note".to_string());
    }
    let beta_after = word_range(&expected, "beta");
    let marks = newest_mark(&vault.editor, vault.cx);
    if marks != (beta_after.start, beta_after.end, false) {
        problems.push(format!("the newer marks are {marks:?}, not {beta_after:?}"));
    }

    vault.cx.dispatch_action(editor::actions::Undo);
    draw(vault);
    let undone = note_text(&vault.editor, vault.cx);
    if undone != DELAYED_NOTE {
        problems.push(format!("one Undo gave {undone:?}, not the original note"));
    }
    let marks = newest_mark(&vault.editor, vault.cx);
    if marks != (beta.start, beta.end, false) {
        problems.push(format!("after Undo the newer marks are {marks:?}"));
    }
    problems
}

async fn delayed_paste_with_newer_marks(cx: &mut TestAppContext) -> Result<(), String> {
    let mut vault = Vault::open(cx, &[("Note.md", DELAYED_NOTE)], "Note.md", "").await;
    draw(&mut vault);
    let alpha = word_range(DELAYED_NOTE, "alpha");
    let beta = word_range(DELAYED_NOTE, "beta");
    mark_words(&vault.editor, vault.cx, &[(alpha.clone(), false)]);
    draw(&mut vault);
    start_beside_paste(&mut vault);
    // The save is still on its way when the reader marks other words.
    mark_words(&vault.editor, vault.cx, &[(beta.clone(), false)]);
    vault.cx.run_until_parked();
    draw(&mut vault);
    let problems = check_delayed_paste_with_newer_marks(&mut vault, alpha, beta).await;
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join(", "))
    }
}

async fn delayed_paste_with_later_typing(cx: &mut TestAppContext) -> Result<(), String> {
    let mut vault = Vault::open(cx, &[("Note.md", DELAYED_NOTE)], "Note.md", "").await;
    draw(&mut vault);
    let alpha = word_range(DELAYED_NOTE, "alpha");
    mark_words(&vault.editor, vault.cx, &[(alpha.clone(), false)]);
    draw(&mut vault);
    start_beside_paste(&mut vault);
    // The save is still on its way when the reader types at the end of the note.
    put_caret_at(&mut vault, DELAYED_NOTE.len());
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        editor.insert(" later", window, cx)
    });
    vault.cx.run_until_parked();
    draw(&mut vault);

    let mut problems = Vec::new();
    let typed = format!("{DELAYED_NOTE} later");
    let expected = format!("{} later", beside_picture(DELAYED_NOTE, alpha));
    let new = note_text(&vault.editor, vault.cx);
    if new != expected {
        problems.push(format!("the text is {new:?}, not {expected:?}"));
    }
    let marks = newest_mark(&vault.editor, vault.cx);
    if marks != (expected.len(), expected.len(), false) {
        problems.push(format!("the caret is at {marks:?}, not at the typed end"));
    }

    vault.cx.dispatch_action(editor::actions::Undo);
    draw(&mut vault);
    let undone = note_text(&vault.editor, vault.cx);
    if undone != typed {
        problems.push(format!(
            "one Undo gave {undone:?}, not the typed note {typed:?}"
        ));
    }
    let marks = newest_mark(&vault.editor, vault.cx);
    if marks != (typed.len(), typed.len(), false) {
        problems.push(format!(
            "after Undo the caret is at {marks:?}, not at {}",
            typed.len()
        ));
    }

    vault.cx.dispatch_action(editor::actions::Redo);
    draw(&mut vault);
    let redone = note_text(&vault.editor, vault.cx);
    if redone != expected {
        problems.push(format!("one Redo gave {redone:?}, not {expected:?}"));
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join(", "))
    }
}

async fn delayed_paste_with_typing_at_an_edge(cx: &mut TestAppContext) -> Result<(), String> {
    let mut vault = Vault::open(cx, &[("Note.md", DELAYED_NOTE)], "Note.md", "").await;
    draw(&mut vault);
    let alpha = word_range(DELAYED_NOTE, "alpha");
    mark_words(&vault.editor, vault.cx, &[(alpha.clone(), false)]);
    draw(&mut vault);
    start_beside_paste(&mut vault);
    // The save is still on its way when the reader types just after the marked words.
    put_caret_at(&mut vault, alpha.end);
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        editor.insert("++", window, cx)
    });
    vault.cx.run_until_parked();
    draw(&mut vault);

    let mut problems = Vec::new();
    let typed = format!(
        "{}++{}",
        &DELAYED_NOTE[..alpha.end],
        &DELAYED_NOTE[alpha.end..]
    );
    let expected = format!(
        "{}![](image.png)++{}",
        &DELAYED_NOTE[..alpha.start],
        &DELAYED_NOTE[alpha.end..]
    );
    let new = note_text(&vault.editor, vault.cx);
    if new != expected {
        problems.push(format!("the text is {new:?}, not {expected:?}"));
    }
    vault.cx.dispatch_action(editor::actions::Undo);
    draw(&mut vault);
    let undone = note_text(&vault.editor, vault.cx);
    if undone != typed {
        problems.push(format!(
            "one Undo gave {undone:?}, not the typed note {typed:?}"
        ));
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join(", "))
    }
}

async fn delayed_paste_with_typing_inside_the_marks(cx: &mut TestAppContext) -> Result<(), String> {
    let mut vault = Vault::open(cx, &[("Note.md", DELAYED_NOTE)], "Note.md", "").await;
    draw(&mut vault);
    let alpha = word_range(DELAYED_NOTE, "alpha");
    mark_words(&vault.editor, vault.cx, &[(alpha.clone(), false)]);
    draw(&mut vault);
    start_beside_paste(&mut vault);
    // The save is still on its way when the reader writes inside the marked words.
    let inside = alpha.start + 2;
    put_caret_at(&mut vault, inside);
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        editor.insert("ZZ", window, cx)
    });
    vault.cx.run_until_parked();
    draw(&mut vault);

    let mut problems = Vec::new();
    let typed = format!("{}ZZ{}", &DELAYED_NOTE[..inside], &DELAYED_NOTE[inside..]);
    let expected = format!(
        "{}![](image.png){}",
        &DELAYED_NOTE[..alpha.start],
        &typed[alpha.start..]
    );
    let new = note_text(&vault.editor, vault.cx);
    if new != expected {
        problems.push(format!("the text is {new:?}, not {expected:?}"));
    }
    vault.cx.dispatch_action(editor::actions::Undo);
    draw(&mut vault);
    let undone = note_text(&vault.editor, vault.cx);
    if undone != typed {
        problems.push(format!(
            "one Undo gave {undone:?}, not the typed note {typed:?}"
        ));
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join(", "))
    }
}

async fn delayed_paste_from_a_caret(cx: &mut TestAppContext) -> Result<(), String> {
    let mut vault = Vault::open(cx, &[("Note.md", DELAYED_NOTE)], "Note.md", "").await;
    draw(&mut vault);
    let alpha = word_range(DELAYED_NOTE, "alpha");
    let beta = word_range(DELAYED_NOTE, "beta");
    put_caret_at(&mut vault, alpha.start);
    draw(&mut vault);
    start_beside_paste(&mut vault);
    // The save is still on its way when the reader marks other words.
    mark_words(&vault.editor, vault.cx, &[(beta.clone(), false)]);
    vault.cx.run_until_parked();
    draw(&mut vault);

    let mut problems = Vec::new();
    let expected = format!(
        "{}![](image.png){}",
        &DELAYED_NOTE[..alpha.start],
        &DELAYED_NOTE[alpha.start..]
    );
    let new = note_text(&vault.editor, vault.cx);
    if new != expected {
        problems.push(format!("the text is {new:?}, not {expected:?}"));
    }
    let beta_after = word_range(&expected, "beta");
    let marks = newest_mark(&vault.editor, vault.cx);
    if marks != (beta_after.start, beta_after.end, false) {
        problems.push(format!("the newer marks are {marks:?}, not {beta_after:?}"));
    }

    vault.cx.dispatch_action(editor::actions::Undo);
    draw(&mut vault);
    let undone = note_text(&vault.editor, vault.cx);
    if undone != DELAYED_NOTE {
        problems.push(format!("one Undo gave {undone:?}, not the original note"));
    }
    let marks = newest_mark(&vault.editor, vault.cx);
    if marks != (beta.start, beta.end, false) {
        problems.push(format!("after Undo the newer marks are {marks:?}"));
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join(", "))
    }
}

async fn delayed_paste_on_another_computer(cx: &mut TestAppContext) -> Result<(), String> {
    let mut vault = Vault::open(cx, &[("Note.md", DELAYED_NOTE)], "Note.md", "").await;
    vault.editor.update(vault.cx, |editor, cx| {
        let buffer = editor.buffer().read(cx).as_singleton().expect("one text");
        let file = buffer.read(cx).file().cloned();
        let mut file = project::File::from_dyn(file.as_ref())
            .expect("a file")
            .clone();
        file.is_local = false;
        buffer.update(cx, |buffer, cx| buffer.file_updated(Arc::new(file), cx));
    });
    draw(&mut vault);
    let alpha = word_range(DELAYED_NOTE, "alpha");
    let beta = word_range(DELAYED_NOTE, "beta");
    mark_words(&vault.editor, vault.cx, &[(alpha.clone(), false)]);
    draw(&mut vault);
    start_beside_paste(&mut vault);
    mark_words(&vault.editor, vault.cx, &[(beta.clone(), false)]);
    vault.cx.run_until_parked();
    draw(&mut vault);
    let problems = check_delayed_paste_with_newer_marks(&mut vault, alpha, beta).await;
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join(", "))
    }
}

async fn delayed_paste_on_a_folded_heading(cx: &mut TestAppContext) -> Result<(), String> {
    let mut vault = Vault::open(cx, &[("Note.md", HEADING)], "Note.md", "").await;
    draw(&mut vault);
    fold_heading(&mut vault)?;
    let old = note_text(&vault.editor, vault.cx);
    let hidden = HEADING.find("hidden one").expect("the hidden text");
    let marked = 0..hidden + "hidden".len();
    let below = word_range(HEADING, "after");
    mark_words(&vault.editor, vault.cx, &[(marked.clone(), false)]);
    draw(&mut vault);
    still_folded(&mut vault)?;
    start_beside_paste(&mut vault);
    // The reader moves to the line below the fold while the picture is saved.
    mark_words(&vault.editor, vault.cx, &[(below, false)]);
    vault.cx.run_until_parked();
    draw(&mut vault);

    let mut problems = Vec::new();
    let with_picture = note_text(&vault.editor, vault.cx);
    if !vault.fs.is_file(&vault.folder.join("image.png")).await {
        problems.push("the picture is not beside the note".to_string());
    }
    vault.cx.dispatch_action(editor::actions::Undo);
    draw(&mut vault);
    let undone = note_text(&vault.editor, vault.cx);
    if undone != old {
        problems.push(format!("one Undo gave {undone:?}, not {old:?}"));
    }
    if still_folded(&mut vault).is_err() {
        fold_heading(&mut vault)?;
    }
    // The same marks given X give the same words, so the picture took what the reader sees.
    mark_words(&vault.editor, vault.cx, &[(marked, false)]);
    draw(&mut vault);
    still_folded(&mut vault)?;
    paste_item(&mut vault, ClipboardItem::new_string("X".to_string()));
    vault.cx.run_until_parked();
    draw(&mut vault);
    let typed = note_text(&vault.editor, vault.cx);
    let picture_as_x = with_picture.replacen("![](image.png)", "X", 1);
    if letters_of(&picture_as_x) != letters_of(&typed) {
        problems.push(format!(
            "the picture took out other than X does: {with_picture:?} against {typed:?}"
        ));
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join(", "))
    }
}

async fn delayed_paste_from_a_folded_caret(cx: &mut TestAppContext) -> Result<(), String> {
    let mut vault = Vault::open(cx, &[("Note.md", HEADING)], "Note.md", "").await;
    draw(&mut vault);
    fold_heading(&mut vault)?;
    let old = note_text(&vault.editor, vault.cx);
    let at = "# Heading".len();
    put_caret_at(&mut vault, at);
    draw(&mut vault);
    still_folded(&mut vault)?;
    start_beside_paste(&mut vault);
    // The reader moves below the fold while the picture is saved.
    let after = word_range(HEADING, "after");
    mark_words(&vault.editor, vault.cx, &[(after, false)]);
    vault.cx.run_until_parked();
    draw(&mut vault);

    let mut problems = Vec::new();
    let expected = format!("{}![](image.png){}", &HEADING[..at], &HEADING[at..]);
    let new = note_text(&vault.editor, vault.cx);
    if new != expected {
        problems.push(format!("the text is {new:?}, not {expected:?}"));
    }
    let after_now = word_range(&expected, "after");
    let marks = newest_mark(&vault.editor, vault.cx);
    if marks != (after_now.start, after_now.end, false) {
        problems.push(format!("the newer marks are {marks:?}, not {after_now:?}"));
    }
    vault.cx.dispatch_action(editor::actions::Undo);
    draw(&mut vault);
    let undone = note_text(&vault.editor, vault.cx);
    if undone != old {
        problems.push(format!("one Undo gave {undone:?}, not {old:?}"));
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join(", "))
    }
}

async fn delayed_paste_that_cannot_be_saved(cx: &mut TestAppContext) -> Result<(), String> {
    let mut vault = Vault::open(cx, &[("Note.md", DELAYED_NOTE)], "Note.md", "").await;
    draw(&mut vault);
    let alpha = word_range(DELAYED_NOTE, "alpha");
    let beta = word_range(DELAYED_NOTE, "beta");
    mark_words(&vault.editor, vault.cx, &[(alpha, false)]);
    draw(&mut vault);
    // The worktree still believes the picture's name is free, but the folder on disk has a
    // directory there, so the write beside the note fails after the reader has moved on.
    vault.fs.pause_events();
    vault
        .fs
        .create_dir(&vault.folder.join("image.png"))
        .await
        .expect("a folder where the picture would go");
    start_beside_paste(&mut vault);
    mark_words(&vault.editor, vault.cx, &[(beta.clone(), false)]);
    vault.cx.run_until_parked();
    draw(&mut vault);
    let problems = kept(
        &vault.editor,
        vault.cx,
        DELAYED_NOTE,
        (beta.start, beta.end, false),
    );
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join(", "))
    }
}

/// The reader marks other words and the note becomes read-only while the picture is saved. When
/// the save finishes, the note and the newer marks stay as they are.
async fn delayed_paste_after_the_note_became_read_only(
    cx: &mut TestAppContext,
) -> Result<(), String> {
    let mut vault = Vault::open(cx, &[("Note.md", DELAYED_NOTE)], "Note.md", "").await;
    draw(&mut vault);
    let alpha = word_range(DELAYED_NOTE, "alpha");
    let beta = word_range(DELAYED_NOTE, "beta");
    mark_words(&vault.editor, vault.cx, &[(alpha, false)]);
    draw(&mut vault);
    start_beside_paste(&mut vault);
    mark_words(&vault.editor, vault.cx, &[(beta.clone(), false)]);
    vault.editor.update(vault.cx, |editor, cx| {
        editor.set_read_only(true);
        cx.notify();
    });
    vault.cx.run_until_parked();
    draw(&mut vault);
    let mut problems = Vec::new();
    let new = note_text(&vault.editor, vault.cx);
    if new != DELAYED_NOTE {
        problems.push(format!("the text is {new:?}, not {DELAYED_NOTE:?}"));
    }
    let marks = newest_mark(&vault.editor, vault.cx);
    if marks != (beta.start, beta.end, false) {
        problems.push(format!(
            "the newer marks are {marks:?}, not {:?}",
            (beta.start, beta.end, false)
        ));
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join(", "))
    }
}

#[gpui::test]
async fn test_a_delayed_picture_paste_leaves_a_read_only_note_alone(cx: &mut TestAppContext) {
    if let Err(failure) = delayed_paste_after_the_note_became_read_only(cx).await {
        panic!("{failure}");
    }
}

/// A picture whose attachments folder cannot be made is saved beside the note after a wait. What
/// it replaces is what was marked when Paste was pressed: later words, a newer mark and the text
/// typed in the meantime stay, and one Undo takes back only the picture.
#[gpui::test]
async fn test_a_delayed_picture_paste_keeps_later_text_and_the_original_marks(
    cx: &mut TestAppContext,
) {
    let mut failures = Vec::new();
    for (what, result) in [
        (
            "newer words marked",
            delayed_paste_with_newer_marks(cx).await,
        ),
        (
            "later words typed",
            delayed_paste_with_later_typing(cx).await,
        ),
        (
            "typed at the edge of the marks",
            delayed_paste_with_typing_at_an_edge(cx).await,
        ),
        (
            "typed inside the marks",
            delayed_paste_with_typing_inside_the_marks(cx).await,
        ),
        (
            "a caret, then newer words marked",
            delayed_paste_from_a_caret(cx).await,
        ),
        (
            "a note on another computer",
            delayed_paste_on_another_computer(cx).await,
        ),
        (
            "a picture that cannot be saved",
            delayed_paste_that_cannot_be_saved(cx).await,
        ),
    ] {
        if let Err(failure) = result {
            failures.push(format!("{what}: {failure}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A delayed picture pasted over words that reach into a closed fold takes out what the text X
/// takes out, and one Undo gives the folded note back.
#[gpui::test]
async fn test_a_delayed_picture_paste_at_a_folded_heading_takes_only_what_is_marked(
    cx: &mut TestAppContext,
) {
    let mut failures = Vec::new();
    for (what, result) in [
        (
            "words reaching into the fold",
            delayed_paste_on_a_folded_heading(cx).await,
        ),
        (
            "a caret at the folded heading",
            delayed_paste_from_a_folded_caret(cx).await,
        ),
    ] {
        if let Err(failure) = result {
            failures.push(format!("{what}: {failure}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[gpui::test]
async fn test_two_places_marked_only_the_newest_loses_its_words(cx: &mut TestAppContext) {
    let mut vault = open_note(cx, 700.).await;
    let older = 10 * LINE.len() + 2..10 * LINE.len() + 7;
    let marked = MARKED[0];
    mark_words(
        &vault.editor,
        vault.cx,
        &[(older, false), (marked.from..marked.to, false)],
    );
    draw(&mut vault);
    let old = note_text(&vault.editor, vault.cx);
    paste_item(
        &mut vault,
        ClipboardItem::new_image(&picture(gpui::ImageFormat::Png, (300, 400))),
    );
    draw(&mut vault);
    let new = note_text(&vault.editor, vault.cx);
    assert_eq!(
        without_stamp(&new),
        with_picture(&old, marked),
        "only the newest words are replaced"
    );
}

async fn drop_over_words(cx: &mut TestAppContext, backwards: bool) -> Result<(), String> {
    use workspace::Item as _;
    let mut vault = open_note(cx, 700.).await;
    vault.write("beam.png", "png").await;
    let marked = MARKED[0];
    mark_words(
        &vault.editor,
        vault.cx,
        &[(marked.from..marked.to, backwards)],
    );
    draw(&mut vault);
    let old = note_text(&vault.editor, vault.cx);
    let head = if backwards { marked.from } else { marked.to };
    let dropped = gpui::ExternalPaths([vault.folder.join("beam.png")].into_iter().collect());
    let pane = vault
        .workspace
        .read_with(vault.cx, |workspace, _| workspace.active_pane().clone());
    let note = vault.editor.clone();
    let taken = pane.update_in(vault.cx, |pane, window, cx| {
        note.update(cx, |note, cx| note.handle_drop(pane, &dropped, window, cx))
    });
    draw(&mut vault);
    let new = note_text(&vault.editor, vault.cx);
    let expected = format!("{}\n\n![](beam.png)\n\n{}", &old[..head], &old[head..]);
    let mut problems = Vec::new();
    if !taken {
        problems.push("the drop was not taken".to_string());
    }
    if new != expected {
        problems.push(format!("the text is {new:?}"));
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!("backwards {backwards}: {}", problems.join(", ")))
    }
}

#[gpui::test]
async fn test_a_drop_with_words_marked_takes_nothing_out(cx: &mut TestAppContext) {
    let mut failures = Vec::new();
    for backwards in [false, true] {
        if let Err(failure) = drop_over_words(cx, backwards).await {
            failures.push(failure);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A note with each kind of drawing that stands in place of its text, and words around them.
const DRAWN: &str = "Top words\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n\n$$\nx = y\n$$\n\n![](pic.png)\n\n> [!note] Title\n> inside the callout\n\n**bold** words end\n";

/// The byte ranges of the drawings in `DRAWN`.
fn drawings() -> [(&'static str, std::ops::Range<usize>); 5] {
    let table_end = DRAWN.find("| 1 | 2 |").expect("a table") + "| 1 | 2 |".len();
    let formula_end = DRAWN.rfind("$$").expect("a formula") + 2;
    let picture = DRAWN.find("![](pic.png)").expect("a picture");
    let callout_end =
        DRAWN.find("inside the callout").expect("a callout") + "inside the callout".len();
    let bold = DRAWN.find("**bold**").expect("bold words");
    [
        (
            "table",
            DRAWN.find("| a | b |").expect("a table")..table_end,
        ),
        ("formula", DRAWN.find("$$").expect("a formula")..formula_end),
        ("picture", picture..picture + "![](pic.png)".len()),
        (
            "callout",
            DRAWN.find("> [!note]").expect("a callout")..callout_end,
        ),
        ("bold", bold..bold + "**bold**".len()),
    ]
}

async fn open_drawn(cx: &mut TestAppContext) -> Vault<'_> {
    let mut vault = Vault::open(cx, &[("Note.md", DRAWN)], "Note.md", "Note.md").await;
    draw(&mut vault);
    vault
}

fn put_caret_at(vault: &mut Vault, offset: usize) {
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        let at = multi_buffer::MultiBufferOffset(offset);
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([at..at]);
        });
    });
}

/// The text without its whitespace, so that only the letters are compared.
fn letters_of(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// The text with the link of the pasted picture replaced by `with`, or None without a link.
fn with_link_replaced(text: &str, with: &str) -> Option<String> {
    let start = text.find("![](attachments/pasted-image-")?;
    let end = start + text[start..].find(".png)")? + ".png)".len();
    Some(format!("{}{with}{}", &text[..start], &text[end..]))
}

/// In a test nothing is joined by time; the app joins edits made within 300 ms. A row that
/// means two steps must therefore be two steps here, and a row about one step is not joined.
fn group_edits(vault: &mut Vault) {
    vault.editor.update(vault.cx, |editor, cx| {
        editor.buffer().update(cx, |buffer, cx| {
            buffer.set_group_interval(std::time::Duration::from_secs(60), cx)
        });
    });
}

/// Pastes a small picture, and undoes it. The text it made, or the error when one Undo does not
/// give the old text back.
fn picture_step(vault: &mut Vault, old: &str) -> Result<String, String> {
    paste_item(
        vault,
        ClipboardItem::new_image(&picture(gpui::ImageFormat::Png, (30, 40))),
    );
    draw(vault);
    let new = note_text(&vault.editor, vault.cx);
    vault.cx.dispatch_action(editor::actions::Undo);
    draw(vault);
    if note_text(&vault.editor, vault.cx) != old {
        return Err(format!(
            "one Undo did not give the old text: the paste made {new:?}"
        ));
    }
    Ok(new)
}

/// Pastes the text `X` over the marks, and undoes it. The text it made.
fn typed_step(vault: &mut Vault, old: &str) -> Result<String, String> {
    paste_item(vault, ClipboardItem::new_string("X".to_string()));
    draw(vault);
    let typed = note_text(&vault.editor, vault.cx);
    vault.cx.dispatch_action(editor::actions::Undo);
    draw(vault);
    if note_text(&vault.editor, vault.cx) != old {
        return Err("one Undo did not give the old text after X".to_string());
    }
    Ok(typed)
}

/// Folds the heading from its end to the end of the hidden text, as the reader sees it. `Fold`
/// finds no range here; a fold given by hand is the one the reader gets.
fn fold_heading(vault: &mut Vault) -> Result<(), String> {
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        editor.fold_ranges(vec![Point::new(0, 9)..Point::new(2, 10)], false, window, cx);
    });
    draw(vault);
    still_folded(vault)
}

fn still_folded(vault: &mut Vault) -> Result<(), String> {
    let shown = vault
        .editor
        .update(vault.cx, |editor, cx| editor.display_text(cx));
    if shown.contains('⋯') {
        Ok(())
    } else {
        Err(format!("the heading is not folded: {shown:?}"))
    }
}

fn fold_if(vault: &mut Vault, folded: bool) -> Result<(), String> {
    if folded { fold_heading(vault) } else { Ok(()) }
}

fn still_folded_if(vault: &mut Vault, folded: bool) -> Result<(), String> {
    if folded { still_folded(vault) } else { Ok(()) }
}

/// The rows of a picture at each caret: one link where the caret was, and every letter still
/// there.
fn caret_rows(
    vault: &mut Vault,
    old: &str,
    name: &str,
    offsets: &[usize],
    folded: bool,
) -> Vec<String> {
    let mut problems = Vec::new();
    for &offset in offsets {
        put_caret_at(vault, offset);
        draw(vault);
        if let Err(problem) = fold_if(vault, folded) {
            problems.push(format!("{name}, a caret at {offset}: {problem}"));
            continue;
        }
        match picture_step(vault, old) {
            Ok(new) => {
                let one_link = new.matches("pasted-image-").count() == 1;
                let kept = with_link_replaced(&new, "")
                    .is_some_and(|rest| letters_of(&rest) == letters_of(old));
                if !one_link || !kept {
                    problems.push(format!(
                        "{name}, a caret at {offset}: the letters changed beyond the link: {new:?}"
                    ));
                }
            }
            Err(problem) => problems.push(format!("{name}, a caret at {offset}: {problem}")),
        }
    }
    problems
}

/// The rows of words marked: the picture, then the text `X` over the same marks in the same
/// note. The picture takes out what `X` takes out.
fn marks_rows(
    vault: &mut Vault,
    old: &str,
    name: &str,
    rows: &[(&str, std::ops::Range<usize>, bool)],
    folded: bool,
) -> Vec<String> {
    let mut problems = Vec::new();
    for (what, marks, backwards) in rows {
        // The fold comes before the marks, and the check that it is still shut comes after
        // them and before the paste: marks that open it are a fault.
        let shut = fold_if(vault, folded).and_then(|()| {
            mark_words(&vault.editor, vault.cx, &[(marks.clone(), *backwards)]);
            draw(vault);
            still_folded_if(vault, folded)
        });
        if let Err(problem) = shut {
            problems.push(format!("{name}, {what}: {problem}"));
            continue;
        }
        let with_picture = match picture_step(vault, old) {
            Ok(new) => new,
            Err(problem) => {
                problems.push(format!("{name}, {what}: {problem}"));
                continue;
            }
        };
        let shut = fold_if(vault, folded).and_then(|()| {
            mark_words(&vault.editor, vault.cx, &[(marks.clone(), *backwards)]);
            draw(vault);
            still_folded_if(vault, folded)
        });
        if let Err(problem) = shut {
            problems.push(format!("{name}, {what}: {problem}"));
            continue;
        }
        let typed = match typed_step(vault, old) {
            Ok(typed) => typed,
            Err(problem) => {
                problems.push(format!("{name}, {what}: {problem}"));
                continue;
            }
        };
        let same = with_link_replaced(&with_picture, "X")
            .is_some_and(|as_x| letters_of(&as_x) == letters_of(&typed));
        if !same {
            problems.push(format!(
                "{name}, {what}: the picture takes out other than the text X does: {with_picture:?} against {typed:?}"
            ));
        }
    }
    problems
}

/// The words marked from the line above a drawing, into the line below, and over all of it.
fn drawing_marks(
    range: &std::ops::Range<usize>,
) -> [(&'static str, std::ops::Range<usize>, bool); 4] {
    let above = range.start.saturating_sub(5)..range.start;
    let below = range.end..range.end + 5;
    let over = range.start.saturating_sub(5)..range.end + 5;
    [
        ("from the line above", above, false),
        ("into the line below", below, false),
        ("over all of it", over.clone(), false),
        ("over all of it, backwards", over, true),
    ]
}

/// Each drawing in one note, with its rows run in turn: a caret at its start and its end, and the
/// words marked from the line above, into the line below, and over all of it.
#[gpui::test]
async fn test_a_picture_beside_a_drawing_takes_only_what_is_marked(cx: &mut TestAppContext) {
    let mut failures = Vec::new();
    for (name, range) in drawings() {
        let mut vault = open_drawn(cx).await;
        group_edits(&mut vault);
        let old = note_text(&vault.editor, vault.cx);
        failures.extend(caret_rows(
            &mut vault,
            &old,
            name,
            &[range.start, range.end],
            false,
        ));
        failures.extend(marks_rows(
            &mut vault,
            &old,
            name,
            &drawing_marks(&range),
            false,
        ));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

const HEADING: &str = "# Heading\nhidden one\nhidden two\n\nafter the fold\n";

/// A heading with its text folded: a picture at the caret at its end keeps every letter, and the
/// marks from the heading into the hidden text, from inside it to the line below, and over all of
/// it take out what `X` takes out.
#[gpui::test]
async fn test_a_picture_at_a_folded_heading_takes_only_what_is_marked(cx: &mut TestAppContext) {
    let mut vault = Vault::open(cx, &[("Note.md", HEADING)], "Note.md", "Note.md").await;
    draw(&mut vault);
    group_edits(&mut vault);
    let mut failures = Vec::new();
    let old = note_text(&vault.editor, vault.cx);
    let hidden = HEADING.find("hidden one").expect("the hidden text");
    let below = HEADING.find("after the fold").expect("the line below");
    failures.extend(caret_rows(
        &mut vault,
        &old,
        "a folded heading",
        &["# Heading".len()],
        true,
    ));
    let rows = [
        (
            "from the heading into the hidden text",
            0..hidden + "hidden".len(),
            false,
        ),
        (
            "from inside it to the line below",
            hidden + "hidden".len()..below + "after".len(),
            false,
        ),
        ("over all of it", 0..below + "after".len(), false),
        ("over all of it, backwards", 0..below + "after".len(), true),
    ];
    failures.extend(marks_rows(
        &mut vault,
        &old,
        "a folded heading",
        &rows,
        true,
    ));
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A note with properties, a table and text: the places around them where a paste can fail.
const PROPERTIES_AND_TABLE: &str =
    "---\ntitle: One\n---\n\ntop\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n\nend\n";

fn failed_paste_places() -> [(&'static str, usize); 5] {
    let table = PROPERTIES_AND_TABLE.find("| a | b |").expect("a table");
    let table_end = PROPERTIES_AND_TABLE
        .find("| 1 | 2 |")
        .expect("the last row")
        + "| 1 | 2 |".len();
    [
        ("before the properties", 0),
        (
            "after the properties",
            PROPERTIES_AND_TABLE.find("\n\ntop").expect("the text"),
        ),
        ("before the table", table),
        ("at the end of the table", table_end),
        ("on the line under the table", table_end + 1),
    ]
}

fn is_dirty(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> bool {
    editor.read_with(cx, |editor, cx| {
        editor
            .buffer()
            .read(cx)
            .as_singleton()
            .is_some_and(|buffer| buffer.read(cx).is_dirty())
    })
}

/// A paste that fails at `offset` in a saved note leaves the text, and the note, as they were.
async fn failed_paste_in_saved_note(
    cx: &mut TestAppContext,
    offset: usize,
    copied_file: bool,
) -> Result<(), String> {
    let mut vault = Vault::open(
        cx,
        &[("Note.md", PROPERTIES_AND_TABLE)],
        "Note.md",
        "Note.md",
    )
    .await;
    draw(&mut vault);
    put_caret_at(&mut vault, offset);
    draw(&mut vault);
    let old = note_text(&vault.editor, vault.cx);
    let item = if copied_file {
        let gone = vault.folder.join("gone.png");
        ClipboardItem {
            entries: vec![gpui::ClipboardEntry::ExternalPaths(gpui::ExternalPaths(
                [gone].into_iter().collect(),
            ))],
        }
    } else {
        ClipboardItem::new_image(&gpui::Image::from_bytes(gpui::ImageFormat::Png, Vec::new()))
    };
    paste_item(&mut vault, item);
    vault.cx.run_until_parked();
    draw(&mut vault);
    let mut problems = Vec::new();
    let new = note_text(&vault.editor, vault.cx);
    if new != old {
        problems.push(format!("the text is {new:?}"));
    }
    if is_dirty(&vault.editor, vault.cx) {
        problems.push("the note is changed".to_string());
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join(", "))
    }
}

/// A note that was never saved: it has nowhere to save a picture, so a picture leaves it alone.
async fn unsaved_note<'a>(cx: &'a mut TestAppContext, text: &str) -> Vault<'a> {
    let mut vault = Vault::open(cx, &[("Note.md", "top\n")], "Note.md", "Note.md").await;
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
        note.set_text(text, window, cx);
        let buffer = note.buffer().read(cx).as_singleton().expect("one text");
        buffer.update(cx, |buffer, cx| buffer.set_language(Some(markdown), cx));
    });
    vault.editor = note;
    draw(&mut vault);
    vault
}

/// Whether the table is drawn in the note as it is.
fn table_is_drawn(vault: &mut Vault) -> bool {
    vault.editor.read_with(vault.cx, |editor, _| {
        let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
        addon
            .applied_blocks
            .iter()
            .any(|block| matches!(block.kind, BlockRenderKind::Table(_)))
    })
}

/// Gives the note the keys, as the reader has them when pasting.
fn focus_note(vault: &mut Vault) {
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        window.focus(&editor.focus_handle(cx), cx)
    });
}

/// A note never saved, with a table: a picture pasted at the table leaves the text alone. The
/// text `X`, pasted the same way first, shows that the paste reaches this note.
async fn failed_paste_in_unsaved_note(cx: &mut TestAppContext) -> Result<(), String> {
    let mut problems = Vec::new();
    {
        let mut vault = unsaved_note(cx, PROPERTIES_AND_TABLE).await;
        let table = PROPERTIES_AND_TABLE.find("| a | b |").expect("a table");
        put_caret_at(&mut vault, table);
        draw(&mut vault);
        focus_note(&mut vault);
        let old = note_text(&vault.editor, vault.cx);
        paste_item(&mut vault, ClipboardItem::new_string("X".to_string()));
        draw(&mut vault);
        if note_text(&vault.editor, vault.cx) == old {
            problems.push("the text X did not reach the note".to_string());
        }
    }
    let mut vault = unsaved_note(cx, PROPERTIES_AND_TABLE).await;
    let table = PROPERTIES_AND_TABLE.find("| a | b |").expect("a table");
    put_caret_at(&mut vault, table);
    draw(&mut vault);
    if !table_is_drawn(&mut vault) {
        problems.push("the table is not drawn".to_string());
    }
    focus_note(&mut vault);
    let old = note_text(&vault.editor, vault.cx);
    paste_item(
        &mut vault,
        ClipboardItem::new_image(&picture(gpui::ImageFormat::Png, (300, 400))),
    );
    vault.cx.run_until_parked();
    draw(&mut vault);
    let new = note_text(&vault.editor, vault.cx);
    if new != old {
        problems.push(format!("the text is {new:?}"));
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join(", "))
    }
}

/// Before a table, at its end, on the line under it, and before and after the properties: a paste
/// that fails leaves no blank line and no change to the note.
#[gpui::test]
async fn test_a_failed_paste_beside_a_table_or_the_properties_leaves_the_note(
    cx: &mut TestAppContext,
) {
    let mut failures = Vec::new();
    for (place, offset) in failed_paste_places() {
        for (copied_file, what) in [
            (true, "a copied file that has gone"),
            (false, "a picture without bytes"),
        ] {
            if let Err(problem) = failed_paste_in_saved_note(cx, offset, copied_file).await {
                failures.push(format!("{place}, {what}: {problem}"));
            }
        }
    }
    if let Err(problem) = failed_paste_in_unsaved_note(cx).await {
        failures.push(format!("a note never saved, at the table: {problem}"));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A saved note on another computer: its folder is not here, so this path saves nothing. The
/// regular paste saves the picture beside the note through the project, and the marked words
/// become its link.
#[gpui::test]
async fn test_a_picture_over_words_in_a_note_on_another_computer(cx: &mut TestAppContext) {
    let mut vault = Vault::open(
        cx,
        &[("Note.md", "top\n\nsome words here\n")],
        "Note.md",
        "",
    )
    .await;
    vault.editor.update(vault.cx, |editor, cx| {
        let buffer = editor.buffer().read(cx).as_singleton().expect("one text");
        let file = buffer.read(cx).file().cloned();
        let mut file = project::File::from_dyn(file.as_ref())
            .expect("a file")
            .clone();
        file.is_local = false;
        buffer.update(cx, |buffer, cx| buffer.file_updated(Arc::new(file), cx));
    });
    draw(&mut vault);
    mark_words(&vault.editor, vault.cx, &[(10..15, false)]);
    draw(&mut vault);
    paste_item(
        &mut vault,
        ClipboardItem::new_image(&picture(gpui::ImageFormat::Png, (30, 40))),
    );
    vault.cx.run_until_parked();
    draw(&mut vault);
    let new = note_text(&vault.editor, vault.cx);
    let link = new
        .strip_prefix("top\n\nsome ![](")
        .and_then(|rest| rest.split_once(')'));
    match link {
        Some((target, after)) if after.contains(" here") => {
            assert!(
                vault.fs.is_file(&vault.folder.join(target)).await,
                "no file was saved for {target:?}"
            );
        }
        _ => panic!("the words are not replaced by a link: {new:?}"),
    }
}

/// Two copied files, one in the note's folder and one that has gone: the marked words become one
/// link, to the file that is there.
#[gpui::test]
async fn test_of_two_copied_files_one_gone_the_one_there_is_linked(cx: &mut TestAppContext) {
    let mut vault = open_note(cx, 700.).await;
    vault.write("keep.png", "png").await;
    let marked = MARKED[0];
    mark_words(&vault.editor, vault.cx, &[(marked.from..marked.to, false)]);
    draw(&mut vault);
    let old = note_text(&vault.editor, vault.cx);
    let paths = [vault.folder.join("keep.png"), vault.folder.join("gone.png")];
    let item = ClipboardItem {
        entries: vec![gpui::ClipboardEntry::ExternalPaths(gpui::ExternalPaths(
            paths.into_iter().collect(),
        ))],
    };
    paste_item(&mut vault, item);
    draw(&mut vault);
    let new = note_text(&vault.editor, vault.cx);
    let expected = format!(
        "{}{}![](keep.png)\n{}{}",
        &old[..marked.from],
        marked.before,
        marked.after,
        &old[marked.to..]
    );
    assert_eq!(new, expected, "one link, to the file that is there");
}
