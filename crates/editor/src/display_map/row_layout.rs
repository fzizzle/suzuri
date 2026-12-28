//! SUZURI: rows of any height. A line can have room above and below its text, and an editor can
//! draw its blocks at their own height instead of rounding them up to whole rows. Together with
//! [`LineStyle::line_height`], which sets the height of the text itself, this is all that decides
//! how tall a row is.

use std::{ops::Range, sync::Arc};

use collections::HashMap;
use gpui::{App, Context, Pixels};
use multi_buffer::{Anchor, ToPoint as _};
use sum_tree::Bias;

use super::{
    BlockRow, BlockSnapshot, CustomBlockId, DisplayMap, DisplayRow, DisplaySnapshot, LineStyleMap,
    LineStyles, RowExt as _, VisualRowMap, block_map::Block,
};
use crate::Editor;

/// Room above the first row of a line and below its last one, in rows of the editor's line
/// height. The rows between keep their distance, however often the line wraps.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RowSpace {
    pub above: f32,
    pub below: f32,
}

type RowSpaces = Arc<Vec<(Range<Anchor>, RowSpace)>>;
/// Heights in rows, which need not be whole.
pub(crate) type BlockHeights = Arc<HashMap<CustomBlockId, f64>>;

#[derive(Default)]
pub(super) struct RowLayout {
    spaces: RowSpaces,
    /// Room under one line beside that of `spaces`, in rows.
    opening: Option<(Anchor, f32)>,
    /// Physical room requested, once the editor has its line height.
    opening_height: Option<Pixels>,
    /// The blocks measured so far, while blocks have their own height.
    block_heights: Option<BlockHeights>,
    resolved: Option<Resolved>,
}

/// The heights of all rows. Working them out visits every styled line, so they are kept until the
/// text, the blocks or the styles change, and scrolling costs nothing.
struct Resolved {
    blocks_version: usize,
    line_styles: LineStyles,
    maps: RowMaps,
}

#[derive(Clone)]
pub(super) struct RowMaps {
    pub(super) line_styles: Arc<LineStyleMap>,
    pub(super) spaces: Arc<Vec<(DisplayRow, RowSpace)>>,
    pub(super) block_heights: Option<BlockHeights>,
    pub(super) rows: Arc<VisualRowMap>,
}

/// Tells one way a text was laid out from another. As long as it is the same, every row is as high
/// as it was and where it was.
#[derive(Clone)]
pub struct RowsId(Arc<VisualRowMap>);

