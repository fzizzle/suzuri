//! What a page still waits for, asked by tests only: a page that moves while something is on its way is
//! another fault than one that moves with everything there.

use editor::Editor;
use gpui::App;

use crate::{LivePreviewAddon, formulas, page};

/// In words, each once. A picture that is no drawing is not among them, as GPUI loads it and does not
/// say how far it is.
pub fn awaited(editor: &Editor, cx: &App) -> Vec<&'static str> {
    let mut awaited = Vec::new();
    if is_parsing(editor, cx) {
        awaited.push("the parse of the note");
    }
    add_drawn(editor, &mut awaited, cx);
    awaited.sort();
    awaited.dedup();
    awaited
}

fn is_parsing(editor: &Editor, cx: &App) -> bool {
    let buffer = editor.buffer().read(cx).as_singleton();
    buffer.is_some_and(|buffer| buffer.read(cx).is_parsing())
}

/// Of what is drawn in the editor and in the boxes in it.
fn add_drawn(editor: &Editor, awaited: &mut Vec<&'static str>, cx: &App) {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return;
    };
    if formulas::awaits_formulas(addon, cx) {
        awaited.push("a formula");
    }
    if addon.drawing_cache.read(cx).is_loading() {
        awaited.push("a drawing");
    }
    for body in &addon.callout_bodies {
        let body = body.state.lock().editor.clone();
        if let Some(body) = body.filter(|body| page::is_drawn(addon, body)) {
            if is_parsing(body.read(cx), cx) {
                awaited.push("the parse of a box");
            }
            add_drawn(body.read(cx), awaited, cx);
        }
    }
}
