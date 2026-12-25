use std::path::Path;

use acp_thread::MentionUri;
use agent_client_protocol::v2::schema as acp_v2;
use gpui::{App, Window};
use workspace::Workspace;

use crate::AgentPanel;

/// Opens the panel with a new chat. A link to the note and the text stand in its field, and
/// nothing is sent until the reader does that.
pub fn open_chat_about_note(note: &Path, text: String, window: &mut Window, cx: &mut App) {
    let Some(workspace) = Workspace::for_window(window, cx) else {
        return;
    };
    let mut blocks = Vec::new();
    if !note.as_os_str().is_empty() {
        let note = MentionUri::File {
            abs_path: note.to_path_buf(),
        };
        let link = acp_v2::ResourceLink::new(note.name(), note.to_uri().to_string());
        blocks.push(acp_v2::ContentBlock::ResourceLink(link));
        blocks.push(acp_v2::ContentBlock::Text(acp_v2::TextContent::new("\n\n")));
    }
    blocks.push(acp_v2::ContentBlock::Text(acp_v2::TextContent::new(text)));
    workspace.update(cx, |workspace, cx| {
        if let Some(panel) = workspace.focus_panel::<AgentPanel>(window, cx) {
            panel.update(cx, |panel, cx| {
                panel.open_chat_about_note(blocks, window, cx);
            });
        }
    });
}
