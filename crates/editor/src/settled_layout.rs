//! SUZURI: Repeat a layout when an add-on moved the page after layout or
//! an ordinary editor block changed the row map. Notes prepare their own
//! widget heights before scrolling.

use collections::HashMap;
use gpui::{App, Context, Entity, Window};

use crate::{
    Editor,
    display_map::CustomBlockId,
    scroll::{Autoscroll, ScrollAnchor},
};

/// Leave room for another block owner and for scroll requests made after layout.
const LAYOUTS_PER_FRAME: usize = 8;
/// In case two heights take turns.
const MAX_FRAMES_UNSETTLED: usize = 10;

pub type AfterLayout = fn(&Entity<Editor>, &mut Window, &mut App);

#[derive(Default)]
pub(crate) struct Settling {
    frames_unsettled: usize,
    /// The heights that blocks turned out to have in this frame, in rows. They go before what was
    /// worked out ahead.
    pub(crate) drawn: HashMap<CustomBlockId, Vec<f64>>,
    has_warned: bool,
}

impl Settling {
    pub(crate) fn may_retry(&self) -> bool {
        self.frames_unsettled < MAX_FRAMES_UNSETTLED
    }

    fn end_frame(&mut self, is_settled: bool) {
        self.drawn.clear();
        self.frames_unsettled = if is_settled {
            0
        } else {
            self.frames_unsettled + 1
        };
    }

    /// The height a block gets that was drawn `rows` high in a page that has `known` for it. Of
    /// heights that take turns the block keeps the larger one.
    pub(crate) fn take_drawn(&mut self, id: CustomBlockId, rows: f64, known: f64) -> f64 {
        if rows == known {
            return known;
        }
        let drawn = self.drawn.entry(id).or_default();
        if rows < known && drawn.contains(&rows) {
            let turns = format!("{id:?} takes turns between {rows} and {known} rows");
            if cfg!(any(test, feature = "test-support")) {
                panic!("{turns}");
            } else if !std::mem::replace(&mut self.has_warned, true) {
                log::warn!("{turns}");
            }
            return known;
        }
        drawn.push(rows);
        rows
    }
}

impl Editor {
    fn lays_out_again(&self) -> bool {
        self.after_layout().is_some() && self.settling.may_retry()
    }

    fn after_layout(&self) -> Option<AfterLayout> {
        self.addons.values().find_map(|addon| addon.after_layout())
    }

    /// Whether the last layout is still right. When it is not, the next one is asked for what
    /// this one was asked for.
    fn is_settled(&mut self, asked: Option<(Autoscroll, bool)>, cx: &mut Context<Self>) -> bool {
        let Some(map) = self.last_position_map.clone() else {
            return true;
        };
        let snapshot = self.display_snapshot(cx);
        let has_new_rows = snapshot.rows_id() != map.snapshot.rows_id();
        let is_scrolled =
            self.vertical_anchor(cx) != upright(map.snapshot.scroll_anchor.scroll_anchor);
        let is_past_end = self.scroll_position(cx).y > map.scroll_max.y + 1e-6;
        if self.has_autoscroll_request() {
            return false;
        }
        // To go on alternating is for a key pressed again.
        if has_new_rows
            && !is_scrolled
            && asked.is_some_and(|(autoscroll, _)| autoscroll != Autoscroll::Next)
        {
            self.scroll_manager.autoscroll_request = asked;
        }
        !has_new_rows && !is_scrolled && !is_past_end
    }

    fn vertical_anchor(&self, cx: &App) -> ScrollAnchor {
        upright(self.scroll_manager.shared_scroll_anchor(cx).scroll_anchor)
    }
}

/// Sideways the editor sees to it itself.
fn upright(mut anchor: ScrollAnchor) -> ScrollAnchor {
    anchor.offset.x = 0.;
    anchor
}

/// Lays an editor out, again and again until the layout is right.
pub(crate) fn settled<T>(
    editor: &Entity<Editor>,
    window: &mut Window,
    cx: &mut App,
    mut lay_out: impl FnMut(&mut Window, &mut App) -> T,
) -> T {
    #[cfg(any(test, feature = "test-support"))]
    let _frame = crate::page_counts::frame(editor.entity_id());
    let lays_out_again = editor.read(cx).lays_out_again();
    let mut attempt = |window: &mut Window, cx: &mut App| {
        let asked = editor.read(cx).scroll_manager.autoscroll_request;
        let layout = lay_out(window, cx);
        // Past the limit nothing moves the page any more, or it would go on for ever.
        if lays_out_again && let Some(act) = editor.read(cx).after_layout() {
            #[cfg(any(test, feature = "test-support"))]
            let _after_layout = crate::page_counts::after_layout();
            act(editor, window, cx);
        }
        let is_settled = editor.update(cx, |editor, cx| editor.is_settled(asked, cx));
        (layout, is_settled)
    };
    if lays_out_again {
        editor.update(cx, |editor, cx| editor.keep_opening_height(window, cx));
        for _ in 1..LAYOUTS_PER_FRAME {
            let layout = window.transact(|window| match attempt(window, cx) {
                (layout, true) => Ok(layout),
                (_, false) => Err(()),
            });
            if let Ok(layout) = layout {
                editor.update(cx, |editor, _| editor.settling.end_frame(true));
                return layout;
            }
        }
    }
    let (layout, is_settled) = attempt(window, cx);
    let is_tried_again = editor.update(cx, |editor, _| {
        editor.settling.end_frame(is_settled);
        !is_settled && editor.settling.frames_unsettled <= MAX_FRAMES_UNSETTLED
    });
    if is_tried_again {
        window.request_animation_frame();
    }
    layout
}