impl PartialEq for RowsId {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl DisplaySnapshot {
    pub fn rows_id(&self) -> RowsId {
        RowsId(self.row_maps.rows.clone())
    }
}

impl RowLayout {
    pub(super) fn resolve(
        &mut self,
        snapshot: &BlockSnapshot,
        blocks_version: usize,
        line_styles: &LineStyles,
    ) -> RowMaps {
        if let Some(resolved) = &self.resolved
            && resolved.blocks_version == blocks_version
            && Arc::ptr_eq(&resolved.line_styles, line_styles)
        {
            return resolved.maps.clone();
        }
        let line_style_map = LineStyleMap::new(snapshot, line_styles);
        let spaces = rows_with_space(snapshot, &self.spaces, self.opening);
        let rows = VisualRowMap::new(row_extents(
            snapshot,
            &line_style_map,
            &spaces,
            self.block_heights.as_deref(),
            self.opening,
        ));
        let maps = RowMaps {
            line_styles: Arc::new(line_style_map),
            spaces: Arc::new(spaces),
            block_heights: self.block_heights.clone(),
            rows: Arc::new(rows),
        };
        self.resolved = Some(Resolved {
            blocks_version,
            line_styles: line_styles.clone(),
            maps: maps.clone(),
        });
        maps
    }
}

fn rows_with_space(
    snapshot: &BlockSnapshot,
    spaces: &[(Range<Anchor>, RowSpace)],
    opening: Option<(Anchor, f32)>,
) -> Vec<(DisplayRow, RowSpace)> {
    let buffer = snapshot.buffer_snapshot();
    let row_at = |anchor: Anchor, bias| {
        let point = snapshot
            .wrap_snapshot
            .make_wrap_point(anchor.to_point(buffer), bias);
        DisplayRow(snapshot.to_block_point(point).row().0)
    };
    let mut rows: HashMap<DisplayRow, RowSpace> = HashMap::default();
    let mut widen = |row: DisplayRow, space: RowSpace| {
        // A block fills its rows, and has no text to keep away from.
        if snapshot.is_block_line(BlockRow(row.0)) {
            return;
        }
        let entry = rows.entry(row).or_default();
        entry.above = entry.above.max(space.above);
        entry.below = entry.below.max(space.below);
    };
    for (range, space) in spaces {
        if space.above > 0.0 {
            widen(
                row_at(range.start, Bias::Left),
                RowSpace {
                    below: 0.0,
                    ..*space
                },
            );
        }
        if space.below > 0.0 {
            widen(
                row_at(range.end, Bias::Right),
                RowSpace {
                    above: 0.0,
                    ..*space
                },
            );
        }
    }
    if let Some((anchor, height)) = opening {
        let row = row_at(anchor, Bias::Right);
        if !snapshot.is_block_line(BlockRow(row.0)) {
            rows.entry(row).or_default().below += height;
        }
    }
    let mut rows = rows.into_iter().collect::<Vec<_>>();
    rows.sort_unstable_by_key(|(row, _)| *row);
    rows
}

/// The rows that are not one row high, as their start, their number and their height.
fn row_extents(
    snapshot: &BlockSnapshot,
    line_styles: &LineStyleMap,
    spaces: &[(DisplayRow, RowSpace)],
    block_heights: Option<&HashMap<CustomBlockId, f64>>,
    opening: Option<(Anchor, f32)>,
) -> Vec<(f64, f64, f64)> {
    // The sort is stable and an extent that starts inside another is dropped, so the blocks come
    // first.
    let mut extents = Vec::new();
    // The room under a block is part of the rows that it takes up.
    let opening = opening.and_then(|(anchor, height)| {
        let point = anchor.to_point(snapshot.buffer_snapshot());
        let point = snapshot.wrap_snapshot.make_wrap_point(point, Bias::Right);
        let row = snapshot.to_block_point(point).row();
        let is_in_block = snapshot.is_block_line(row);
        is_in_block.then_some((row, f64::from(height)))
    });
    let block_heights = block_heights.filter(|heights| !heights.is_empty());
    if block_heights.is_some() || opening.is_some() {
        let end = snapshot.max_point().row() + BlockRow(1);
        extents.extend(
            snapshot
                .blocks_in_range(BlockRow(0)..end)
                .filter_map(|(row, block)| {
                    let rows = block.height();
                    let below = opening
                        .filter(|(at, _)| (row.0..row.0 + rows).contains(&at.0))
                        .map(|(_, height)| height);
                    let own = match (block, block_heights) {
                        (Block::Custom(custom), Some(heights)) => heights.get(&custom.id).copied(),
                        _ => None,
                    };
                    let own = own.filter(|height| *height > 0.0);
                    if rows == 0 || (own.is_none() && below.is_none()) {
                        return None;
                    }
                    let height = own.unwrap_or(f64::from(rows)) + below.unwrap_or_default();
                    Some((f64::from(row.0), f64::from(rows), height))
                }),
        );
    }
    let mut text_rows: HashMap<DisplayRow, f64> = HashMap::default();
    for span in &line_styles.spans {
        let height = f64::from(span.style.line_height);
        for row in span.start_row.0..span.end_row.0 {
            text_rows.insert(DisplayRow(row), height);
        }
    }
    for (row, space) in spaces {
        *text_rows.entry(*row).or_insert(1.0) += f64::from(space.above) + f64::from(space.below);
    }
    extents.extend(
        text_rows
            .into_iter()
            .map(|(row, height)| (row.as_f64(), 1.0, height)),
    );
    extents.sort_by(|left, right| left.0.total_cmp(&right.0));
    extents
}

impl DisplayMap {
    /// Replaces the room around every line. See [`Editor::set_row_spaces`].
    pub fn set_row_spaces(&mut self, mut spaces: Vec<(Range<Anchor>, RowSpace)>) {
        spaces.retain(|(_, space)| {
            let valid = space.above.is_finite()
                && space.below.is_finite()
                && space.above >= 0.0
                && space.below >= 0.0;
            if !valid {
                log::error!("Ignoring invalid row space: {space:?}");
            }
            valid && *space != RowSpace::default()
        });
        if spaces.is_empty() && self.row_layout.spaces.is_empty() {
            return;
        }
        self.row_layout.spaces = Arc::new(spaces);
        self.row_layout.resolved = None;
    }

