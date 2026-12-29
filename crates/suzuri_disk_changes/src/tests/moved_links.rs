//! When another file appears after a move, a foldered link still has its original target.
use super::*;
use markdown_live_preview::{LinkedFile, figures_on_page, find_linked_file};
use std::fs;

const MOVED_SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"20\"><rect width=\"40\" height=\"20\" fill=\"#112233\"/></svg>\n";
const LATER_SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"20\"><rect width=\"40\" height=\"20\" fill=\"#bb4400\"/></svg>\n";

// One blue and one orange pixel.
const MOVED_PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0,
    0, 0, 144, 119, 83, 222, 0, 0, 0, 12, 73, 68, 65, 84, 120, 156, 99, 16, 84, 50, 6, 0, 0, 174,
    0, 103, 21, 30, 161, 95, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];
const LATER_PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0,
    0, 0, 144, 119, 83, 222, 0, 0, 0, 12, 73, 68, 65, 84, 120, 156, 99, 216, 237, 194, 0, 0, 2,
    189, 1, 0, 19, 59, 4, 95, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

struct Vault {
    _kept: TempTree,
    workspace: Entity<Workspace>,
    project: Entity<Project>,
    cx: VisualTestContext,
}

impl Vault {
    async fn open(folder: &Path, roots: &[&str], cx: &mut TestAppContext) -> Self {
        init_test(cx);
        cx.executor().allow_parking();
        let kept = keep_elsewhere(cx);
        cx.update(|cx| {
            crate::rename_links::init(kept.path().join("unfinished.json"), cx);
            markdown_live_preview::init(cx);
            assets::Assets.load_test_fonts(cx);
        });
        let fs = RealFs::new(None, cx.executor());
        let paths = roots
            .iter()
            .map(|root| folder.join(root))
            .collect::<Vec<_>>();
        let project = Project::test(fs, paths.iter().map(PathBuf::as_path), cx).await;
        assert_eq!(
            project.read_with(cx, |project, cx| project.visible_worktrees(cx).count()),
            roots.len()
        );
        let window =
            cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
        let cx = VisualTestContext::from_window(window.into(), cx);
        let workspace = window
            .read_with(&cx, |multi, _| multi.workspace().clone())
            .unwrap();
        cx.simulate_resize(gpui::size(gpui::px(1320.), gpui::px(800.)));
        Self {
            _kept: kept,
            workspace,
            project,
            cx,
        }
    }

    async fn reader(&mut self, note: &Path) -> Entity<Editor> {
        let path = self.project.read_with(&self.cx, |project, cx| {
            project.find_project_path(note, cx).unwrap()
        });
        let editor = self
            .workspace
            .update_in(&mut self.cx, |workspace, window, cx| {
                workspace.open_path(path, None, true, window, cx)
            })
            .await
            .unwrap()
            .downcast::<Editor>()
            .unwrap();
        self.cx.run_until_parked();
        editor
    }

    async fn move_entry(&mut self, from: &Path, to: &Path) {
        self.project
            .update(&mut self.cx, |project, cx| {
                let path = project.find_project_path(from, cx).unwrap();
                let entry = project.entry_for_path(&path, cx).unwrap().id;
                let to = project.find_project_path(to, cx).unwrap();
                project.rename_entry(entry, to, cx)
            })
            .await
            .unwrap();
        self.cx.run_until_parked();
        assert!(!from.exists());
        assert!(to.exists());
    }

    async fn duplicate(&mut self, at: &Path, bytes: &[u8]) {
        self.project
            .update(&mut self.cx, |project, cx| {
                let path = project.find_project_path(at, cx).unwrap();
                project.create_entry(path, false, cx)
            })
            .await
            .unwrap();
        fs::write(at, bytes).unwrap();
        self.cx.run_until_parked();
        assert_eq!(fs::read(at).unwrap(), bytes);
    }

    async fn resolve(&mut self, editor: &Entity<Editor>, note: &Path) -> Option<PathBuf> {
        let words = page(editor, &self.cx);
        assert_eq!(words, fs::read_to_string(note).unwrap());
        let links = suzuri_note_text::destinations(&words);
        assert_eq!(links.len(), 1);
        let kind = if words.contains("![[") {
            suzuri_note_text::Written::Embed
        } else {
            suzuri_note_text::Written::Address
        };
        assert_eq!(links[0].written, kind);
        let link = LinkedFile::File(links[0].target(&words));
        self.cx
            .update(|_, cx| find_linked_file(editor, link, cx))
            .await
    }

