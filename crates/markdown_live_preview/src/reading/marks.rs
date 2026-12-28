//! The marks of lists on a page being read: bullets, numbers and task boxes.

use std::{
    any::TypeId,
    hash::{Hash as _, Hasher as _},
    ops::Range,
    sync::Arc,
};

use editor::{Editor, FoldPlaceholder};
use gpui::{App, MouseButton, SharedString, WeakEntity, svg};
use multi_buffer::Anchor;
use ui::prelude::*;

use super::{
    measures::Measures,
    page::{Look, space_width},
};
use crate::{
    LivePreviewFoldTag, folds::toggle_task_marker, formulas::at_editor_font_size, on_a_click,
};

#[derive(Clone)]
pub(crate) enum Mark {
    Bullet,
    Number(SharedString),
    Task {
        checked: bool,
        /// The `[ ]` itself.
        range: Range<Anchor>,
    },
}

/// Stands for the start of a line in a list, `spaces` wide, with the mark at its end. The text
/// after it, and every row the line is wrapped to, stand in by as much.
pub(super) fn placeholder(
    mark: Option<Mark>,
    spaces: usize,
    editor: WeakEntity<Editor>,
) -> (FoldPlaceholder, u64) {
    let mut hasher = collections::FxHasher::default();
    spaces.hash(&mut hasher);
    match &mark {
        None => 0.hash(&mut hasher),
        Some(Mark::Bullet) => 1.hash(&mut hasher),
        Some(Mark::Number(number)) => number.hash(&mut hasher),
        Some(Mark::Task { checked, .. }) => (2 + u8::from(*checked)).hash(&mut hasher),
    }
    let placeholder = FoldPlaceholder {
        render: Arc::new(move |fold_id, _, _| {
            let mark = mark.clone();
            let editor = editor.clone();
            at_editor_font_size(move |font_size, cx| {
                let line = h_flex()
                    .relative()
                    .h(font_size * Look::Reading.line_height(cx))
                    .w(space_width(font_size, cx) * spaces as f32);
                let measures = Measures::at_size(font_size, cx);
                match mark {
                    None => line,
                    Some(Mark::Bullet) => line.child(
                        div()
                            .absolute()
                            .right(measures.bullet_to_text())
                            .size(measures.bullet())
                            .rounded_full()
                            .bg(cx.theme().colors().text_muted),
                    ),
                    Some(Mark::Number(number)) => line.child(
                        div()
                            .absolute()
                            .right(space_width(font_size, cx))
                            .whitespace_nowrap()
                            .font(Look::Reading.font(cx))
                            .text_size(font_size)
                            .text_color(cx.theme().colors().text_muted)
                            .child(number),
                    ),
                    Some(Mark::Task { checked, range }) => line.child(
                        task_box(checked, &measures, cx)
                            .id(fold_id)
                            .debug_selector(move || {
                                format!("mdlp-task-{}", if checked { "done" } else { "open" })
                            })
                            .absolute()
                            .right(measures.task_box_to_text())
                            .cursor_pointer()
                            // The press is the box's, or the editor would start a selection.
                            .on_mouse_down(MouseButton::Left, |_, window, _| {
                                window.prevent_default()
                            })
                            .on_click(on_a_click(move |_, _, cx| {
                                toggle_task_marker(&editor, &range, checked, cx);
                            })),
                    ),
                }
                .into_any_element()
            })
            .into_any_element()
        }),
        constrain_width: false,
        merge_adjacent: false,
        type_tag: Some(TypeId::of::<LivePreviewFoldTag>()),
        collapsed_text: Some(SharedString::from(" ".repeat(spaces))),
        ..FoldPlaceholder::default()
    };
    (placeholder, hasher.finish())
}

fn task_box(checked: bool, measures: &Measures, cx: &App) -> gpui::Div {
    let colors = cx.theme().colors();
    div()
        .flex()
        .items_center()
        .justify_center()
        .size(measures.task_box())
        .rounded(measures.task_box_corner())
        .border_1()
        .map(|this| {
            if checked {
                this.bg(colors.text_accent)
                    .border_color(colors.text_accent)
                    .child(
                        svg()
                            .path(IconName::Check.path())
                            .size(measures.task_box() * 0.9)
                            .flex_none()
                            .text_color(colors.editor_background),
                    )
            } else {
                this.border_color(colors.text_muted)
            }
        })
}