    /// Returns whether that changed anything. See [`Editor::set_opening`].
    pub fn set_opening(&mut self, opening: Option<(Anchor, f32)>) -> bool {
        let opening = opening.filter(|(_, height)| height.is_finite() && *height > 0.0);
        // An explicit request gives rows in the current look. Six rows can
        // now mean 144 px even when the previous six meant 138.
        self.row_layout.opening_height = None;
        if self.row_layout.opening == opening {
            return false;
        }
        self.row_layout.opening = opening;
        self.row_layout.resolved = None;
        true
    }

    /// The contents of the opening stay the same size across a change of look.
    fn resolve_opening(&mut self, line_height: Pixels) -> bool {
        let layout = &mut self.row_layout;
        let Some((_, rows)) = &mut layout.opening else {
            return false;
        };
        let height = *layout.opening_height.get_or_insert(line_height * *rows);
        let current = height / line_height;
        if (*rows - current).abs() < 1e-6 {
            return false;
        }
        *rows = current;
        layout.resolved = None;
        true
    }

    /// Returns whether that changed anything. See [`Editor::set_exact_block_heights`].
    pub fn set_exact_block_heights(&mut self, exact: bool) -> bool {
        if self.row_layout.block_heights.is_some() == exact {
            return false;
        }
        self.row_layout.block_heights = exact.then(Default::default);
        self.row_layout.resolved = None;
        true
    }

    /// Takes the heights blocks were just measured at.
    pub(crate) fn set_measured_block_heights(&mut self, measured: HashMap<CustomBlockId, f64>) {
        let Some(heights) = &mut self.row_layout.block_heights else {
            return;
        };
        let heights = Arc::make_mut(heights);
        heights.retain(|id, _| self.block_map.contains_custom_block(*id));
        heights.extend(measured);
        self.row_layout.resolved = None;
    }

    /// Returns whether that changed anything. See [`Editor::set_block_heights_ahead`].
    pub(crate) fn set_block_heights_ahead(
        &mut self,
        mut heights: HashMap<CustomBlockId, f64>,
        cx: &mut Context<Self>,
    ) -> bool {
        heights.retain(|id, height| {
            height.is_finite() && self.block_map.custom_block_rows(*id).is_some()
        });
        let rows = heights
            .iter()
            .map(|(id, height)| (*id, crate::blocks_ahead::block_span(*height)))
            .filter(|(id, rows)| self.block_map.custom_block_rows(*id) != Some(*rows))
            .collect::<HashMap<_, _>>();
        if let Some(known) = &self.row_layout.block_heights {
            heights.retain(|id, height| known.get(id) != Some(height));
        } else {
            heights.clear();
        }
        let is_changed = !rows.is_empty() || !heights.is_empty();
        if !heights.is_empty() {
            self.set_measured_block_heights(heights);
        }
        if !rows.is_empty() {
            self.resize_blocks(rows, cx);
        }
        is_changed
    }
}

impl DisplaySnapshot {
    /// The room above and below the text of `row`, in rows.
    pub fn row_space(&self, row: DisplayRow) -> RowSpace {
        self.row_maps
            .spaces
            .binary_search_by_key(&row, |(row, _)| *row)
            .ok()
            .and_then(|index| self.row_maps.spaces.get(index))
            .map(|(_, space)| *space)
            .unwrap_or_default()
    }

