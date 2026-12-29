//! A reviewer's trial, not to be kept: the real file list on a real disk, and where the links lead
//! once another file of the name comes.
use super::*;
use project_panel::{ProjectPanel, Undo};
use std::{collections::BTreeMap, fs, path::PathBuf};
use suzuri_note_text::Written;
use workspace::{DraggedSelection, SelectedEntry};

type Vault = BTreeMap<PathBuf, String>;

fn read_all(folder: &Path, found: &mut Vault) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            read_all(&path, found);
        } else {
            let words = fs::read(&path).unwrap_or_default();
            found.insert(path, String::from_utf8_lossy(&words).into_owned());
        }
    }
}

/// Waits until nothing has changed on the disk for a while.
fn quiet(folder: &Path, cx: &mut VisualTestContext) {
    let look = || {
        let mut files = Vault::new();
        read_all(folder, &mut files);
        files
    };
    let mut last = look();
    let mut same = 0;
    for _ in 0..900 {
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(15));
        let now = look();
        let is_writing = now
            .keys()
            .any(|path| path.to_string_lossy().ends_with(".tmp"));
        same = if now == last && !is_writing {
            same + 1
        } else {
            0
        };
        last = now;
        if same == 70 {
            return;
        }
    }
    println!("TRIAL LOOSE never quiet");
}

struct Scene<'a> {
    name: &'a str,
    /// The first part of a path is the opened folder, `one` or `two`.
    files: serde_json::Value,
    has_two: bool,
    note: &'a str,
    drag: (&'a str, &'a str),
    undo: bool,
    /// Links in the file system: where each stands, and what it leads to.
    links: &'a [(&'a str, &'a str)],
    /// Files that come afterwards, one after another.
    make: &'a [&'a str],
}

async fn play(scene: Scene<'_>, cx: &mut TestAppContext) {
    init_test(cx);
    cx.executor().allow_parking();
    let folder = TempTree::new(scene.files);
    for (link, real) in scene.links {
        std::os::unix::fs::symlink(folder.path().join(real), folder.path().join(link)).unwrap();
    }
    let kept = keep_elsewhere(cx);
    cx.update(|cx| crate::rename_links::init(kept.path().join("unfinished.json"), cx));
    let real = RealFs::new(None, cx.executor());
    let (workspace, _first, mut window) =
        open_window(real, &folder.path().join("one"), "First.md", cx).await;
    let cx = &mut window;
    let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
    let said = std::rc::Rc::<std::cell::RefCell<Vec<String>>>::default();
    cx.update(|_, cx| {
        let said = said.clone();
        cx.subscribe(&project, move |_, event, _| {
            if let project::Event::Toast { message, .. } = event {
                said.borrow_mut().push(message.clone());
            }
        })
        .detach();
    });
    let mut worktrees = vec![project.read_with(cx, |project, cx| {
        project.visible_worktrees(cx).next().unwrap().read(cx).id()
    })];
    if scene.has_two {
        let two = folder.path().join("two");
        let added = project.update(cx, |project, cx| {
            project.find_or_create_worktree(two, true, cx)
        });
        let (added, _) = added.await.unwrap();
        worktrees.push(added.read_with(cx, |added, _| added.id()));
    }
    let panel = workspace.update_in(cx, ProjectPanel::new);
    quiet(folder.path(), cx);
    let place = |path: &str| {
        let (root, inside) = path.split_once('/').unwrap_or((path, ""));
        let worktree = worktrees[(root == "two") as usize];
        (worktree, inside.to_string())
    };
    let selected = |path: &str, cx: &mut VisualTestContext| {
        let (worktree_id, inside) = place(path);
        project.read_with(cx, |project, cx| {
            let path: project::ProjectPath = (worktree_id, rel_path(&inside)).into();
            let entry_id = project.entry_for_path(&path, cx).unwrap().id;
            SelectedEntry {
                worktree_id,
                entry_id,
            }
        })
    };
    let name = scene.name;
    let mut note = scene.note.to_string();
    let source = selected(scene.drag.0, cx);
    let target = selected(scene.drag.1, cx).entry_id;
    tell(
        name,
        "at first",
        &workspace,
        &project,
        folder.path(),
        place(&note),
        cx,
    )
    .await;
    panel.update_in(cx, |panel, window, cx| {
        let drag = DraggedSelection {
            active_selection: source,
            marked_selections: vec![source].into(),
        };
        panel.drag_onto(&drag, target, false, window, cx);
    });
    quiet(folder.path(), cx);
    let dragged = scene.drag.0.rsplit('/').next().unwrap();
    let arrived = format!("{}/{dragged}", scene.drag.1);
    let has_moved = folder.path().join(&arrived).exists();
    println!(
        "TRIAL LOOSE {name}: {} dragged onto {}: moved {has_moved}, asked {:?}, says {:?}",
        scene.drag.0,
        scene.drag.1,
        cx.pending_prompt().map(|(message, _)| message),
        said.take()
    );
    if !has_moved {
        return;
    }
    let before = note.clone();
    if let Some(rest) = scene.note.strip_prefix(&format!("{}/", scene.drag.0)) {
        note = format!("{arrived}/{rest}");
    } else if scene.note == scene.drag.0 {
        note = arrived;
    }
    tell(
        name,
        "after the drag",
        &workspace,
        &project,
        folder.path(),
        place(&note),
        cx,
    )
    .await;
    if scene.undo {
        panel.update_in(cx, |panel, window, cx| panel.undo(&Undo, window, cx));
        quiet(folder.path(), cx);
        note = before;
        tell(
            name,
            "after its Undo",
            &workspace,
            &project,
            folder.path(),
            place(&note),
            cx,
        )
        .await;
    }
    for made in scene.make {
        let path = folder.path().join(made);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "later\n").unwrap();
        quiet(folder.path(), cx);
        let step = format!("then {made} is made");
        tell(
            name,
            &step,
            &workspace,
            &project,
            folder.path(),
            place(&note),
            cx,
        )
        .await;
    }
}

