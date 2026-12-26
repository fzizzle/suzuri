//! When the bar with the open files is above a pane.

use gpui::{App, Context, DragMoveEvent, EntityId, Window};
use settings::{Settings as _, TabBarVisibility};
use ui::prelude::*;

use crate::{Pane, Workspace, workspace_settings::TabBarSettings};

#[derive(Default)]
pub(super) struct TabBarState {
    is_seen: bool,
    is_dragged_over: bool,
}

impl Pane {
    /// Whether the bar was above the pane when it was drawn last, for whatever reason.
    pub fn is_tab_bar_seen(&self) -> bool {
        self.tab_bar_state.is_seen
    }

    /// Whether the files in the pane are enough for the bar where it is there for several.
    fn has_several(&self) -> bool {
        self.items.len() > 1 || self.pinned_tab_count > 0
    }

    pub(super) fn update_tab_bar_seen(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        self.tab_bar_state.is_dragged_over &= cx.has_active_drag();
        let is_wanted = if let Some(should_display) = self.should_display_tab_bar.clone() {
            should_display(window, cx)
        } else {
            match TabBarSettings::get_global(cx).show {
                TabBarVisibility::Always => true,
                TabBarVisibility::Never => false,
                TabBarVisibility::WhenSeveral => {
                    self.has_several() || self.tab_bar_state.is_dragged_over
                }
            }
        };
        self.tab_bar_state.is_seen = is_wanted && !self.items.is_empty();
        self.tab_bar_state.is_seen
    }

    /// Tabs already show which column has the keys. Without tabs even two copies
    /// of the same note must be easy to tell apart.
    pub(super) fn column_name(&self, cx: &Context<Self>) -> Option<gpui::Div> {
        if self.is_tab_bar_seen() {
            return None;
        }
        let workspace = self.workspace.upgrade()?;
        let workspace = workspace.read(cx);
        if workspace.panes().len() < 2 || !workspace.panes().contains(&cx.entity()) {
            return None;
        }
        let item = self.active_item()?;
        let title = item.tab_content_text(0, cx);
        let name = title
            .strip_suffix(".md")
            .or_else(|| title.strip_suffix(".markdown"));
        if name.is_none() && !item.is_in_column(cx) && !item.is_page(cx) {
            return None;
        }
        let active = workspace.active_pane() == &cx.entity();
        Some(
            h_flex()
                .debug_selector(move || {
                    if active {
                        "the-active-column".into()
                    } else {
                        "the-other-column".into()
                    }
                })
                .flex_none()
                .h(px(26.))
                .px_3()
                .justify_center()
                .overflow_hidden()
                .child(
                    Label::new(name.unwrap_or(&title).to_owned())
                        .size(LabelSize::Small)
                        .color(if active { Color::Default } else { Color::Muted })
                        .truncate(),
                ),
        )
    }

    /// For the whole pane: seen from what is below the bar, the bar would go as soon as the
    /// pointer is on it.
    pub(super) fn dragged_over<T: 'static>(
        &mut self,
        event: &DragMoveEvent<T>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_dragged_over = event.bounds.contains(&event.event.position);
        if self.tab_bar_state.is_dragged_over != is_dragged_over {
            self.tab_bar_state.is_dragged_over = is_dragged_over;
            cx.notify();
        }
    }
}

impl Workspace {
    /// Whether the bar with the open files is above the item now. For something inside an item
    /// the active pane answers.
    pub fn is_tab_bar_seen_above(&self, item_id: EntityId, cx: &App) -> bool {
        self.pane_of_or_active(item_id, cx).is_tab_bar_seen()
    }

    /// Whether the bar would be above the item now if it were there for several files.
    pub fn has_several_above(&self, item_id: EntityId, cx: &App) -> bool {
        self.pane_of_or_active(item_id, cx).has_several()
    }