    /// The height of `row` without the room around its text.
    pub fn text_line_height(&self, row: DisplayRow, line_height: Pixels) -> Pixels {
        let space = self.row_space(row);
        self.visual_line_height(row, line_height) - line_height * (space.above + space.below)
    }

    /// The heights of the blocks measured so far, or `None` while blocks take whole rows.
    pub(crate) fn exact_block_heights(&self) -> Option<&HashMap<CustomBlockId, f64>> {
        self.row_maps.block_heights.as_deref()
    }
}

impl Editor {
    /// Gives lines room above and below their text, replacing what was set before. The text, the
    /// cursor and the start and end of a selection keep to the text, a click in the room is a click
    /// on the line. Where several ranges start or end in a row, the widest room counts.
    ///
    /// The height of the text itself, and so of an empty line, is [`Editor::style_lines`]'s.
    pub fn set_row_spaces(
        &mut self,
        spaces: Vec<(Range<Anchor>, RowSpace)>,
        cx: &mut Context<Self>,
    ) {
        self.display_map
            .update(cx, |map, _| map.set_row_spaces(spaces));
        cx.notify();
    }

    /// Opens the page under the line at an anchor, by a height in rows, for something that is drawn
    /// there for a while. It comes on top of the room that the line has anyway, and there is one in
    /// an editor. Where a block takes the place of the line, it opens under all of the block.
    pub fn set_opening(&mut self, opening: Option<(Anchor, f32)>, cx: &mut Context<Self>) {
        if self
            .display_map
            .update(cx, |map, _| map.set_opening(opening))
        {
            for addon in self.addons.values() {
                addon.opening_changed();
            }
            cx.notify();
        }
    }

    pub(crate) fn resolve_opening(&self, height: Pixels, cx: &mut App) -> bool {
        self.opening(cx).is_some()
            && self
                .display_map
                .update(cx, |map, _| map.resolve_opening(height))
    }

    /// What [`Editor::set_opening`] was given last. It may be somebody else's by now.
    pub fn opening(&self, cx: &App) -> Option<(Anchor, f32)> {
        self.display_map.read(cx).row_layout.opening
    }

    /// Draws custom blocks at the height of what is in them, instead of rounding it up to whole
    /// rows.
    pub fn set_exact_block_heights(&mut self, exact: bool, cx: &mut Context<Self>) {
        if self
            .display_map
            .update(cx, |map, _| map.set_exact_block_heights(exact))
        {
            cx.notify();
        }
    }