/// The words of the note, and where each of its links opens.
async fn tell(
    name: &str,
    step: &str,
    workspace: &Entity<Workspace>,
    project: &Entity<Project>,
    folder: &Path,
    (worktree, note): (project::WorktreeId, String),
    cx: &mut VisualTestContext,
) {
    let editor = workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.open_path((worktree, rel_path(&note)), None, true, window, cx)
        })
        .await
        .unwrap()
        .downcast::<Editor>()
        .unwrap();
    let words = page(&editor, cx);
    let full = project.read_with(cx, |project, cx| {
        let worktree = project.worktree_for_id(worktree, cx).unwrap();
        worktree.read(cx).absolutize(rel_path(&note))
    });
    let short = |path: Option<PathBuf>| {
        path.map(|path| {
            path.strip_prefix(folder)
                .unwrap_or(&path)
                .display()
                .to_string()
        })
        .unwrap_or("NOTHING".into())
    };
    let mut opened = Vec::new();
    for link in suzuri_note_text::destinations(&words) {
        let written = words[link.range.clone()].to_string();
        let is_pdf = written.ends_with(".pdf");
        if link.written == Written::Property && !is_pdf {
            // The lookup of the Line, over the notes that the app lists.
            let files =
                cx.update(|_, cx| markdown_live_preview::link_files(project, full.parent(), cx));
            let files = files.await;
            let notes = files.notes.iter().map(|(_, path)| path);
            let found =
                suzuri_note_text::named_by_line(&written, &full, notes, |path| path.as_path());
            opened.push(format!("book {written} -> {}", short(found.cloned())));
            continue;
        }
        let kind = link.written;
        let link = match link.written {
            Written::Wiki => markdown_live_preview::LinkedFile::Note(written.clone()),
            _ => markdown_live_preview::LinkedFile::File(written.clone()),
        };
        let found = cx
            .update(|_, cx| markdown_live_preview::find_linked_file(&editor, link, cx))
            .await;
        opened.push(format!("{kind:?} {written} -> {}", short(found)));
    }
    println!("TRIAL LOOSE {name}: {step}: {words:?} opens {opened:?}");
}