    fn pane_of_or_active<'a>(&self, item_id: EntityId, cx: &'a App) -> &'a Pane {
        self.pane_for_item_id(item_id)
            .unwrap_or_else(|| self.active_pane().clone())
            .read(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SplitDirection, item::test::TestItem, pane::TogglePinTab};
    use gpui::{
        AppContext as _, Entity, ExternalPaths, FileDropEvent, Pixels, Point, TestAppContext,
        VisualTestContext, point, px, size,
    };
    use project::{FakeFs, Project};
    use settings::SettingsStore;
    use theme::LoadThemes;

    async fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
        cx.update(|cx| {
            let store = SettingsStore::test(cx);
            cx.set_global(store);
            theme_settings::init(LoadThemes::JustBase, cx);
        });
        show(TabBarVisibility::WhenSeveral, cx);
        let project = Project::test(FakeFs::new(cx.executor()), None, cx).await;
        let (workspace, cx) =
            cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));
        cx.simulate_resize(size(px(1000.), px(600.)));
        (workspace, cx)
    }

    fn show(visibility: TabBarVisibility, cx: &mut TestAppContext) {
        cx.update_global(|store: &mut SettingsStore, cx| {
            store.update_user_settings(cx, |settings| {
                settings.tab_bar.get_or_insert_default().show = Some(visibility);
            });
        });
    }

    fn add_item(pane: &Entity<Pane>, cx: &mut VisualTestContext) {
        pane.update_in(cx, |pane, window, cx| {
            let item = cx.new(TestItem::new);
            pane.add_item(Box::new(item), true, true, None, window, cx);
        });
        cx.run_until_parked();
    }

    /// What is drawn, and that the pane says the same of itself.
    fn is_seen(pane: &Entity<Pane>, cx: &mut VisualTestContext) -> bool {
        cx.run_until_parked();
        let is_drawn = cx.debug_bounds("TAB-0").is_some();
        assert_eq!(
            pane.read_with(cx, |pane, _| pane.is_tab_bar_seen()),
            is_drawn
        );
        is_drawn
    }

    #[gpui::test]
    async fn test_the_bar_is_there_while_several_files_are_open(cx: &mut TestAppContext) {
        let (workspace, cx) = open(cx).await;
        let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());
        assert!(!is_seen(&pane, cx));
        add_item(&pane, cx);
        assert!(!is_seen(&pane, cx));
        add_item(&pane, cx);
        assert!(is_seen(&pane, cx));

        // Each pane of a split window decides for itself.
        let other_pane = workspace.update_in(cx, |workspace, window, cx| {
            workspace.split_pane(pane.clone(), SplitDirection::Right, window, cx)
        });
        add_item(&other_pane, cx);
        assert!(pane.read_with(cx, |pane, _| pane.is_tab_bar_seen()));
        assert!(!other_pane.read_with(cx, |pane, _| pane.is_tab_bar_seen()));
        other_pane.update_in(cx, |pane, window, cx| {
            let item_id = pane.active_item().expect("an open item").item_id();
            pane.remove_item(item_id, false, true, window, cx);
        });

        let close_last = |cx: &mut VisualTestContext| {
            pane.update_in(cx, |pane, window, cx| {
                let item_id = pane.active_item().expect("an open item").item_id();
                pane.remove_item(item_id, false, true, window, cx);
            });
        };
        close_last(cx);
        assert!(!is_seen(&pane, cx));

        let toggle_pin = |cx: &mut VisualTestContext| {
            pane.update_in(cx, |pane, window, cx| {
                pane.toggle_pin_tab(&TogglePinTab, window, cx);
            });
        };
        for is_pinned in [true, false] {
            toggle_pin(cx);
            assert_eq!(is_seen(&pane, cx), is_pinned);
            // What the command asks that brings the bar back.
            let has_several = workspace.read_with(cx, |workspace, cx| {
                let item = workspace.active_item(cx).expect("an open item");
                workspace.has_several_above(item.item_id(), cx)
            });
            assert_eq!(has_several, is_pinned);
        }

        show(TabBarVisibility::Always, cx);
        assert!(is_seen(&pane, cx));
        show(TabBarVisibility::Never, cx);
        add_item(&pane, cx);
        assert!(!is_seen(&pane, cx));
    }

    #[gpui::test]
    async fn test_the_bar_is_there_while_a_file_is_dragged_over(cx: &mut TestAppContext) {
        let (workspace, cx) = open(cx).await;
        let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());
        add_item(&pane, cx);
        let other_pane = workspace.update_in(cx, |workspace, window, cx| {
            workspace.split_pane(pane.clone(), SplitDirection::Right, window, cx)
        });
        add_item(&other_pane, cx);

        let seen = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            [&pane, &other_pane].map(|pane| pane.read_with(cx, |pane, _| pane.is_tab_bar_seen()))
        };
        let drag_to = |position: Point<Pixels>, cx: &mut VisualTestContext| {
            cx.simulate_event(FileDropEvent::Pending { position });
            seen(cx)
        };
        let middle = point(px(250.), px(300.));
        let enter = |cx: &mut VisualTestContext| {
            cx.simulate_event(FileDropEvent::Entered {
                position: middle,
                paths: ExternalPaths([std::path::PathBuf::from("file")].into_iter().collect()),
            });
        };
        enter(cx);
        assert_eq!(drag_to(middle, cx), [true, false]);
        // Now the pointer is on the bar.
        for _ in 0..2 {
            assert_eq!(drag_to(point(px(250.), px(5.)), cx), [true, false]);
        }
        assert_eq!(drag_to(point(px(750.), px(300.)), cx), [false, true]);
        cx.simulate_event(FileDropEvent::Exited);
        assert_eq!(seen(cx), [false, false]);
    }
}
