//! The keyboard between the line, a note and the pane beside it.

use workspace::dock::{DockPosition, Panel, PanelEvent};
use zed_actions::assistant;

use super::*;

/// A side pane with the chat's key context, without starting an agent.
struct Chat(FocusHandle);

impl Focusable for Chat {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.0.clone()
    }
}

impl EventEmitter<PanelEvent> for Chat {}

impl Render for Chat {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().key_context("AgentPanel").track_focus(&self.0)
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
        let chat = cx.new(|cx| Chat(cx.focus_handle()));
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
