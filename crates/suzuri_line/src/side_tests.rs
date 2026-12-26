//! The keyboard between the line, a note and the pane beside it.

use workspace::dock::{DockPosition, Panel, PanelEvent};
use zed_actions::assistant;

use super::*;

#[path = "around_tests.rs"]
mod around;

/// A side pane with the chat's key context, without starting an agent.
struct Chat(FocusHandle, Option<Entity<workspace::Pane>>);

impl Focusable for Chat {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.0.clone()
    }
}

impl EventEmitter<PanelEvent> for Chat {}

impl Render for Chat {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .key_context("AgentPanel")
            .track_focus(&self.0)
            .children(self.1.clone())
    }
}

impl Panel for Chat {
    fn persistent_name() -> &'static str {
        "AgentPanel"
    }
    fn panel_key() -> &'static str {
        "agent_panel"
    }
    fn position(&self, _: &Window, _: &App) -> DockPosition {
        DockPosition::Right
    }
    fn position_is_valid(&self, _: DockPosition) -> bool {
        true
    }
    fn set_position(&mut self, _: DockPosition, _: &mut Window, _: &mut Context<Self>) {}
    fn default_size(&self, _: &Window, _: &App) -> Pixels {
        px(340.)
    }
    fn icon(&self, _: &Window, _: &App) -> Option<ui::IconName> {
        None
    }
    fn icon_tooltip(&self, _: &Window, _: &App) -> Option<&'static str> {
        None
    }
    fn toggle_action(&self) -> Box<dyn gpui::Action> {
        Box::new(assistant::ToggleFocus)
    }
    fn activation_priority(&self) -> u32 {
        0
    }
}

fn add_chat(desk: &Desk, cx: &mut VisualTestContext) -> Entity<Chat> {
    desk.workspace.update_in(cx, |workspace, window, cx| {
        let chat = cx.new(|cx| Chat(cx.focus_handle(), None));
        workspace.add_panel(chat.clone(), window, cx);
        workspace.register_action(|workspace, _: &assistant::FocusAgent, window, cx| {
            workspace.focus_panel::<Chat>(window, cx);
        });
        workspace.register_action(|workspace, _: &assistant::Toggle, window, cx| {
            if !workspace.toggle_panel_focus::<Chat>(window, cx) {
                workspace.close_panel::<Chat>(window, cx);
            }
        });
        chat
    })
}

/// A side pane that holds `pane`, as the terminal has it, and is open.
fn add_side(desk: &Desk, pane: Entity<workspace::Pane>, cx: &mut VisualTestContext) {
    desk.workspace.update_in(cx, |workspace, window, cx| {
        let side = cx.new(|cx| Chat(cx.focus_handle(), Some(pane)));
        workspace.add_panel(side, window, cx);
        workspace.open_panel::<Chat>(window, cx);
    });
}

#[gpui::test]
async fn test_find_from_the_side_returns_the_keys_to_the_chosen_note(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::with(cx, file_finder::init).await;
    add(&desk, VESSELS, THREE_HEADINGS, cx).await;
    let vessels = open_at(&desk, VESSELS, cx).await;
    let kiln = desk.open_note(cx).await;
    let chat = add_chat(&desk, cx);
    wait(300, cx);
    for after_finder in [false, true] {
        cx.dispatch_action(assistant::FocusAgent);
        wait(400, cx);
        cx.update(|window, cx| assert!(chat.focus_handle(cx).contains_focused(window, cx)));
        if after_finder {
            // On Linux Ctrl+E outside the note brings up the file finder.
            cx.dispatch_action(workspace::ToggleFileFinder::default());
            wait(500, cx);
        }
        press("secondary-p", cx);
        wait(700, cx);
        let line = desk
            .line(cx)
            .expect("the line opens even over the file finder");
        line.read_with(cx, |line, _| {
            assert_eq!(line.page.as_ref().expect("a page").note, kiln)
        });
        cx.simulate_input("vessels");
        wait(500, cx);
        press("enter", cx);
        wait(1500, cx);
        assert!(desk.line(cx).is_none());
        assert_eq!(active(&desk, cx), vessels);
        cx.update(|window, cx| assert!(vessels.focus_handle(cx).is_focused(window)));
        desk.open_note(cx).await;
    }
}

