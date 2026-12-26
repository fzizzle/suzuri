//! The right-click menu of a PDF: Copy for what is selected, and the ways on that the menu of a
//! note ends with too.

use gpui::{
    AnyElement, Context, DismissEvent, Entity, Focusable as _, MouseDownEvent, Pixels, Point,
    Subscription, Window, anchored, deferred,
};
use ui::{ContextMenu, prelude::*};
use workspace::{GoToItemBefore, Workspace};

use super::{CopyDocumentText, PdfViewer};

pub(crate) struct PageMenu {
    menu: Entity<ContextMenu>,
    position: Point<Pixels>,
    _dismissed: Subscription,
}

impl PageMenu {
    pub(crate) fn render(&self) -> AnyElement {
        deferred(
            anchored()
                .position(self.position)
                .anchor(gpui::Anchor::TopLeft)
                .child(self.menu.clone()),
        )
        .with_priority(1)
        .into_any_element()
    }
}

impl PdfViewer {
    pub(crate) fn open_page_menu(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Without a selection the key copies all of the text, which nobody means by a click.
        let can_copy = self.selected_text().is_some_and(|text| !text.is_empty());
        let has_item_before = Workspace::for_window(window, cx)
            .and_then(|workspace| workspace.read(cx).pane_for_item_id(cx.entity_id()))
            .is_some_and(|pane| pane.read(cx).has_item_before());
        // The line, which finds notes and has all commands. Its crate depends on this one.
        let find = cx.build_action("the_line::Open", None).ok();
        if !can_copy && !has_item_before && find.is_none() {
            return;
        }

        // As with the left button, the document has the keys now and not the page box.
        window.focus(&self.focus_handle, cx);
        let focus_handle = self.focus_handle.clone();
        let menu = ContextMenu::build(window, cx, move |menu, _, _| {
            menu.context(focus_handle)
                .when(can_copy, |menu| {
                    menu.action("Copy", Box::new(CopyDocumentText))
                })
                .when(can_copy && (has_item_before || find.is_some()), |menu| {
                    menu.separator()
                })
                .when(has_item_before, |menu| {
                    menu.action("Back", Box::new(GoToItemBefore))
                })
                .when_some(find, |menu, find| menu.action("Find or Do…", find))
        });

        // The menu is a part of the viewer only once it is drawn, and it is drawn after it.
        let menu_focus = menu.focus_handle(cx);
        cx.on_next_frame(window, {
            let menu_focus = menu_focus.clone();
            move |_, window, cx| {
                cx.on_next_frame(window, move |_, window, cx| window.focus(&menu_focus, cx));
            }
        });
        let dismissed = cx.subscribe_in(
            &menu,
            window,
            move |this, _, _: &DismissEvent, window, cx| {
                this.page_menu = None;
                if menu_focus.contains_focused(window, cx) {
                    window.focus(&this.focus_handle, cx);
                }
                cx.notify();
            },
        );
        self.page_menu = Some(PageMenu {
            menu,
            position: event.position,
            _dismissed: dismissed,
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use std::{path::PathBuf, time::Duration};

    use gpui::{Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px};
    use project::Project;
    use serde_json::json;
    use workspace::{AppState, MultiWorkspace};

    use super::*;
    use crate::navigation_tests::text_pdf;

    /// A window with a folder in it, and nothing open.
    struct Desk<'a> {
        workspace: Entity<Workspace>,
        folder: PathBuf,
        cx: &'a mut VisualTestContext,
        _directory: tempfile::TempDir,
    }

    impl<'a> Desk<'a> {
        async fn new(cx: &'a mut TestAppContext) -> Self {
            // The text of a PDF is read on a thread of its own.
            cx.executor().allow_parking();
            let app_state = cx.update(|cx| {
                let app_state = AppState::test(cx);
                cx.set_global(db::AppDatabase::test_new());
                editor::init(cx);
                crate::init(cx);
                app_state
            });
            let directory = tempfile::tempdir().expect("a temp dir");
            let folder = std::fs::canonicalize(directory.path()).expect("the temp dir is there");
            let pdf = text_pdf(&["Heat flows through the wall", "and out of the window"]);
            // The bytes of a PDF are read from the disk itself.
            std::fs::write(folder.join("Course.pdf"), &pdf).expect("the PDF is written");
            let file_system = app_state.fs.as_fake();
            file_system
                .insert_tree(&folder, json!({ "Note.md": "Words.\n", "Course.pdf": pdf }))
                .await;
            let project = Project::test(file_system, [folder.as_path()], cx).await;
            let (root, cx) =
                cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
            cx.update(|_, cx| {
                let keys = settings::KeymapFile::load_asset_allow_partial_failure(
                    settings::DEFAULT_KEYMAP_PATH,
                    cx,
                );
                cx.bind_keys(keys.expect("the keymap is read"));
            });
            let workspace = root.read_with(cx, |root, _| root.workspace().clone());
            Self {
                workspace,
                folder,
                cx,
                _directory: directory,
            }
        }

        async fn open(&mut self, name: &str) {
            let path = self.folder.join(name);
            self.workspace
                .update_in(self.cx, |workspace, window, cx| {
                    workspace.open_abs_path(path, Default::default(), window, cx)
                })
                .await
                .expect("the file opens");
            self.draw();
        }

        /// The PDF in front, once its text is known.
        async fn open_pdf(&mut self) -> Entity<PdfViewer> {
            self.open("Course.pdf").await;
            let viewer = self.pdf_in_front().expect("the PDF is open");
            for _ in 0..2000 {
                if viewer.read_with(self.cx, |viewer, _| viewer.text_layouts.len() == 2) {
                    self.draw();
                    return viewer;
                }
                std::thread::sleep(Duration::from_millis(5));
                self.cx.run_until_parked();
            }
            panic!("the text of the PDF was never read");
        }

        fn pdf_in_front(&self) -> Option<Entity<PdfViewer>> {
            self.workspace.read_with(self.cx, |workspace, cx| {
                workspace.active_item_as::<PdfViewer>(cx)
            })
        }

        /// A menu gets the keys two frames after it was opened.
        fn draw(&mut self) {
            for _ in 0..3 {
                self.cx.run_until_parked();
                self.cx.update(|window, cx| {
                    window.simulate_next_frame(cx);
                    window.refresh();
                    window.draw(cx).clear(cx);
                });
            }
            self.cx.run_until_parked();
        }

        /// In PDF points from the top left corner of the first page.
        fn on_page(&mut self, x: f32, y: f32) -> Point<Pixels> {
            let page = self.cx.debug_bounds("pdf-page-0").expect("the first page");
            let scale = f32::from(page.size.width) / 612.0;
            page.origin + point(px(x * scale), px(y * scale))
        }

        fn click(&mut self, at: Point<Pixels>, button: MouseButton) {
            self.cx.simulate_mouse_down(at, button, Modifiers::none());
            self.cx.simulate_mouse_up(at, button, Modifiers::none());
            self.draw();
        }

        fn select_the_first_words(&mut self) {
            let (from, to) = (self.on_page(73.0, 70.0), self.on_page(130.0, 70.0));
            let none = Modifiers::none();
            self.cx.simulate_mouse_down(from, MouseButton::Left, none);
            self.cx.simulate_mouse_move(to, MouseButton::Left, none);
            self.cx.simulate_mouse_up(to, MouseButton::Left, none);
            self.draw();
        }

        fn lines(&mut self) -> Vec<&'static str> {
            ["Copy", "Back"]
                .into_iter()
                .zip(["MENU_ITEM-Copy", "MENU_ITEM-Back"])
                .filter(|(_, selector)| self.cx.debug_bounds(selector).is_some())
                .map(|(line, _)| line)
                .collect()
        }

        fn choose(&mut self, line: &'static str) {
            let line = self.cx.debug_bounds(line).expect("a line of the menu");
            self.click(line.center(), MouseButton::Left);
        }

        fn copied(&mut self) -> Option<String> {
            let copied = self.cx.read_from_clipboard();
            copied.and_then(|item| item.text())
        }
    }

    #[gpui::test]
    async fn selected_text_is_copied_from_the_menu(cx: &mut TestAppContext) {
        let mut desk = Desk::new(cx).await;
        let viewer = desk.open_pdf().await;
        desk.select_the_first_words();
        let selection = |desk: &Desk| {
            viewer.read_with(desk.cx, |viewer, _| {
                (viewer.selection_start, viewer.selection_end)
            })
        };
        let selected = selection(&desk);
        desk.cx.simulate_keystrokes("secondary-c");
        let copied_by_key = desk.copied().expect("the key copies");
        assert!(copied_by_key.starts_with("Heat"), "{copied_by_key}");
        assert!(!copied_by_key.contains("wall"), "{copied_by_key}");
        desk.cx
            .write_to_clipboard(gpui::ClipboardItem::new_string("before".into()));

        // On the words and beside them. The second click finds the menu of the first one open.
        for (x, y) in [(90.0, 70.0), (300.0, 150.0)] {
            let at = desk.on_page(x, y);
            desk.click(at, MouseButton::Right);
            assert_eq!(desk.lines(), ["Copy"]);
            let line = desk.cx.debug_bounds("MENU_ITEM-Copy").expect("the line");
            let away = line.origin - at;
            assert!(away.x >= px(0.) && away.x < px(20.), "{away:?}");
            assert!(away.y >= px(0.) && away.y < px(20.), "{away:?}");
            assert_eq!(selection(&desk), selected);
        }
        desk.choose("MENU_ITEM-Copy");
        assert_eq!(desk.copied(), Some(copied_by_key));
        assert_eq!(selection(&desk), selected);
        assert!(desk.lines().is_empty());
    }

    #[gpui::test]
    async fn without_anything_to_offer_there_is_no_menu(cx: &mut TestAppContext) {
        let mut desk = Desk::new(cx).await;
        let viewer = desk.open_pdf().await;
        let at = desk.on_page(90.0, 70.0);
        desk.click(at, MouseButton::Right);
        assert!(viewer.read_with(desk.cx, |viewer, _| viewer.page_menu.is_none()));
    }

    #[gpui::test]
    async fn the_menu_leads_back_to_the_note(cx: &mut TestAppContext) {
        let mut desk = Desk::new(cx).await;
        desk.open("Note.md").await;
        desk.open_pdf().await;
        let at = desk.on_page(300.0, 150.0);
        desk.click(at, MouseButton::Right);
        assert_eq!(desk.lines(), ["Back"]);
        desk.choose("MENU_ITEM-Back");
        assert!(desk.pdf_in_front().is_none(), "the note is in front");
    }

    #[gpui::test]
    async fn the_keys_go_on_to_the_pdf_after_its_menu(cx: &mut TestAppContext) {
        let mut desk = Desk::new(cx).await;
        let viewer = desk.open_pdf().await;
        desk.select_the_first_words();
        let place =
            |desk: &Desk| viewer.read_with(desk.cx, |viewer, _| viewer.scroll_handle.offset().y);
        let before = place(&desk);
        let at = desk.on_page(90.0, 70.0);
        desk.click(at, MouseButton::Right);
        // They are for the menu while it is open.
        desk.cx.simulate_keystrokes("down space");
        desk.draw();
        assert_eq!(place(&desk), before);
        assert_eq!(desk.lines(), ["Copy"]);

        desk.cx.simulate_keystrokes("escape");
        desk.draw();
        assert!(desk.lines().is_empty());
        desk.cx.simulate_keystrokes("space");
        desk.draw();
        assert!(place(&desk) < before);
    }
}
