//! Going back and forward through canvas, graph, image, and markdown preview tabs
//! in the same pane using Alt+Left and Alt+Right.

use editor::Editor;
use gpui::{Entity, TestAppContext, VisualTestContext};
use image_viewer::ImageView;
use json_canvas::CanvasView;
use markdown_live_preview::reading::{ToggleReadingMode, is_reading};
use markdown_preview::markdown_preview_view::MarkdownPreviewView;
use note_graph::GraphView;
use project::FakeFs;
use serde_json::json;
use util::{path, rel_path::rel_path};
use workspace::Workspace;

use super::{desk::Desk, every_key};

#[derive(Clone, Copy, Debug)]
enum Page {
    Canvas,
    Graph,
    Image,
    Preview,
}

impl Page {
    const ALL: [Self; 4] = [Self::Canvas, Self::Graph, Self::Image, Self::Preview];

    fn name(self) -> &'static str {
        match self {
            Self::Canvas => "canvas",
            Self::Graph => "graph",
            Self::Image => "image",
            Self::Preview => "preview",
        }
    }
}

fn active_page(workspace: &Entity<Workspace>, cx: &VisualTestContext) -> Option<String> {
    workspace.read_with(cx, |workspace, cx| {
        let item = workspace.active_item(cx)?;
        if item.downcast::<CanvasView>().is_some() {
            Some("canvas".to_string())
        } else if item.downcast::<GraphView>().is_some() {
            Some("graph".to_string())
        } else if item.downcast::<ImageView>().is_some() {
            Some("image".to_string())
        } else if item.downcast::<MarkdownPreviewView>().is_some() {
            Some("preview".to_string())
        } else {
            item.project_path(cx)
                .map(|path| path.path.as_unix_str().to_string())
        }
    })
}

fn press(desk: &mut Desk, key: &str) {
    desk.cx.simulate_keystrokes(key);
    desk.frame();
    desk.frame();
}

fn enter_reading(desk: &mut Desk, editor: &Entity<Editor>, label: &str) {
    desk.pause(600);
    if !editor.read_with(&desk.cx, |editor, _| is_reading(editor)) {
        desk.cx.dispatch_action(ToggleReadingMode);
        desk.pause(600);
    }
    assert!(
        editor.read_with(&desk.cx, |editor, _| is_reading(editor)),
        "{label} should be in reading mode"
    );
}

#[gpui::test]
async fn back_and_forward_visit_suzuri_page_tabs(cx: &mut TestAppContext) {
    every_key::init(false, cx);
    cx.update(|cx| {
        image_viewer::init(cx);
        json_canvas::init(cx);
        markdown_preview::init(cx);
        note_graph::init(cx);
    });

    let mut wrong = Vec::new();
    for (index, page) in Page::ALL.into_iter().enumerate() {
        let fs = FakeFs::new(cx.executor());
        let folder = format!("{}/{index}", path!("/pages"));
        let canvas = json!({ "nodes": [], "edges": [] }).to_string();
        fs.insert_tree(
            &folder,
            json!({
                "NoteA.md": "# Note A\n\nSee [[NoteB]].\n",
                "NoteB.md": "# Note B\n\nSecond note.\n",
                "map.canvas": canvas,
                "image.ppm": "P3\n1 1\n255\n255 0 0\n",
            }),
        )
        .await;

        let mut desk = Desk::undrawn(fs, &folder, "NoteA.md", cx).await;
        desk.cx.update(|window, _| window.activate_window());
        let note_a = desk.editor.clone();
        let (note_pane, worktree_id) = desk.workspace.read_with(&desk.cx, |workspace, cx| {
            let pane = workspace.active_pane().clone();
            let worktree_id = workspace
                .project()
                .read(cx)
                .worktrees(cx)
                .next()
                .expect("worktree")
                .read(cx)
                .id();
            (pane, worktree_id)
        });
        enter_reading(&mut desk, &note_a, "NoteA.md");

        match page {
            Page::Canvas => {
                desk.workspace
                    .update_in(&mut desk.cx, |workspace, window, cx| {
                        workspace.open_path(
                            (worktree_id, rel_path("map.canvas")),
                            Some(note_pane.downgrade()),
                            true,
                            window,
                            cx,
                        )
                    })
                    .await
                    .expect("canvas opens");
            }
            Page::Graph => {
                desk.workspace
                    .update_in(&mut desk.cx, |workspace, window, cx| {
                        note_graph::open_local_graph(workspace, window, cx);
                    });
                desk.frame();
                let (graph_pane, graph_id) = desk.workspace.read_with(&desk.cx, |workspace, cx| {
                    let graph = workspace
                        .items_of_type::<GraphView>(cx)
                        .next()
                        .expect("graph view opens");
                    let graph_pane = workspace.pane_for(&graph).expect("graph pane");
                    (graph_pane, graph.entity_id())
                });
                let dest_index = note_pane.read_with(&desk.cx, |pane, _| pane.items_len());
                desk.cx.update(|window, cx| {
                    workspace::move_item(
                        &graph_pane,
                        &note_pane,
                        graph_id,
                        dest_index,
                        true,
                        window,
                        cx,
                    );
                });
            }
            Page::Image => {
                desk.workspace
                    .update_in(&mut desk.cx, |workspace, window, cx| {
                        workspace.open_path(
                            (worktree_id, rel_path("image.ppm")),
                            Some(note_pane.downgrade()),
                            true,
                            window,
                            cx,
                        )
                    })
                    .await
                    .expect("image opens");
            }
            Page::Preview => {
                desk.workspace
                    .update_in(&mut desk.cx, |workspace, window, cx| {
                        MarkdownPreviewView::open_preview_in_pane(
                            workspace,
                            note_a.clone(),
                            note_pane.clone(),
                            window,
                            cx,
                        );
                    });
            }
        }
        desk.frame();

        assert_eq!(
            active_page(&desk.workspace, &desk.cx).as_deref(),
            Some(page.name()),
            "{}: expected page to be active after opening",
            page.name()
        );
        desk.workspace.read_with(&desk.cx, |workspace, cx| {
            assert_eq!(workspace.active_pane(), &note_pane);
            assert_eq!(note_pane.read(cx).items_len(), 2);
        });

        let note_b = desk
            .workspace
            .update_in(&mut desk.cx, |workspace, window, cx| {
                workspace.open_path(
                    (worktree_id, rel_path("NoteB.md")),
                    Some(note_pane.downgrade()),
                    true,
                    window,
                    cx,
                )
            })
            .await
            .expect("NoteB opens")
            .downcast::<Editor>()
            .expect("NoteB is an editor");
        enter_reading(&mut desk, &note_b, "NoteB.md");
        assert_eq!(
            active_page(&desk.workspace, &desk.cx).as_deref(),
            Some("NoteB.md")
        );
        note_pane.read_with(&desk.cx, |pane, _| {
            assert_eq!(pane.items_len(), 3);
        });

        let steps = [
            ("alt-left", page.name()),
            ("alt-left", "NoteA.md"),
            ("alt-right", page.name()),
            ("alt-right", "NoteB.md"),
        ];
        for (step, (key, expected)) in steps.into_iter().enumerate() {
            press(&mut desk, key);
            let actual = active_page(&desk.workspace, &desk.cx);
            if actual.as_deref() != Some(expected) {
                wrong.push(format!(
                    "{} step {} ({key}): expected {expected}, got {:?}",
                    page.name(),
                    step + 1,
                    actual
                ));
                break;
            }
        }
    }

    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
