//! The column a note stands in, the same one while it is written as while it is read, and the room
//! that figures, formulas and tables have in it. They stand in its middle.

use editor::{Editor, EditorMode, PageColumn, SizingBehavior, display_map::BlockContext};
use gpui::{App, Context, Div, IntoElement, Pixels, WeakEntity, px};
use settings::Settings as _;
use ui::prelude::*;

use crate::{
    LivePreviewAddon,
    note_style::MarkdownLivePreviewSettings,
    reading::{self, measures::Measures},
};

/// Puts a note into its column or takes it out.
pub(crate) fn refresh(editor: &mut Editor, cx: &mut Context<Editor>) {
    // The column of a callout's body is set where it is drawn.
    let Some(addon) = editor
        .addon::<LivePreviewAddon>()
        .filter(|addon| addon.callout.is_none())
    else {
        return;
    };
    // A cell of a notebook is as tall as its text.
    let is_note = reading::is_note(addon)
        && matches!(
            editor.mode(),
            EditorMode::Full { sizing_behavior, .. }
                if *sizing_behavior != SizingBehavior::SizeByContent
        );
    let stands_in_column = is_note
        && (reading::is_reading(editor) || MarkdownLivePreviewSettings::get_global(cx).column);
    let column = stands_in_column.then(|| Measures::new(cx).column());
    editor.set_page_column(column, cx);
}

/// The column for the body of a callout in `outer`, which has its text at the callout's edges.
pub(crate) fn of_body(outer: &WeakEntity<Editor>, cx: &App) -> Option<PageColumn> {
    current(outer, cx).map(|_| PageColumn::FULL)
}

pub(crate) fn current(editor: &WeakEntity<Editor>, cx: &App) -> Option<PageColumn> {
    editor.upgrade()?.read(cx).page_column(cx)
}

/// For a block, which the editor makes as tall as whole rows. What is left of them stands above and
/// below what is in it alike.
pub(crate) fn with_even_room() -> Div {
    div().flex().flex_col().justify_center().h_full()
}

/// Where the text beside a block begins, counted from the left edge of the editor, and how wide it
/// may be.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TextRoom {
    pub(crate) left: Pixels,
    pub(crate) width: Pixels,
}

impl TextRoom {
    pub(crate) fn of(
        editor: &WeakEntity<Editor>,
        indent_columns: u32,
        block_cx: &BlockContext,
    ) -> Self {
        let margins = block_cx.margins;
        let left = margins.gutter.full_width() + block_cx.em_width * indent_columns as f32;
        // `max_width` grows with the longest line that is not wrapped, which would put what is
        // aligned to the right or in the middle off the screen.
        let right = editor
            .upgrade()
            .and_then(|editor| Some(editor.read(block_cx.app).last_bounds()?.size.width))
            .map_or(block_cx.max_width, |width| width - margins.extended_right);
        Self {
            left,
            width: (right - left).max(px(1.)),
        }
    }

    pub(crate) fn right(&self) -> Pixels {
        self.left + self.width
    }

    /// Stands something no wider than the room in the middle of it.
    pub(crate) fn in_the_middle(&self, content: impl IntoElement) -> Div {
        with_even_room()
            .items_center()
            .pl(self.left)
            .w(self.right())
            .child(content)
    }
}