    /// Whether to draw the user's own cursors. Selected text stays marked without them.
    pub fn set_show_local_cursors(&mut self, show: bool, cx: &mut Context<Self>) {
        if self.hide_local_cursors == show {
            self.hide_local_cursors = !show;
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Modifiers, TestAppContext, VisualTestContext, div, point, prelude::*, px, size};
    use multi_buffer::{MultiBufferRow, MultiBufferSnapshot};
    use text::Point;

    use super::*;
    use crate::{
        EditorMode, HighlightKey, MultiBuffer,
        display_map::{
            BlockPlacement, BlockProperties, BlockStyle, DisplayPoint, LineStyle,
            ToDisplayPoint as _,
        },
        editor_tests::init_test,
        element::PositionMap,
    };

    fn line(row: u32, snapshot: &MultiBufferSnapshot) -> Range<Anchor> {
        let end = Point::new(row, snapshot.line_len(MultiBufferRow(row)));
        snapshot.anchor_before(Point::new(row, 0))..snapshot.anchor_after(end)
    }

    fn drawn(
        editor: &gpui::Entity<Editor>,
        cx: &mut VisualTestContext,
    ) -> std::rc::Rc<PositionMap> {
        cx.run_until_parked();
        editor
            .read_with(cx, |editor, _| editor.last_position_map.clone())
            .expect("the editor was drawn")
    }

    #[gpui::test]
    fn test_room_around_lines_and_blocks_at_their_own_height(cx: &mut TestAppContext) {
        init_test(cx, |_| {});
        let (editor, cx) = cx.add_window_view(|window, cx| {
            let buffer = MultiBuffer::build_simple("one\n\nheading\ntext\nblock\nlast", cx);
            Editor::new(EditorMode::full(), buffer, None, window, cx)
        });
        cx.simulate_resize(size(px(600.), px(600.)));
        let line_height = drawn(&editor, cx).line_height;

        editor.update(cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            editor.style_lines(
                HighlightKey::MarkdownLivePreview(0),
                vec![line(1, &snapshot)],
                LineStyle {
                    font_scale: 1.0,
                    line_height: 0.5,
                },
                cx,
            );
            editor.set_row_spaces(
                vec![(
                    line(2, &snapshot),
                    RowSpace {
                        above: 2.0,
                        below: 0.75,
                    },
                )],
                cx,
            );
            editor.set_exact_block_heights(true, cx);
            editor.insert_blocks(
                [BlockProperties {
                    placement: BlockPlacement::Replace(
                        snapshot.anchor_before(Point::new(4, 0))
                            ..=snapshot.anchor_after(Point::new(4, 5)),
                    ),
                    height: Some(1),
                    style: BlockStyle::Flex,
                    render: Arc::new(|cx| div().h(cx.line_height * 2.5).into_any_element()),
                    priority: 0,
                }],
                None,
                cx,
            );
        });
        let map = drawn(&editor, cx);

        // One row, half a row, the room, the heading, the room below it, one row, the block.
        let top_of = |buffer_row| {
            let row = Point::new(buffer_row, 0)
                .to_display_point(&map.snapshot)
                .row();
            map.snapshot.visual_y_for_row(row.as_f64())
        };
        assert_eq!(
            [0, 1, 2, 3, 4, 5].map(top_of),
            [0.0, 1.0, 1.5, 5.25, 6.25, 8.75]
        );

        // A click lands on what is drawn there, and in the room on the line it belongs to.
        let click = |y: f32, cx: &mut VisualTestContext| {
            let position = map.text_hitbox.bounds.origin + point(px(2.), line_height * y);
            cx.simulate_click(position, Modifiers::none());
            editor.update(cx, |editor, cx| {
                editor
                    .selections
                    .newest::<Point>(&editor.display_snapshot(cx))
                    .head()
                    .row
            })
        };
        for (y, row) in [
            (0.5, 0),
            (1.25, 1),
            (1.6, 2),
            (4.0, 2),
            (5.2, 2),
            (5.5, 3),
            (9.0, 5),
        ] {
            assert_eq!(click(y, cx), row, "at {y}");
        }

        // The cursor stands beside the text, not in the room above it.
        click(4.0, cx);
        drawn(&editor, cx);
        let cursor = editor
            .read_with(cx, |editor, _| editor.pixel_position_of_newest_cursor)
            .expect("the cursor is on the screen");
        assert_eq!(
            cursor.y - map.text_hitbox.bounds.origin.y,
            line_height * 4.0
        );

        // Typing above moves the room along with its line.
        editor.update_in(cx, |editor, window, cx| {
            editor.change_selections(Default::default(), window, cx, |selections| {
                selections.select_ranges([Point::new(0, 0)..Point::new(0, 0)]);
            });
            editor.insert("\n", window, cx);
        });
        let map = drawn(&editor, cx);
        assert_eq!(map.snapshot.visual_y_for_row(4.0), 6.25);
        assert_eq!(map.snapshot.row_space(DisplayRow(3)).above, 2.0);

        editor.update(cx, |editor, cx| {
            editor.set_row_spaces(Vec::new(), cx);
            editor.set_exact_block_heights(false, cx);
        });
        let map = drawn(&editor, cx);
        let last = map.snapshot.max_point().row();
        assert_eq!(map.snapshot.visual_y_for_row(last.as_f64()), 7.5);
    }