macro_rules! scenes {
    ($($test:ident $scene:expr;)*) => {$(
        #[gpui::test]
        async fn $test(cx: &mut TestAppContext) {
            play($scene, cx).await;
            panic!("printed on purpose");
        }
    )*};
}

scenes! {
    trial_loose_undo Scene {
        name: "(a) moved and undone in the list",
        files: json!({"one": {
            "First.md": "x\n",
            "Reader.md": "[[Flow/Notes]] [[Heat/Notes]] [f](Flow/Notes.md)\n",
            "Flow": {"Notes.md": "flow\n"}, "Heat": {"Notes.md": "heat\n"},
            "sub": {"keep.txt": "x"}, "Algebra": {"keep.txt": "x"},
        }}),
        has_two: false,
        note: "one/Reader.md",
        drag: ("one/Flow", "one/sub"),
        undo: true,
        links: &[],
        make: &["one/Algebra/Notes.md"],
    };
    trial_loose_moved Scene {
        name: "(a2) moved, not undone",
        files: json!({"one": {
            "First.md": "x\n",
            "Reader.md": "[[Flow/Notes]] [f](Flow/Notes.md)\n",
            "Flow": {"Notes.md": "flow\n"}, "sub": {"keep.txt": "x"},
        }}),
        has_two: false,
        note: "one/Reader.md",
        drag: ("one/Flow", "one/sub"),
        undo: false,
        links: &[],
        make: &["one/Algebra/Notes.md", "one/Flow/Notes.md"],
    };
    trial_loose_sign_other_place Scene {
        name: "(b1) folder with #, later a note elsewhere",
        files: json!({"one": {
            "First.md": "x\n",
            "Reader.md": "[[Flow/Notes]] [f](Flow/Notes.md)\n",
            "Flow": {"Notes.md": "flow\n"}, "C#": {"keep.txt": "x"},
        }}),
        has_two: false,
        note: "one/Reader.md",
        drag: ("one/Flow", "one/C#"),
        undo: false,
        links: &[],
        make: &["one/Algebra/Notes.md"],
    };
    trial_loose_sign_old_path Scene {
        name: "(b1) folder with #, later a note at the old path",
        files: json!({"one": {
            "First.md": "x\n",
            "Reader.md": "[[Flow/Notes]] [f](Flow/Notes.md)\n",
            "Flow": {"Notes.md": "flow\n"}, "C#": {"keep.txt": "x"},
        }}),
        has_two: false,
        note: "one/Reader.md",
        drag: ("one/Flow", "one/C#"),
        undo: false,
        links: &[],
        make: &["one/Flow/Notes.md"],
    };
    trial_loose_sign_book Scene {
        name: "(b1) book: and sheet:, folder with #",
        files: json!({"one": {
            "First.md": "x\n",
            "Reader.md": "---\nbook: \"[[Flow/Laws]]\"\nsheet: \"[[Flow/Sheet.pdf]]\"\n---\n$a = b$\n",
            "Flow": {"Laws.md": "# Heat\n\n$$\na = b\n$$\n", "Sheet.pdf": "pdf"},
            "C#": {"keep.txt": "x"},
        }}),
        has_two: false,
        note: "one/Reader.md",
        drag: ("one/Flow", "one/C#"),
        undo: false,
        links: &[],
        make: &["one/Flow/Laws.md", "one/Flow/Sheet.pdf"],
    };
    trial_loose_book_plain Scene {
        name: "(b1, for comparison) book: and sheet:, a folder without #",
        files: json!({"one": {
            "First.md": "x\n",
            "Reader.md": "---\nbook: \"[[Flow/Laws]]\"\nsheet: \"[[Flow/Sheet.pdf]]\"\n---\n$a = b$\n",
            "Flow": {"Laws.md": "# Heat\n\n$$\na = b\n$$\n", "Sheet.pdf": "pdf"},
            "sub": {"keep.txt": "x"},
        }}),
        has_two: false,
        note: "one/Reader.md",
        drag: ("one/Flow", "one/sub"),
        undo: false,
        links: &[],
        make: &["one/Flow/Laws.md", "one/Flow/Sheet.pdf"],
    };
    trial_loose_note_in_the_target Scene {
        name: "(c) the linking note lies in the folder that Flow is dragged into",
        files: json!({"one": {
            "First.md": "x\n",
            "Flow": {"Notes.md": "flow\n"},
            "sub": {"Reader.md": "[[Flow/Notes]] [f](../Flow/Notes.md)\n"},
        }}),
        has_two: false,
        note: "one/sub/Reader.md",
        drag: ("one/Flow", "one/sub"),
        undo: false,
        links: &[],
        make: &["one/Algebra/Notes.md", "one/Flow/Notes.md"],
    };
    trial_loose_two_folders Scene {
        name: "(b2) two opened folders with the same path",
        files: json!({
            "one": {"First.md": "x\n", "Notes.md": "of one\n", "sub": {"Flow": {"Notes.md": "of one\n"}}},
            "two": {
                "Flow": {"Notes.md": "of two\n", "Reader.md": "[[Flow/Notes]]\n"},
                "sub": {"keep.txt": "x"},
            },
        }),
        has_two: true,
        note: "two/Flow/Reader.md",
        drag: ("two/Flow", "two/sub"),
        undo: false,
        links: &[],
        make: &["two/Flow/Notes.md"],
    };
    trial_loose_other_folder Scene {
        name: "(d) a link inside one, and a folder of the same name moves in two",
        files: json!({
            "one": {
                "First.md": "x\n",
                "Flow": {"Notes.md": "of one\n"},
                "Week 1": {"Reader.md": "[t](Flow/Notes.md)\n"},
            },
            "two": {"Flow": {"Notes.md": "of two\n"}, "sub": {"keep.txt": "x"}},
        }),
        has_two: true,
        note: "one/Week 1/Reader.md",
        drag: ("two/Flow", "two/sub"),
        undo: false,
        links: &[],
        make: &[],
    };
    trial_loose_other_folder_picture Scene {
        name: "(d2) a picture inside one, and a folder of the same name moves in two",
        files: json!({
            "one": {
                "First.md": "x\n",
                "img": {"pic.png": "of one"},
                "Week 1": {"Reader.md": "![[img/pic.png]] ![p](img/pic.png)\n"},
            },
            "two": {"img": {"pic.png": "of two"}, "sub": {"keep.txt": "x"}},
        }),
        has_two: true,
        note: "one/Week 1/Reader.md",
        drag: ("two/img", "two/sub"),
        undo: false,
        links: &[],
        make: &[],
    };
    trial_loose_note_one_to_two Scene {
        name: "(e1) a note moves from one to two",
        files: json!({"one": {
                "First.md": "x\n",
                "Flow": {"Notes.md": "of one\n"},
                "img": {"pic.png": "of one"},
                "sub": {"keep.txt": "x"},
                "Week": {"Reader.md": "[a](../Flow/Notes.md) [b](Flow/Notes.md) ![[img/pic.png]] ![c](../img/pic.png) [[Flow/Notes]]\n"},
            }, "two": {

                "Flow": {"Notes.md": "of two\n"},
                "img": {"pic.png": "of two"},
                "sub": {"keep.txt": "x"},

            }}),
        has_two: true,
        note: "one/Week/Reader.md",
        drag: ("one/Week/Reader.md", "two/sub"),
        undo: true,
        links: &[],
        make: &[],
    };
    trial_loose_note_two_to_one Scene {
        name: "(e2) a note moves from two to one",
        files: json!({"one": {
                "First.md": "x\n",
                "Flow": {"Notes.md": "of one\n"},
                "img": {"pic.png": "of one"},
                "sub": {"keep.txt": "x"},

            }, "two": {

                "Flow": {"Notes.md": "of two\n"},
                "img": {"pic.png": "of two"},
                "sub": {"keep.txt": "x"},
                "Week": {"Reader.md": "[a](../Flow/Notes.md) [b](Flow/Notes.md) ![[img/pic.png]] ![c](../img/pic.png) [[Flow/Notes]]\n"},
            }}),
        has_two: true,
        note: "two/Week/Reader.md",
        drag: ("two/Week/Reader.md", "one/sub"),
        undo: true,
        links: &[],
        make: &[],
    };
    trial_loose_flow_one_to_two Scene {
        name: "(e3) Flow moves from one to two, the note stays in one",
        files: json!({"one": {
                "First.md": "x\n",
                "Flow": {"Notes.md": "of one\n"},
                "img": {"pic.png": "of one"},
                "sub": {"keep.txt": "x"},
                "Week": {"Reader.md": "[a](../Flow/Notes.md) [b](Flow/Notes.md) ![[img/pic.png]] ![c](../img/pic.png) [[Flow/Notes]]\n"},
            }, "two": {

                "Flow": {"Notes.md": "of two\n"},
                "img": {"pic.png": "of two"},
                "sub": {"keep.txt": "x"},

            }}),
        has_two: true,
        note: "one/Week/Reader.md",
        drag: ("one/Flow", "two/sub"),
        undo: true,
        links: &[],
        make: &["two/Algebra/Notes.md"],
    };
    trial_loose_flow_two_to_one Scene {
        name: "(e4) Flow moves from two to one, the note stays in two",
        files: json!({"one": {
                "First.md": "x\n",
                "Flow": {"Notes.md": "of one\n"},
                "img": {"pic.png": "of one"},
                "sub": {"keep.txt": "x"},

            }, "two": {

                "Flow": {"Notes.md": "of two\n"},
                "img": {"pic.png": "of two"},
                "sub": {"keep.txt": "x"},
                "Week": {"Reader.md": "[a](../Flow/Notes.md) [b](Flow/Notes.md) ![[img/pic.png]] ![c](../img/pic.png) [[Flow/Notes]]\n"},
            }}),
        has_two: true,
        note: "two/Week/Reader.md",
        drag: ("two/Flow", "one/sub"),
        undo: true,
        links: &[],
        make: &["one/Algebra/Notes.md"],
    };
    trial_loose_flow_leaves_other Scene {
        name: "(e5) Flow moves from one to two, the note was in two",
        files: json!({"one": {
                "First.md": "x\n",
                "Flow": {"Notes.md": "of one\n"},
                "img": {"pic.png": "of one"},
                "sub": {"keep.txt": "x"},

            }, "two": {

                "Flow": {"Notes.md": "of two\n"},
                "img": {"pic.png": "of two"},
                "sub": {"keep.txt": "x"},
                "Week": {"Reader.md": "[a](../Flow/Notes.md) [b](Flow/Notes.md) ![[img/pic.png]] ![c](../img/pic.png) [[Flow/Notes]]\n"},
            }}),
        has_two: true,
        note: "two/Week/Reader.md",
        drag: ("one/Flow", "two/sub"),
        undo: false,
        links: &[],
        make: &[],
    };
    trial_loose_note_into_sub Scene {
        name: "(f1) the note itself moves down, later files beside it",
        files: json!({"one": {"First.md": "x\n", "Reader.md": "[f](Flow/Notes.md) ![[img/pic.png]] [[Flow/Notes]]\n", "Flow": {"Notes.md": "flow\n"}, "img": {"pic.png": "pic"}, "sub": {"keep.txt": "x"}}}),
        has_two: false,
        note: "one/Reader.md",
        drag: ("one/Reader.md", "one/sub"),
        undo: false,
        links: &[],
        make: &["one/sub/Flow/Notes.md", "one/sub/img/pic.png"],
    };
    trial_loose_note_into_sub_undo Scene {
        name: "(f2) the note itself moves down, and Undo",
        files: json!({"one": {"First.md": "x\n", "Reader.md": "[f](Flow/Notes.md) ![[img/pic.png]] [[Flow/Notes]]\n", "Flow": {"Notes.md": "flow\n"}, "img": {"pic.png": "pic"}, "sub": {"keep.txt": "x"}}}),
        has_two: false,
        note: "one/Reader.md",
        drag: ("one/Reader.md", "one/sub"),
        undo: true,
        links: &[],
        make: &[],
    };
    trial_loose_note_out_of_sub Scene {
        name: "(f3) the note itself moves up out of sub",
        files: json!({"one": {"First.md": "x\n", "sub": {"in": {"Reader.md": "[f](Flow/Notes.md) ![[img/pic.png]] [[sub/in/Flow/Notes]]\n", "Flow": {"Notes.md": "flow\n"}, "img": {"pic.png": "pic"}}}}}),
        has_two: false,
        note: "one/sub/in/Reader.md",
        drag: ("one/sub/in/Reader.md", "one/sub"),
        undo: true,
        links: &[],
        make: &["one/Flow/Notes.md", "one/img/pic.png"],
    };
    trial_loose_one_vault Scene {
        name: "(g1) both folders in one vault, Flow of two moves",
        files: json!({".obsidian": {"app.json": "{}"}, "one": {
                "First.md": "x\n",
                "Flow": {"Notes.md": "of one\n"},
                "img": {"pic.png": "of one"},
                "sub": {"keep.txt": "x"},
                "Week": {"Reader.md": "[a](../Flow/Notes.md) [b](Flow/Notes.md) ![[img/pic.png]] ![c](../img/pic.png) [[Flow/Notes]]\n"},
            }, "two": {

                "Flow": {"Notes.md": "of two\n"},
                "img": {"pic.png": "of two"},
                "sub": {"keep.txt": "x"},

            }}),
        has_two: true,
        note: "one/Week/Reader.md",
        drag: ("two/Flow", "two/sub"),
        undo: true,
        links: &[],
        make: &[],
    };
    trial_loose_one_vault_picture Scene {
        name: "(g2) both folders in one vault, img of one moves to two",
        files: json!({".obsidian": {"app.json": "{}"}, "one": {
                "First.md": "x\n",
                "Flow": {"Notes.md": "of one\n"},
                "img": {"pic.png": "of one"},
                "sub": {"keep.txt": "x"},
                "Week": {"Reader.md": "[a](../Flow/Notes.md) [b](Flow/Notes.md) ![[img/pic.png]] ![c](../img/pic.png) [[Flow/Notes]]\n"},
            }, "two": {

                "Flow": {"Notes.md": "of two\n"},
                "img": {"pic.png": "of two"},
                "sub": {"keep.txt": "x"},

            }}),
        has_two: true,
        note: "one/Week/Reader.md",
        drag: ("one/img", "two/sub"),
        undo: true,
        links: &[],
        make: &[],
    };
    trial_loose_linked_note_other Scene {
        name: "(h1) the note is a link to a file outside, Flow of two moves",
        files: json!({"outside": {"Real.md": "[b](Flow/Notes.md) ![[img/pic.png]] [[Flow/Notes]]\n"}, "one": {
                "First.md": "x\n",
                "Flow": {"Notes.md": "of one\n"},
                "img": {"pic.png": "of one"},
                "sub": {"keep.txt": "x"},

            }, "two": {

                "Flow": {"Notes.md": "of two\n"},
                "img": {"pic.png": "of two"},
                "sub": {"keep.txt": "x"},

            }}),
        has_two: true,
        note: "one/Linked.md",
        drag: ("two/Flow", "two/sub"),
        undo: false,
        links: &[("one/Linked.md", "outside/Real.md")],
        make: &[],
    };
    trial_loose_linked_note_own Scene {
        name: "(h2) the note is a link to a file outside, Flow of one moves",
        files: json!({"outside": {"Real.md": "[b](Flow/Notes.md) ![[img/pic.png]] [[Flow/Notes]]\n"}, "one": {
                "First.md": "x\n",
                "Flow": {"Notes.md": "of one\n"},
                "img": {"pic.png": "of one"},
                "sub": {"keep.txt": "x"},

            }, "two": {

                "Flow": {"Notes.md": "of two\n"},
                "img": {"pic.png": "of two"},
                "sub": {"keep.txt": "x"},

            }}),
        has_two: true,
        note: "one/Linked.md",
        drag: ("one/Flow", "one/sub"),
        undo: false,
        links: &[("one/Linked.md", "outside/Real.md")],
        make: &[],
    };
}