#[gpui::test]
async fn test_chat_takes_the_keys_and_close_chat_leaves_the_note(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let note = desk.open_note(cx).await;
    let chat = add_chat(&desk, cx);
    wait(300, cx);
    let is_open = |cx: &mut VisualTestContext| {
        desk.workspace.read_with(cx, |workspace, cx| {
            workspace.all_docks().iter().any(|dock| {
                dock.read(cx)
                    .visible_panel()
                    .is_some_and(|panel| panel.panel_id() == chat.entity_id())
            })
        })
    };
    for word in ["chat", "claude"] {
        ask(&desk, word, cx);
        press("enter", cx);
        wait(500, cx);
        assert!(is_open(cx), "{word}");
        cx.update(|window, cx| assert!(chat.focus_handle(cx).contains_focused(window, cx)));
        cx.update(|window, cx| note.focus_handle(cx).focus(window, cx));
    }
    for _ in 0..2 {
        ask(&desk, "close chat", cx);
        press("enter", cx);
        wait(700, cx);
        assert!(!is_open(cx));
        assert_eq!(active(&desk, cx), note);
        assert!(desk.line(cx).is_none());
    }
    ask(&desk, "close", cx);
    press("enter", cx);
    wait(700, cx);
    assert!(
        desk.workspace
            .read_with(cx, |workspace, cx| workspace.active_item(cx).is_none())
    );
}

#[gpui::test]
async fn test_the_other_side_and_one_column(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    cx.update(|_, cx| {
        cx.update_global::<SettingsStore, _>(|store, cx| {
            store
                .set_user_settings(r#"{"tab_bar":{"show":"when_several"}}"#, cx)
                .result()
                .expect("the tabs are hidden for one note");
        });
    });
    let left = desk.open_note(cx).await;
    assert!(cx.debug_bounds("the-active-column").is_none());
    ask(&desk, "side by side", cx);
    press("enter", cx);
    wait(800, cx);
    let right = active(&desk, cx);
    assert_ne!(left, right);
    let name = cx
        .debug_bounds("the-active-column")
        .expect("the right note is named");
    let other = cx
        .debug_bounds("the-other-column")
        .expect("the left note is named");
    assert!(name.center().x > other.center().x);
    let words = ask(&desk, "?", cx);
    assert!(words.iter().any(|word| word == "other side"));
    assert!(words.iter().any(|word| word == "one column"));
    close(cx);
    ask(&desk, "other side", cx);
    press("enter", cx);
    wait(700, cx);
    assert_eq!(active(&desk, cx), left);
    cx.update(|window, cx| assert!(left.focus_handle(cx).is_focused(window)));
    assert!(
        cx.debug_bounds("the-active-column")
            .expect("the left note")
            .center()
            .x
            < name.center().x
    );
    ask(&desk, "? one column", cx);
    press("enter", cx);
    wait(700, cx);
    assert_eq!(
        desk.workspace
            .read_with(cx, |workspace, _| workspace.panes().len()),
        1
    );
    assert!(cx.debug_bounds("the-active-column").is_none());
    assert!(cx.debug_bounds("the-other-column").is_none());
}

#[gpui::test]
async fn test_keys_shows_help_and_all_keys_opens_the_table(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.open_note(cx).await;
    let opened = std::rc::Rc::new(std::cell::Cell::new(0));
    desk.workspace.update(cx, |workspace, _| {
        let count = opened.clone();
        workspace.register_action(move |_, _: &zed_actions::OpenKeymap, _, _| {
            count.set(count.get() + 1)
        });
    });
    let help = ask(&desk, "?", cx);
    close(cx);
    assert_eq!(ask(&desk, "Keys", cx), help);
    assert_eq!(opened.get(), 0);
    close(cx);
    ask(&desk, "all keys", cx);
    press("enter", cx);
    wait(500, cx);
    assert_eq!(opened.get(), 1);
    assert!(desk.line(cx).is_none());
}