    #[gpui::test]
    fn test_an_opening_comes_on_top_of_the_room_of_its_line(cx: &mut TestAppContext) {
        init_test(cx, |_| {});
        let (editor, cx) = cx.add_window_view(|window, cx| {
            let buffer = MultiBuffer::build_simple("one\ntwo\nthree", cx);
            Editor::new(EditorMode::full(), buffer, None, window, cx)
        });
        let heights = |cx: &mut VisualTestContext| {
            let map = drawn(&editor, cx);
            [0, 1, 2].map(|row| map.snapshot.visual_line_height(DisplayRow(row), px(1.)))
        };
        editor.update(cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let two = line(1, &snapshot);
            let space = RowSpace {
                above: 0.5,
                below: 0.25,
            };
            editor.set_row_spaces(vec![(two.clone(), space)], cx);
            editor.set_opening(Some((two.end, 3.5)), cx);
        });
        assert_eq!(heights(cx), [px(1.), px(5.25), px(1.)]);
        // The room of the lines is set anew without closing it, and it closes without them.
        editor.update(cx, |editor, cx| editor.set_row_spaces(Vec::new(), cx));
        assert_eq!(heights(cx), [px(1.), px(4.5), px(1.)]);
        editor.update(cx, |editor, cx| editor.set_opening(None, cx));
        assert_eq!(heights(cx), [px(1.); 3]);
    }

    /// Whether or not blocks are drawn at their own height.
    #[gpui::test]
    fn test_an_opening_under_a_block_is_below_all_of_it(cx: &mut TestAppContext) {
        init_test(cx, |_| {});
        let (editor, cx) = cx.add_window_view(|window, cx| {
            let buffer = MultiBuffer::build_simple("one\nblock\nof two\nlast", cx);
            Editor::new(EditorMode::full(), buffer, None, window, cx)
        });
        let end = editor.update(cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let (first, last) = (line(1, &snapshot), line(2, &snapshot));
            let block = BlockProperties {
                placement: BlockPlacement::Replace(first.start..=last.end),
                height: Some(3),
                style: BlockStyle::Fixed,
                render: std::sync::Arc::new(|_| div().h(px(30.)).into_any_element()),
                priority: 0,
            };
            editor.insert_blocks([block], None, cx);
            last.end
        });
        let last_line = |cx: &mut VisualTestContext| {
            let map = drawn(&editor, cx);
            let last = map.snapshot.max_point().row();
            map.snapshot.visual_y_for_row(last.as_f64())
        };
        for is_exact in [false, true] {
            editor.update(cx, |editor, cx| {
                editor.set_exact_block_heights(is_exact, cx);
                editor.set_opening(None, cx);
            });
            let closed = last_line(cx);
            editor.update(cx, |editor, cx| editor.set_opening(Some((end, 2.5)), cx));
            assert!((last_line(cx) - closed - 2.5).abs() < 0.01, "{is_exact}");
            assert_eq!(
                editor.read_with(cx, |editor, cx| editor.opening(cx)),
                Some((end, 2.5))
            );
        }
    }

    #[gpui::test]
    fn test_only_the_ends_of_a_wrapped_line_have_room(cx: &mut TestAppContext) {
        init_test(cx, |_| {});
        let (editor, cx) = cx.add_window_view(|window, cx| {
            let buffer = MultiBuffer::build_simple("aaaa bbbb cccc\nend", cx);
            let mut editor = Editor::new(EditorMode::full(), buffer, None, window, cx);
            editor.set_wrap_width(Some(px(60.)), cx);
            editor
        });
        let heights = editor.update(cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            editor.display_map.update(cx, |map, cx| {
                map.set_wrap_width(Some(px(60.)), cx);
                map.set_row_spaces(vec![(
                    line(0, &snapshot),
                    RowSpace {
                        above: 0.5,
                        below: 0.25,
                    },
                )]);
                let snapshot = map.snapshot(cx);
                let end = Point::new(1, 0).to_display_point(&snapshot);
                assert!(end > DisplayPoint::new(DisplayRow(2), 0), "the line wraps");
                (0..=end.row().0)
                    .map(|row| snapshot.visual_line_height(DisplayRow(row), px(1.)))
                    .collect::<Vec<_>>()
            })
        });
        let (first, rest) = heights.split_first().expect("rows");
        assert_eq!(*first, px(1.5));
        assert_eq!(&rest[rest.len() - 2..], [px(1.25), px(1.)]);
        assert!(
            rest[..rest.len() - 2]
                .iter()
                .all(|height| *height == px(1.))
        );
    }
}