#[cfg(test)]
mod tests {
    use std::{
        any::Any,
        cell::Cell,
        rc::Rc,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering::SeqCst},
        },
    };

    use gpui::{TestAppContext, div, point, prelude::*};

    use super::*;
    use crate::{
        Addon,
        display_map::{BlockPlacement, BlockProperties, BlockStyle},
        editor_tests::init_test,
        test::editor_test_context::EditorTestContext,
    };

    /// More than any frame may take, over all the frames that are tried.
    const ENDLESS: usize = 2 * LAYOUTS_PER_FRAME * (MAX_FRAMES_UNSETTLED + 1);

    /// Is never content with a layout.
    struct Restless {
        act: AfterLayout,
        layouts: Rc<Cell<usize>>,
    }

    impl Addon for Restless {
        fn after_layout(&self) -> Option<AfterLayout> {
            Some(self.act)
        }

        fn to_any(&self) -> &dyn Any {
            self
        }
    }

    fn count(editor: &Entity<Editor>, cx: &App) {
        let layouts = &editor
            .read(cx)
            .addon::<Restless>()
            .expect("it acts")
            .layouts;
        layouts.set(layouts.get() + 1);
        assert!(layouts.get() < ENDLESS, "the page is drawn for ever");
    }

    fn moves_the_page(editor: &Entity<Editor>, window: &mut Window, cx: &mut App) {
        count(editor, cx);
        editor.update(cx, |editor, cx| {
            let y = if editor.scroll_position(cx).y > 0. {
                0.
            } else {
                3.
            };
            editor.set_scroll_position(point(0., y), window, cx);
        });
    }

    fn finds_another_height(editor: &Entity<Editor>, _: &mut Window, cx: &mut App) {
        count(editor, cx);
        editor.update(cx, |editor, cx| {
            let count = editor.addon::<Restless>().expect("it acts").layouts.get();
            let height = 1. + (count % 2) as f32;
            editor.set_opening(Some((multi_buffer::Anchor::Min, height)), cx);
        });
    }

    /// It shows only the larger of the two heights, and a test says which block it is.
    #[gpui::test]
    #[should_panic(expected = "takes turns between 1 and 2 rows")]
    async fn test_a_block_with_two_heights_is_named(cx: &mut TestAppContext) {
        init_test(cx, |_| {});
        let mut cx = EditorTestContext::new(cx).await;
        let drawn = Arc::new(AtomicUsize::new(0));
        cx.update_editor(|editor, _, cx| {
            let block = BlockProperties {
                placement: BlockPlacement::Below(multi_buffer::Anchor::Min),
                height: Some(1),
                style: BlockStyle::Flex,
                render: Arc::new(move |cx| {
                    let rows = 2 - drawn.fetch_add(1, SeqCst) % 2;
                    div().h(cx.line_height * rows as f32).into_any_element()
                }),
                priority: 0,
            };
            editor.insert_blocks([block], None, cx);
        });
        cx.run_until_parked();
    }

    /// Whatever goes on in the layouts of a page, it comes to rest. After the next key it is laid out
    /// until it is right once more, and does not stay given up.
    #[gpui::test]
    async fn test_a_page_comes_to_rest(cx: &mut TestAppContext) {
        init_test(cx, |_| {});
        let mut cx = EditorTestContext::new(cx).await;
        cx.set_state(&format!("ˇ{}", "a line\n".repeat(200)));
        for act in [moves_the_page as AfterLayout, finds_another_height] {
            let layouts = Rc::new(Cell::new(0));
            cx.update_editor(|editor, _, _| {
                editor.register_addon(Restless {
                    act,
                    layouts: layouts.clone(),
                });
            });
            for _ in 0..3 {
                layouts.set(0);
                cx.simulate_input("x");
                for _ in 0..3 * MAX_FRAMES_UNSETTLED {
                    cx.cx.update(|window, cx| window.simulate_next_frame(cx));
                    cx.run_until_parked();
                }
                let at_rest = layouts.replace(0);
                assert!(
                    at_rest > LAYOUTS_PER_FRAME,
                    "given up after {at_rest} layouts"
                );
                cx.cx.update(|window, cx| window.simulate_next_frame(cx));
                cx.run_until_parked();
                assert_eq!(layouts.get(), 0, "it goes on");
            }
        }
    }
}