    async fn check(&mut self, editor: &Entity<Editor>, note: &Path, expected: &Path, bytes: &[u8]) {
        let found = self
            .resolve(editor, note)
            .await
            .expect("a working file link");
        assert_eq!(
            fs::read(&found).unwrap(),
            bytes,
            "selected {found:?} from {}",
            page(editor, &self.cx)
        );
        assert_eq!(found, expected);
        if expected.extension().is_some_and(|ext| ext == "svg") {
            for _ in 0..6 {
                self.cx.run_until_parked();
                self.cx.update(|window, cx| {
                    window.simulate_next_frame(cx);
                    window.refresh();
                    window.draw(cx).clear(cx);
                });
            }
            let shown = self.cx.update(|_, cx| figures_on_page(editor, cx));
            assert_eq!(shown.len(), 1);
            assert_eq!(shown[0].file.as_ref(), expected);
        }
    }
}

async fn moved_reader_and_later_duplicate(
    roots: &[&str],
    cx: &mut TestAppContext,
    fresh_cx: &mut TestAppContext,
) {
    let folder = TempTree::new(json!({
        ".obsidian": {},
        "one": {"sub": {"Control.md": "[c](Notes.md)\n", "Flow": {}}},
        "two": {"sub": {"R.md": "[t](sub/Flow/Notes.md)\n", "Flow": {"Notes.md": "original in two"}}}
    }));
    let root = folder.path();
    let before = root.join("two/sub/R.md");
    let after = root.join("one/sub/R.md");
    let original = root.join("two/sub/Flow/Notes.md");
    let duplicate = root.join("one/sub/Flow/Notes.md");
    let mut vault = Vault::open(root, roots, cx).await;
    let reader = vault.reader(&before).await;
    vault
        .check(&reader, &before, &original, b"original in two")
        .await;
    vault.move_entry(&before, &after).await;
    let reader = vault.reader(&after).await;
    vault
        .check(&reader, &after, &original, b"original in two")
        .await;
    vault.duplicate(&duplicate, b"duplicate in one").await;
    vault
        .check(&reader, &after, &original, b"original in two")
        .await;

    // A different app has no old index. The bare link must see the nearer file.
    let mut fresh = Vault::open(root, roots, fresh_cx).await;
    let control = root.join("one/sub/Control.md");
    let editor = fresh.reader(&control).await;
    fresh
        .check(&editor, &control, &duplicate, b"duplicate in one")
        .await;
    let reader = fresh.reader(&after).await;
    fresh
        .check(&reader, &after, &original, b"original in two")
        .await;
}

#[gpui::test]
async fn test_a_later_duplicate_takes_no_ordinary_link_from_a_moved_reader_one_first(
    cx: &mut TestAppContext,
    fresh_cx: &mut TestAppContext,
) {
    moved_reader_and_later_duplicate(&["one", "two"], cx, fresh_cx).await;
}

#[gpui::test]
async fn test_a_later_duplicate_takes_no_ordinary_link_from_a_moved_reader_two_first(
    cx: &mut TestAppContext,
    fresh_cx: &mut TestAppContext,
) {
    moved_reader_and_later_duplicate(&["two", "one"], cx, fresh_cx).await;
}

async fn picture_reader(vault: &mut Vault, note: &Path, svg: bool) -> Entity<Editor> {
    let editor = vault.reader(note).await;
    if svg {
        let mut languages = Vec::new();
        for (name, grammar) in [
            ("markdown", tree_sitter_md::LANGUAGE.into()),
            ("markdown-inline", tree_sitter_md::INLINE_LANGUAGE.into()),
        ] {
            let language = language::Language::new(grammars::load_config(name), Some(grammar))
                .with_queries(grammars::load_queries(name))
                .expect("the queries of Markdown");
            languages.push(Arc::new(language));
        }
        editor.update(&mut vault.cx, |editor, cx| {
            let buffer = editor
                .buffer()
                .read(cx)
                .as_singleton()
                .expect("the note is one buffer");
            buffer.update(cx, |buffer, cx| {
                let registry = buffer.language_registry().expect("a language registry");
                languages
                    .iter()
                    .for_each(|language| registry.add(language.clone()));
                buffer.set_language(languages.first().cloned(), cx);
            });
        });
    }
    editor
}

