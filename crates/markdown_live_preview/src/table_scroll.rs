//! Horizontal movement belongs to this table alone. The page keeps the vertical wheel.
use std::{ops::Range, sync::Arc};

use gpui::{
    Div, ElementId, EntityId, Hsla, Pixels, div, linear_color_stop, linear_gradient, prelude::*, px,
};
use parking_lot::Mutex;

const EDGE: Pixels = px(16.);

#[derive(Default)]
pub(super) struct Across(Arc<Mutex<Position>>);

#[derive(Default)]
struct Position {
    left: Pixels,
    editing: Option<(EntityId, Range<Pixels>, Pixels)>,
}

impl Across {
    pub(super) fn view(
        &self,
        grid: Div,
        id: ElementId,
        width: Pixels,
        full: Pixels,
        cell: Option<(EntityId, Range<Pixels>)>,
        paper: Hsla,
    ) -> impl IntoElement {
        let end = (full - width).max(px(0.));
        let left = {
            let mut here = self.0.lock();
            // Follow a newly focused cell or a change in its bounds. On other
            // frames leave the reader free to scroll away from that cell.
            let editing = cell.map(|(id, range)| (id, range, width));
            if here.editing != editing {
                if let Some((_, range, _)) = &editing {
                    let air = EDGE.min(((width - (range.end - range.start)) / 2.).max(px(0.)));
                    let first = (range.end + air - width).min(range.start - air);
                    here.left = here.left.clamp(first, range.start - air);
                }
                here.editing = editing;
            }
            here.left = here.left.clamp(px(0.), end);
            here.left
        };
        let position = self.0.clone();
        div()
            .id(id)
            .debug_selector(|| "mdlp-table-scroll".into())
            .relative()
            .flex_none()
            .w(width)
            .overflow_hidden()
            .when(end > px(0.), |view| {
                view.on_scroll(move |event, window, cx| {
                    let delta = event.delta.pixel_delta(window.line_height());
                    // Some platforms have turned Shift+wheel into an x delta already.
                    let by = if event.modifiers.shift && delta.x == px(0.) {
                        delta.y
                    } else if delta.x.abs() > delta.y.abs() {
                        delta.x
                    } else {
                        return;
                    };
                    if by == px(0.) || event.modifiers.secondary(cx) {
                        return;
                    }
                    cx.stop_propagation();
                    let mut here = position.lock();
                    let next = (here.left - by).clamp(px(0.), end);
                    if here.left != next {
                        here.left = next;
                        window.refresh();
                    }
                })
            })
            // Lay out the grid at its new position so the cells and their
            // mouse targets move together under the same clip.
            .child(grid.ml(-left))
            .when(left > px(0.), |view| view.child(edge(paper, true)))
            .when(left < end, |view| view.child(edge(paper, false)))
    }
}

fn edge(paper: Hsla, left: bool) -> Div {
    div()
        .debug_selector(|| {
            if left {
                "mdlp-more-left"
            } else {
                "mdlp-more-right"
            }
            .into()
        })
        .absolute()
        .top_0()
        .bottom_0()
        .w(EDGE)
        .map(|this| if left { this.left_0() } else { this.right_0() })
        .bg(linear_gradient(
            if left { 90. } else { 270. },
            linear_color_stop(paper, 0.),
            linear_color_stop(paper.opacity(0.), 1.),
        ))
}