async fn check_moved_picture_embed(
    roots: &[&str],
    extension: &str,
    direct: bool,
    cx: &mut TestAppContext,
    after_move: &mut TestAppContext,
    after_duplicate: &mut TestAppContext,
) {
    let svg = extension == "svg";
    let (original, duplicate) = if svg {
        (MOVED_SVG.as_bytes(), LATER_SVG.as_bytes())
    } else {
        (MOVED_PNG, LATER_PNG)
    };
    let folder = TempTree::new(json!({".obsidian": {}, "sub": {"notes": {}, "Flow": {}}}));
    let root = folder.path();
    let note = if direct { "sub/R.md" } else { "sub/notes/R.md" };
    let reader = root.join(note);
    let picture = format!("Flow/pic.{extension}");
    let old = root.join("sub").join(&picture);
    let moved = root.join(&picture);
    fs::write(&reader, format!("Intro\n\n![[{picture}]]\n\nEnd\n")).unwrap();
    fs::write(&old, original).unwrap();
    let mut vault = Vault::open(root, roots, cx).await;
    let editor = picture_reader(&mut vault, &reader, svg).await;
    vault.check(&editor, &reader, &old, original).await;
    vault
        .move_entry(&root.join("sub/Flow"), &root.join("Flow"))
        .await;
    // The existing index can briefly miss a moved file in a nested worktree.
    let live = vault.resolve(&editor, &reader).await;
    let mut reopened = Vault::open(root, roots, after_move).await;
    let current = picture_reader(&mut reopened, &reader, svg).await;
    reopened.check(&current, &reader, &moved, original).await;

    vault.duplicate(&old, duplicate).await;
    let mut fresh = Vault::open(root, roots, after_duplicate).await;
    let current = picture_reader(&mut fresh, &reader, svg).await;
    fresh.check(&current, &reader, &moved, original).await;
    vault.check(&editor, &reader, &moved, original).await;
    assert_eq!(
        live.as_ref(),
        Some(&moved),
        "the first lookup before adding a duplicate"
    );
}

#[gpui::test]
async fn moved_picture_png(
    cx: &mut TestAppContext,
    after_move: &mut TestAppContext,
    after_duplicate: &mut TestAppContext,
) {
    check_moved_picture_embed(&[""], "png", false, cx, after_move, after_duplicate).await;
}

#[gpui::test]
async fn moved_picture_drawn_svg(
    cx: &mut TestAppContext,
    after_move: &mut TestAppContext,
    after_duplicate: &mut TestAppContext,
) {
    check_moved_picture_embed(&[""], "svg", false, cx, after_move, after_duplicate).await;
}

#[gpui::test]
async fn moved_picture_nested_roots(
    cx: &mut TestAppContext,
    after_move: &mut TestAppContext,
    after_duplicate: &mut TestAppContext,
) {
    check_moved_picture_embed(&["sub", ""], "png", false, cx, after_move, after_duplicate).await;
}

#[gpui::test]
async fn moved_picture_direct_control(
    cx: &mut TestAppContext,
    after_move: &mut TestAppContext,
    after_duplicate: &mut TestAppContext,
) {
    check_moved_picture_embed(&[""], "png", true, cx, after_move, after_duplicate).await;
}

#[gpui::test]
async fn moved_picture_under_a_hash_keeps_its_folder(
    cx: &mut TestAppContext,
    after_move: &mut TestAppContext,
    after_duplicate: &mut TestAppContext,
) {
    let words = "![[Flow/pic.png]]\n";
    let folder = TempTree::new(json!({"R.md": words, "old": {"Flow": {}}}));
    let root = folder.path();
    let reader = root.join("R.md");
    let old = root.join("old/Flow/pic.png");
    let moved = root.join("C#/Flow/pic.png");
    let nearer = root.join("pic.png");
    fs::write(&old, MOVED_PNG).unwrap();
    let mut vault = Vault::open(root, &[""], cx).await;
    let editor = vault.reader(&reader).await;
    vault.check(&editor, &reader, &old, MOVED_PNG).await;
    vault.move_entry(&root.join("old"), &root.join("C#")).await;
    let mut reopened = Vault::open(root, &[""], after_move).await;
    let current = reopened.reader(&reader).await;
    reopened.check(&current, &reader, &moved, MOVED_PNG).await;

    vault.duplicate(&nearer, LATER_PNG).await;
    assert_eq!(fs::read(&moved).unwrap(), MOVED_PNG);
    let mut fresh = Vault::open(root, &[""], after_duplicate).await;
    let current = fresh.reader(&reader).await;
    fresh.check(&current, &reader, &moved, MOVED_PNG).await;
    assert_eq!(page(&current, &fresh.cx), words);
    assert_eq!(page(&editor, &vault.cx), words);
}
