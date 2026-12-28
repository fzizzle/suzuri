//! A callout or quote as it is drawn, with a body that is an editor of its own.

use crate::{
    LivePreviewAddon, aim, attach_live_preview,
    callout_text::{CalloutKind, folded_by_mark, quote_line_prefix_len},
    callout_title::{self, CalloutTitle},
    clicked_in_sight, column,
    formulas::awaits_formulas,
    frame_wait, frames_page, heights, leave_formula_cursor,
    markers::BlockRenderKind,
    note_style::{MarkdownLivePreviewSettings, block_quote_border_color},
    page, pdf_page,
    reading::{self, page::Look},
    recompute, reveal_source_on_mouse_down,
    title_press::DrawnTitle,
};
use collections::HashMap;
use editor::{Editor, EditorEvent, EditorMode, display_map::RenderBlock};
use gpui::{
    App, AppContext as _, Context, ElementId, Entity, EntityId, Focusable as _, IntoElement,
    MouseButton, MouseDownEvent, RetainAllImageCache, SharedString, TextStyleRefinement,
    WeakEntity, Window, rems,
};
use language::{Buffer, Capability, Language, LanguageRegistry, language_settings::SoftWrap};
use multi_buffer::{
    Anchor, MultiBuffer, MultiBufferRow, MultiBufferSnapshot, ToOffset as _, ToPoint as _,
};
use project::Project;
use settings::Settings as _;
use std::{ops::Range, path::PathBuf, sync::Arc};
use text::Point;
use ui::prelude::*;
use util::ResultExt as _;

pub(super) struct CalloutBody {
    // Render closures outlive edits around the block. Remounts need the
    // current anchors and link definitions even if no editor was resident.
    pub(super) state: parking_lot::Mutex<CalloutBodyState>,
}

pub(super) struct CalloutBodyState {
    pub(super) source: SharedString,
    pub(super) parent: CalloutParent,
    pub(super) editor: Option<Entity<Editor>>,
}

// Keep recent bodies for small reversals while scrolling. The block itself
// stays mounted with its measured height, even after its editor is released.
const WARM_CALLOUT_BODIES: usize = 16;

#[derive(Default)]
pub(super) struct CalloutBodyCache {
    drawn: HashMap<gpui::EntityId, std::sync::Weak<CalloutBody>>,
    /// Laid out only to know how high they are. See `heights`.
    measured: Vec<std::sync::Weak<CalloutBody>>,
    recent: std::collections::VecDeque<(gpui::EntityId, std::sync::Weak<CalloutBody>)>,
}

impl CalloutBodyCache {
    fn finish_frame(&mut self, window: &Window, cx: &App) {
        self.recent
            .retain(|(id, body)| body.strong_count() > 0 && !self.drawn.contains_key(id));
        while self.recent.len() > WARM_CALLOUT_BODIES {
            let Some((_, body)) = self.recent.pop_front() else {
                break;
            };
            if let Some(body) = body.upgrade() {
                let mut state = body.state.lock();
                if let Some(editor) = &state.editor
                    && !Self::has_reader_state(editor, window, cx)
                {
                    state.editor = None;
                }
            }
        }
        self.recent.extend(self.drawn.drain());
        for body in std::mem::take(&mut self.measured) {
            let Some(body) = body.upgrade() else {
                continue;
            };
            let mut state = body.state.lock();
            if let Some(editor) = &state.editor
                && !self.recent.iter().any(|(id, _)| *id == editor.entity_id())
                && !Self::has_reader_state(editor, window, cx)
                // Those are measured once more.
                && !editor
                    .read(cx)
                    .addon::<LivePreviewAddon>()
                    .is_some_and(|addon| awaits_formulas(addon, cx))
            {
                state.editor = None;
            }
        }
    }

    // A nested toggle is anchored in a particular read-only buffer. Keep
    // that branch intact until the enclosing source changes.
    fn has_reader_state(editor: &Entity<Editor>, window: &Window, cx: &App) -> bool {
        let editor = editor.read(cx);
        editor.is_focused(window)
            || editor.addon::<LivePreviewAddon>().is_some_and(|addon| {
                !addon.callout_collapse.is_empty()
                    || addon.callout_bodies.iter().any(|body| {
                        body.state
                            .lock()
                            .editor
                            .as_ref()
                            .is_some_and(|child| Self::has_reader_state(child, window, cx))
                    })
            })
    }
}

pub(super) fn refocus_main_editor(editor: &Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let focus_handle = editor.focus_handle(cx);
    window.focus(&focus_handle, cx);
}

/// The line to the left of a nested callout, and the space after it.
const SIDE_LINE_WIDTH: Pixels = gpui::px(1.);

const SIDE_LINE_GAP: Pixels = gpui::px(12.);

/// Renders a callout the way a printed page would: its title, then its body,
/// both on the text's own left edge.
///
/// A collapsible callout's title row claims its own click so it toggles
/// instead of revealing source, the way a rendered code block's copy button
/// does. Everything else falls through to the wrapper and reveals the markdown
/// for editing, like any other block widget.
#[allow(clippy::too_many_arguments)]
pub(super) fn render_callout_block(
    kind: CalloutKind,
    title: CalloutTitle,
    body: Option<CalloutBodyEditor>,
    editor: WeakEntity<Editor>,
    range: Range<Anchor>,
    indent_columns: u32,
    collapsible: bool,
    collapsed: bool,
    side_line: bool,
) -> RenderBlock {
    Arc::new(move |block_cx| {
        let title_color = kind.title_color(collapsed, block_cx.app);
        let line_color = block_cx.app.theme().colors().border_variant;
        let gutter_width =
            block_cx.margins.gutter.full_width() + block_cx.em_width * indent_columns as f32;
        // The scroll range and the scrollbar are both in `max_width`, and the
        // text must wrap short of them.
        let right_margin = block_cx.margins.right;
        let width = editor
            .upgrade()
            .and_then(|entity| entity.read(block_cx.app).last_bounds().copied())
            .map_or(block_cx.max_width, |bounds| {
                (bounds.size.width - right_margin)
                    .max(gpui::px(1.))
                    .min(block_cx.max_width)
            });
        // The title row is the only stateful element in the block, so the
        // block's own id is enough to keep it distinct from every other
        // callout on screen.
        let title_id = block_cx.block_id;
        let start = range.start;
        if Look::of_weak(&editor, block_cx.app).is_reading() {
            return reading::callout::render(
                kind,
                &title,
                body.as_ref(),
                reading::callout::Folding {
                    is_possible: collapsible,
                    is_folded: collapsed,
                },
                &editor,
                &range,
                gutter_width,
                width,
                block_cx,
            );
        }
        // A folded title is cut short so that its triangle still fits.
        let title_gap = rems(0.375);
        let rem_size = block_cx.window.rem_size();
        let mut title_width =
            width - gutter_width - (title_gap + IconSize::XSmall.rems()).to_pixels(rem_size);
        if side_line {
            title_width -= SIDE_LINE_WIDTH + SIDE_LINE_GAP;
        }
        let drawn_title = DrawnTitle::default();
        let title_element = title.render(
            title_color,
            !collapsed || kind.is_alert(),
            title_width,
            &drawn_title,
            &editor,
            block_cx.window,
            block_cx.app,
        );
        let title_element = reading::marked_title(title_element, &editor, &range, block_cx.app);
        let editor_body = body
            .as_ref()
            .map(|body| body.render(block_cx.window, block_cx.app));
        let toggle_editor = editor.clone();
        let toggle_range = range.clone();

        // The rows of the block can be higher than what is drawn in them.
        column::with_even_room()
            .relative()
            .child(aim_beside(
                body.as_ref().map(|body| &body.body),
                Some((drawn_title, range.clone())),
                &editor,
            ))
            .pl(gutter_width)
            .w(width)
            .cursor(reading::widget_cursor(&editor, block_cx.app))
            .on_mouse_down(
                MouseButton::Left,
                reveal_source_on_mouse_down(editor.clone(), start),
            )
            .child(
                v_flex()
                    .debug_selector({
                        let title = title.source.clone();
                        move || format!("mdlp-callout-{title}")
                    })
                    // A formula a few pixels taller than the line would round
                    // a folded title up to two rows. It may use the leading
                    // around it instead. An open box has no room of its own: its
                    // title and its body are rows, as its lines are, and any
                    // more would round it up by a row.
                    .when(collapsed, |this| {
                        this.my(-callout_title::FOLDED_TITLE_LEADING)
                    })
                    .when(side_line, |this| {
                        this.border_l(SIDE_LINE_WIDTH)
                            .border_color(line_color)
                            .pl(SIDE_LINE_GAP)
                    })
                    .child(
                        h_flex()
                            .id(title_id)
                            .debug_selector({
                                let title = title.source.clone();
                                move || format!("mdlp-callout-title-{title}")
                            })
                            .gap(title_gap)
                            .items_center()
                            .when(collapsible, |this| {
                                this.on_mouse_down(MouseButton::Left, |_, window, _| {
                                    window.prevent_default()
                                })
                                .on_click(move |_, _, cx| {
                                    toggle_callout(&toggle_editor, &toggle_range, collapsed, cx);
                                })
                            })
                            .child(title_element)
                            .when(collapsible, |this| {
                                this.child(
                                    Icon::new(if collapsed {
                                        IconName::ChevronRight
                                    } else {
                                        IconName::ChevronDown
                                    })
                                    .size(IconSize::XSmall)
                                    .color(Color::Muted),
                                )
                            }),
                    )
                    .children(editor_body),
            )
            .into_any_element()
    })
}

pub(super) fn render_quote_block(
    body: Option<CalloutBodyEditor>,
    editor: WeakEntity<Editor>,
    range: Range<Anchor>,
    indent_columns: u32,
) -> RenderBlock {
    Arc::new(move |block_cx| {
        let quote_settings = MarkdownLivePreviewSettings::get_global(block_cx.app);
        let border_width = quote_settings.block_quote_border_width.map(gpui::px);
        let gap = quote_settings.block_quote_gap.map(gpui::px);
        let border_color = block_quote_border_color(block_cx.app);
        let start = range.start;
        let gutter_width =
            block_cx.margins.gutter.full_width() + block_cx.em_width * indent_columns as f32;
        // The scroll range can exceed the pane width because of other source
        // lines. Rendered prose must wrap inside the visible editor instead.
        let visible_width = editor
            .upgrade()
            .and_then(|entity| {
                entity
                    .read(block_cx.app)
                    .last_bounds()
                    .map(|bounds| bounds.size.width)
            })
            .unwrap_or(block_cx.max_width);
        let max_width = block_cx
            .max_width
            .min((visible_width - block_cx.margins.right).max(gpui::px(1.)));
        let body_element = body
            .as_ref()
            .map(|body| body.render(block_cx.window, block_cx.app));

        div()
            .debug_selector(|| "mdlp-prose-block".into())
            // The editor rounds block heights up to whole rows. Share that
            // unused space above and below a quote instead of leaving it below.
            .flex()
            .flex_col()
            .justify_center()
            .h_full()
            .relative()
            .child(aim_beside(
                body.as_ref().map(|body| &body.body),
                None,
                &editor,
            ))
            .pl(gutter_width)
            .w(max_width)
            .cursor(reading::widget_cursor(&editor, block_cx.app))
            .on_mouse_down(
                MouseButton::Left,
                reveal_source_on_mouse_down(editor.clone(), start),
            )
            .child(
                v_flex()
                    .debug_selector(|| "markdown-quote".into())
                    .pl_4()
                    .border_l_4()
                    .when_some(border_width, |block, width| block.border_l(width))
                    .when_some(gap, |block, gap| block.pl(gap))
                    .border_color(border_color)
                    .map(|quote| match body_element {
                        Some(element) => quote.child(element),
                        None => quote.h(block_cx.line_height),
                    }),
            )
            .into_any_element()
    })
}

/// Lies under a callout or a quote. A press beside its text puts the cursor on the line that is
/// drawn there, and one above the text of a callout in its title. The editor by itself only finds
/// the start of the block, where a letter before the `>` would break it. What is drawn on top of
/// this hears of the press later, and can say the place more exactly.
fn aim_beside(
    body: Option<&Arc<CalloutBody>>,
    title: Option<(DrawnTitle, Range<Anchor>)>,
    editor: &WeakEntity<Editor>,
) -> impl IntoElement {
    let body = body.cloned();
    let editor = editor.clone();
    gpui::canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                // Not in the gutter, where a click selects lines.
                let is_over_text = || {
                    let drawn = editor.upgrade()?.read(cx).drawn_text()?;
                    Some(drawn.bounds().contains(&event.position))
                };
                if phase != gpui::DispatchPhase::Capture
                    || !(bounds.top()..bounds.bottom()).contains(&event.position.y)
                    || is_over_text() != Some(true)
                    || !aim::shows_source(&editor, event, window, cx)
                {
                    return;
                }
                let text = body.as_ref().and_then(|body| {
                    let state = body.state.lock();
                    let drawn = state.editor.as_ref()?.read(cx).drawn_text()?;
                    Some((drawn, state.parent.clone()))
                });
                if let Some((title, range)) = &title
                    && text
                        .as_ref()
                        .is_none_or(|(drawn, _)| event.position.y < drawn.bounds().top())
                {
                    return title.aim(&editor, range, event, window, cx);
                }
                let place = text
                    .and_then(|(drawn, parent)| place_beside(&drawn, &parent, event.position, cx));
                if let Some(place) = place {
                    editor
                        .update(cx, |editor, _| editor.aim_press(event.position, place))
                        // The editor was closed.
                        .ok();
                }
            })
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The start of the line beside `position`, or its end when that is on the right. `None` in the
/// text, which has a mouse of its own.
fn place_beside(
    drawn: &editor::DrawnText,
    parent: &CalloutParent,
    position: gpui::Point<gpui::Pixels>,
    cx: &App,
) -> Option<Anchor> {
    let bounds = drawn.bounds();
    if bounds.contains(&position) {
        return None;
    }
    let last_line = bounds.bottom() - gpui::px(1.);
    let row = drawn.row_at(position.y.min(last_line).max(bounds.top()))?;
    let map = &drawn.snapshot().display_snapshot;
    let column = if position.x < bounds.left() {
        0
    } else {
        map.line_len(row)
    };
    let point = editor::DisplayPoint::new(row, column).to_point(map);
    let snapshot = parent
        .editor
        .upgrade()?
        .read(cx)
        .buffer()
        .read(cx)
        .snapshot(cx);
    Some(snapshot.anchor_before(parent.position(point, &snapshot)))
}

/// How positions inside a body editor map back into the enclosing editor.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum BodyMapping {
    /// The text belongs to another file, so every position maps to the embed.
    Embed,
    CalloutQuote,
    /// Body begins `first_row_offset` rows after the opening fence with no line
    /// prefix and ends before the closing `:::` fence.
    Quarto {
        first_row_offset: u32,
    },
    /// Like a callout, with its text starting on the first line that has any.
    PlainQuote {
        first_row_offset: u32,
        indent_columns: u32,
    },
}

/// Everything needed to draw a callout's body with an editor of its own.
///
/// The `markdown` crate knows neither math nor nested callouts, and live
/// preview knows both, so the body is a small note rendered by live preview.
/// It is built when the callout is first drawn rather than when decorations
/// are applied: a note can hold hundreds of callouts, few of them on screen.
pub(super) struct CalloutBodyEditor {
    pub(super) body: Arc<CalloutBody>,
    pub(super) cache: Arc<parking_lot::Mutex<CalloutBodyCache>>,
    pub(super) language: Option<Arc<Language>>,
    pub(super) language_registry: Option<Arc<LanguageRegistry>>,
    pub(super) project: Option<Entity<Project>>,
    pub(super) image_cache: Entity<RetainAllImageCache>,
    pub(super) drawing_cache: Entity<suzuri_ink::DrawingCache>,
    pub(super) pdf_pages: Entity<pdf_page::PageStore>,
    pub(super) diagrams: Entity<frames_page::NoteDiagrams>,
    pub(super) places: Arc<parking_lot::Mutex<page::Places>>,
}

/// Where the text of an embedded body editor lives in `editor`.
#[derive(Clone)]
pub(super) struct CalloutParent {
    pub(super) editor: WeakEntity<Editor>,
    pub(super) range: Range<Anchor>,
    pub(super) base_directory: Option<PathBuf>,
    /// The note's link definitions, which lie outside the callout.
    pub(super) definitions: SharedString,
    pub(super) mapping: BodyMapping,
    /// The embedded note this body is part of, if any, so that a `#heading`
    /// link in it opens that note.
    pub(super) source_note: Option<PathBuf>,
    /// The notes being drawn, from the outermost in, so that two notes
    /// embedding each other do not nest forever.
    pub(super) embed_ancestors: Vec<PathBuf>,
    /// The same for the sections of one note that embed each other.
    pub(super) embed_sections: Vec<SharedString>,
    /// The whole note this body is part of, when the body embeds a section of
    /// it. The body cannot read it from the note's editor, which is in the
    /// middle of an update when the body is recomputed.
    pub(super) note_text: SharedString,
    pub(super) quarto: bool,
    /// A comment that opens in the callout's title goes on in the body.
    pub(super) starts_in_comment: bool,
    /// Whether the note is being read. See [`reading`].
    pub(super) reading: bool,
    /// What the callout is, if it is one.
    pub(super) kind: Option<CalloutKind>,
}

impl CalloutParent {
    pub(super) fn edits_parent(&self) -> bool {
        !matches!(self.mapping, BodyMapping::Embed)
    }

    pub(super) fn muted_text(&self) -> bool {
        matches!(self.mapping, BodyMapping::PlainQuote { .. })
    }

    pub(super) fn is_callout(&self) -> bool {
        matches!(
            self.mapping,
            BodyMapping::CalloutQuote | BodyMapping::Quarto { .. }
        )
    }

    /// The position in the parent of a position in the body.
    pub(super) fn position(&self, body_position: Point, snapshot: &MultiBufferSnapshot) -> Point {
        let start_row = self.range.start.to_point(snapshot).row;
        let end_row = self.range.end.to_point(snapshot).row;
        let quoted_position = |first_row_offset: u32, indent_columns: u32| {
            let row = (start_row + first_row_offset + body_position.row).min(end_row);
            let line_len = snapshot.line_len(MultiBufferRow(row));
            let line: String = snapshot
                .text_for_range(Point::new(row, 0)..Point::new(row, line_len))
                .collect();
            let prefix = quote_line_prefix_len(&line, indent_columns) as u32;
            (row, prefix + body_position.column)
        };
        let (row, column) = match self.mapping {
            BodyMapping::Embed => (start_row, 0),
            BodyMapping::CalloutQuote => quoted_position(1, 0),
            BodyMapping::PlainQuote {
                first_row_offset,
                indent_columns,
            } => quoted_position(first_row_offset, indent_columns),
            BodyMapping::Quarto { first_row_offset } => {
                let first_row = (start_row + first_row_offset).min(end_row);
                let last_row = end_row.saturating_sub(1).max(first_row).min(end_row);
                let row = (first_row + body_position.row).min(last_row);
                (row, body_position.column)
            }
        };
        // The note may have been edited since the body was made from it.
        snapshot.clip_point(Point::new(row, column), language::Bias::Left)
    }

    /// The position in the body of a position in the parent, or `None` for one
    /// before the body. The other way round than [`Self::position`].
    pub(super) fn body_position(
        &self,
        position: Point,
        snapshot: &MultiBufferSnapshot,
    ) -> Option<Point> {
        let (first_row_offset, indent_columns) = match self.mapping {
            BodyMapping::Embed => return None,
            BodyMapping::CalloutQuote => (1, Some(0)),
            BodyMapping::PlainQuote {
                first_row_offset,
                indent_columns,
            } => (first_row_offset, Some(indent_columns)),
            BodyMapping::Quarto { first_row_offset } => (first_row_offset, None),
        };
        let start_row = self.range.start.to_point(snapshot).row;
        let row = position.row.checked_sub(start_row + first_row_offset)?;
        let prefix = indent_columns.map_or(0, |indent_columns| {
            let line_len = snapshot.line_len(MultiBufferRow(position.row));
            let line: String = snapshot
                .text_for_range(Point::new(position.row, 0)..Point::new(position.row, line_len))
                .collect();
            quote_line_prefix_len(&line, indent_columns) as u32
        });
        Some(Point::new(row, position.column.saturating_sub(prefix)))
    }
}

impl CalloutBodyEditor {
    pub(super) fn render(&self, window: &mut Window, cx: &mut App) -> CalloutBodyElement {
        let (editor, muted, look) = {
            let state = self.body.state.lock();
            let look = if state.parent.reading {
                Look::Reading
            } else {
                Look::Writing
            };
            (state.editor.clone(), state.parent.muted_text(), look)
        };
        let editor = editor.unwrap_or_else(|| {
            let (source, parent) = {
                let state = self.body.state.lock();
                (state.source.clone(), state.parent.clone())
            };
            let outer_editor = parent.editor.clone();
            let editor = self.create_editor(source, parent, window, cx);
            self.body.state.lock().editor = Some(editor.clone());
            if reading::is_read(&outer_editor, cx) {
                cx.defer(move |cx| {
                    outer_editor.update(cx, reading::mark_matches).ok();
                });
            }
            editor
        });
        let outer_editor = self.body.state.lock().parent.editor.clone();
        heights::follow_note(&editor, &outer_editor, cx);
        {
            let mut cache = self.cache.lock();
            if cache.drawn.is_empty() && cache.measured.is_empty() {
                // A frame may measure the same block repeatedly. Evict only
                // after the full set of visible bodies is known.
                let cache = self.cache.clone();
                window.defer(cx, move |window, cx| cache.lock().finish_frame(window, cx));
            }
            let is_only_measured = outer_editor
                .upgrade()
                .is_some_and(|outer| outer.read(cx).is_measuring_ahead());
            let body = Arc::downgrade(&self.body);
            if is_only_measured {
                cache.measured.push(body);
            } else {
                cache.drawn.insert(editor.entity_id(), body);
            }
        }
        let text_style = TextStyleRefinement {
            color: muted.then(|| cx.theme().colors().text_muted),
            ..look.text_style(cx)
        };
        let column = column::of_body(&outer_editor, cx);
        editor.update(cx, |editor, cx| {
            editor.set_text_style_refinement(text_style);
            editor.set_page_column(column, cx);
        });
        CalloutBodyElement {
            child: editor.clone().into_any_element(),
            editor,
            outer: outer_editor.entity_id(),
            places: self.places.clone(),
        }
    }

    fn create_editor(
        &self,
        source: SharedString,
        parent: CalloutParent,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Editor> {
        let buffer = cx.new(|cx| {
            let mut buffer = Buffer::local(source.to_string(), cx);
            if let Some(language_registry) = self.language_registry.clone() {
                buffer.set_language_registry(language_registry);
            }
            buffer.set_sync_parse_timeout(frame_wait::for_a_box(cx));
            buffer.set_language(self.language.clone(), cx);
            buffer.set_capability(Capability::ReadOnly, cx);
            buffer
        });
        let multibuffer = cx.new(|cx| MultiBuffer::singleton(buffer, cx));
        let editor = cx.new(|cx| {
            let mut editor = Editor::new(
                EditorMode::AutoHeight {
                    min_lines: 1,
                    max_lines: None,
                },
                multibuffer,
                self.project.clone(),
                window,
                cx,
            );
            editor.set_read_only(true);
            editor.set_show_gutter(false, cx);
            if parent.is_callout() {
                // The default inset would put the body to the right of its
                // title and of the paragraphs around the callout.
                editor.set_offset_content(false, cx);
            }
            editor.set_use_modal_editing(false);
            editor.set_soft_wrap_mode(SoftWrap::EditorWidth, cx);
            editor.disable_mouse_wheel_zoom();
            editor.disable_scrollbars_and_minimap(window, cx);
            attach_live_preview(&mut editor, Some(parent), window, cx);
            if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                addon.image_cache = self.image_cache.clone();
                addon.drawing_cache = self.drawing_cache.clone();
                addon.pdf_pages = self.pdf_pages.clone();
                addon.diagrams = self.diagrams.clone();
                addon.places = self.places.clone();
            }
            editor
        });
        // A click, or a widget's button, that would reveal source here moves
        // this editor's cursor. The source is the parent's to reveal, so the
        // cursor goes to the same spot there, and from there on outwards when
        // the parent is a callout's body too.
        window
            .subscribe(&editor, cx, |body, event, window, cx| {
                // A right click, and the menu it opens, give this editor the
                // keys, which would be typed into nothing.
                if matches!(event, EditorEvent::Focused) && !reading::is_reading(body.read(cx)) {
                    note_editor(&body.downgrade(), cx)
                        .update(cx, |note, cx| refocus_main_editor(note, window, cx))
                        .log_err();
                    return;
                }
                if !matches!(event, EditorEvent::SelectionsChanged { .. }) {
                    return;
                }
                if reading::is_reading(body.read(cx)) {
                    return reading::body_selected(&body, window, cx);
                }
                let body_editor = body.clone();
                let mouse = window.mouse_position();
                let is_press = body.update(cx, |body, cx| body.is_first_press_at(mouse, cx));
                let body = body.read(cx);
                let has_pending_selection = body.has_pending_selection();
                let Some(parent) = body
                    .addon::<LivePreviewAddon>()
                    .and_then(|addon| addon.callout.clone())
                else {
                    return;
                };
                let snapshot = body.buffer().read(cx).snapshot(cx);
                let head = body.selections.newest_anchor().head().to_point(&snapshot);
                parent
                    .editor
                    .update(cx, |editor, cx| {
                        let snapshot = editor.buffer().read(cx).snapshot(cx);
                        let position = parent.position(head, &snapshot);
                        editor.change_selections(clicked_in_sight(), window, cx, |selections| {
                            selections.select_ranges([position..position]);
                        });
                        // SUZURI: The parent never hears of a press that the body took, so a
                        // second one is about this place and not the text under the mouse by then.
                        if is_press {
                            let place = snapshot.anchor_after(position);
                            editor.remember_first_press(mouse, place, cx);
                        }
                        let focus_handle = editor.focus_handle(cx);
                        window.focus(&focus_handle, cx);
                    })
                    .log_err();
                // The source takes the place of this editor, which then never hears that the
                // button came up. It would end the press at the next click anywhere, once it is
                // drawn again, and bring the cursor back here. This runs again for the change, when
                // no press is left to end.
                if has_pending_selection {
                    body_editor.update(cx, |body, cx| body.end_unheard_press(window, cx));
                }
            })
            .detach();
        editor.update(cx, |editor, cx| recompute(editor, cx));
        editor
    }
}

/// Draws a callout's body, and has the note laid out again when drawing it
/// changed its height. The body's own widgets are measured while it is
/// prepainted, by which time the block around it has been given the height they
/// were estimated to need.
pub(super) struct CalloutBodyElement {
    editor: Entity<Editor>,
    child: AnyElement,
    /// The editor that the callout or the quote is in.
    outer: EntityId,
    places: Arc<parking_lot::Mutex<page::Places>>,
}

/// In rows, far less than a pixel. Heights go to the editor and back in pixels.
const ROUNDING: f64 = 0.01;

impl CalloutBodyElement {
    /// In rows, of which some are higher than others.
    fn height(&self, cx: &mut App) -> f64 {
        self.editor.update(cx, |editor, cx| {
            let map = editor.display_snapshot(cx);
            map.visual_y_for_row(f64::from(map.max_point().row().0) + 1.)
        })
    }
}

impl gpui::Element for CalloutBodyElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: gpui::Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        page::record_body(&self.places, self.outer, &self.editor);
        let measured = self.height(cx);
        self.child.prepaint(window, cx);
        let grown = self.height(cx) - measured;
        if grown.abs() > ROUNDING {
            let body = self.editor.downgrade();
            if let Some(parent) = callout_parent(&body, cx) {
                heights::body_has_grown(&parent.editor, parent.range.start, grown, cx);
            }
            note_editor(&body, cx)
                .update(cx, |note, _| note.height_changed_in_layout())
                .log_err();
        }
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: gpui::Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

pub(super) fn editor_source_note(editor: &WeakEntity<Editor>, cx: &App) -> Option<PathBuf> {
    callout_parent(editor, cx)?.source_note
}

pub(super) fn set_callout_parent(
    body: &mut Editor,
    parent: CalloutParent,
    cx: &mut Context<Editor>,
) {
    let Some(addon) = body.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    let draws_differently = addon.callout.as_ref().is_none_or(|current| {
        current.base_directory != parent.base_directory
            || current.definitions != parent.definitions
            || current.quarto != parent.quarto
            || current.note_text != parent.note_text
            || current.muted_text() != parent.muted_text()
            || current.reading != parent.reading
    });
    addon.callout = Some(parent);
    if draws_differently {
        recompute(body, cx);
    }
}

pub(super) fn callout_parent(editor: &WeakEntity<Editor>, cx: &App) -> Option<CalloutParent> {
    editor
        .upgrade()?
        .read(cx)
        .addon::<LivePreviewAddon>()?
        .callout
        .clone()
}

/// The editor of the note itself, for an editor that may draw one of its
/// callouts. Only the note's editor belongs to a workspace.
pub(super) fn note_editor(editor: &WeakEntity<Editor>, cx: &App) -> WeakEntity<Editor> {
    let mut editor = editor.clone();
    while let Some(parent) = callout_parent(&editor, cx) {
        editor = parent.editor;
    }
    editor
}

/// The note's editor and the range in it, for a range in an editor that may
/// draw one of its callouts.
pub(super) fn range_in_note(
    editor: &WeakEntity<Editor>,
    range: Range<Anchor>,
    cx: &App,
) -> (WeakEntity<Editor>, Range<Anchor>) {
    let mut location = (editor.clone(), range);
    while let Some(outer) = range_in_callout_parent(&location.0, &location.1, cx) {
        location = outer;
    }
    location
}

/// Where `range` of a callout's body is in the editor the callout is in, or
/// `None` when `editor` does not draw a callout's body.
pub(super) fn range_in_callout_parent(
    editor: &WeakEntity<Editor>,
    range: &Range<Anchor>,
    cx: &App,
) -> Option<(WeakEntity<Editor>, Range<Anchor>)> {
    let parent = callout_parent(editor, cx)?;
    let body_snapshot = editor.upgrade()?.read(cx).buffer().read(cx).snapshot(cx);
    let parent_snapshot = parent
        .editor
        .upgrade()?
        .read(cx)
        .buffer()
        .read(cx)
        .snapshot(cx);
    let start = parent.position(range.start.to_point(&body_snapshot), &parent_snapshot);
    let end = parent.position(range.end.to_point(&body_snapshot), &parent_snapshot);
    let range = parent_snapshot.anchor_before(start)..parent_snapshot.anchor_after(end);
    Some((parent.editor, range))
}

/// Flips a callout between expanded and collapsed, recording the choice on
/// the addon so it survives the redraw and overrides the `+`/`-` the syntax
/// asked for.
pub(super) fn toggle_callout(
    editor: &WeakEntity<Editor>,
    range: &Range<Anchor>,
    collapsed: bool,
    cx: &mut App,
) {
    note_editor(editor, cx)
        .update(cx, |editor, cx| leave_formula_cursor(editor, cx))
        .log_err();
    editor
        .update(cx, |editor, cx| {
            if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                // The title the reader clicked stays under the pointer.
                addon.uncovered_piece = None;
            }
            set_callout_collapsed(editor, range, !collapsed, cx);
        })
        .log_err();
}

fn set_callout_collapsed(
    editor: &mut Editor,
    range: &Range<Anchor>,
    collapsed: bool,
    cx: &mut Context<Editor>,
) {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let start = range.start.to_offset(&snapshot);
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon
            .callout_collapse
            .retain(|(existing, _)| existing.start.to_offset(&snapshot) != start);
        addon.callout_collapse.push((range.clone(), collapsed));
    }
    recompute(editor, cx);
}

/// What the folded callouts of a note keep from view now, in bytes of the note: all of them but
/// their titles. Those inside quotes and other callouts are among them.
pub fn folded_on_page(editor: &Editor, cx: &App) -> Vec<Range<usize>> {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    folded_rows(editor, cx)
        .into_iter()
        .map(|rows| {
            let last = rows.end - 1;
            let end = Point::new(last, snapshot.line_len(MultiBufferRow(last)));
            Point::new(rows.start, 0).to_offset(&snapshot).0..end.to_offset(&snapshot).0
        })
        .collect()
}

fn folded_rows(editor: &Editor, cx: &App) -> Vec<Range<u32>> {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return Vec::new();
    };
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let mut folded = Vec::new();
    let boxes = addon.applied_blocks.iter().filter(|block| {
        let is_box = matches!(
            block.kind,
            BlockRenderKind::Callout { .. } | BlockRenderKind::Quote
        );
        is_box && !block.below
    });
    for block in boxes {
        let start = block.range.start.to_point(&snapshot).row;
        let end = block.range.end.to_point(&snapshot);
        if block.collapsed {
            folded.push(start + 1..end.row + 1);
            continue;
        }
        let body = addon.callout_bodies.iter().find_map(|body| {
            let state = body.state.lock();
            (state.parent.range.start.to_point(&snapshot).row == start)
                .then(|| (state.parent.clone(), state.editor.clone()))
        });
        let is_read = |body: &Entity<Editor>| {
            let addon = body.read(cx).addon::<LivePreviewAddon>();
            addon.is_some_and(|addon| addon.markers.is_some())
        };
        if let Some((parent, Some(body))) = body
            && is_read(&body)
        {
            let row = |row| parent.position(Point::new(row, 0), &snapshot).row;
            let inside = folded_rows(body.read(cx), cx).into_iter();
            folded.extend(inside.map(|rows| row(rows.start)..row(rows.end - 1) + 1));
        } else {
            // Nobody has opened or closed anything in a body that has not been drawn.
            let source = snapshot
                .text_for_range(Point::new(start, 0)..end)
                .collect::<String>();
            let inside = folded_by_mark(&source, 2).into_iter();
            folded.extend(inside.map(|rows| start + rows.start..start + rows.end));
        }
    }
    folded.retain(|rows| !rows.is_empty());
    folded
}

/// Unfolds the callouts around `row`, and those inside them, down to the one
/// that draws it. With `keeps_answers`, stops at one that would show what
/// follows the row in it.
pub(super) fn unfold_callouts_around(
    editor: &mut Editor,
    row: u32,
    keeps_answers: bool,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return;
    };
    let holds_row = |range: &Range<Anchor>| {
        (range.start.to_point(&snapshot).row..=range.end.to_point(&snapshot).row).contains(&row)
    };
    let Some(block) = addon
        .applied_blocks
        .iter()
        .find(|block| !block.below && holds_row(&block.range))
    else {
        return;
    };
    let range = block.range.clone();
    if block.collapsed {
        let last_row = range.end.to_point(&snapshot).row;
        let has_text = |row| {
            let end = Point::new(row, snapshot.line_len(MultiBufferRow(row)));
            snapshot
                .text_for_range(Point::new(row, 0)..end)
                .flat_map(str::chars)
                .any(|character| !matches!(character, '>' | ':' | ' ' | '\t'))
        };
        if keeps_answers && (row + 1..=last_row).any(has_text) {
            return;
        }
        set_callout_collapsed(editor, &range, false, cx);
    }
    if unfold_callouts_in_body(editor, &range, row, keeps_answers, window, cx) {
        return;
    }
    // The callout can still be open as source, until a sheet is laid. Its body
    // is made when it is drawn, and callbacks for a frame run before that frame
    // is.
    cx.on_next_frame(window, move |_, window, cx| {
        cx.on_next_frame(window, move |editor, window, cx| {
            unfold_callouts_in_body(editor, &range, row, keeps_answers, window, cx);
        });
    });
}

/// False while no body of a widget at `range` has been drawn.
fn unfold_callouts_in_body(
    editor: &mut Editor,
    range: &Range<Anchor>,
    row: u32,
    keeps_answers: bool,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let start = range.start.to_offset(&snapshot);
    let body = editor
        .addon::<LivePreviewAddon>()
        .into_iter()
        .flat_map(|addon| &addon.callout_bodies)
        .find_map(|body| {
            let state = body.state.lock();
            (state.parent.range.start.to_offset(&snapshot) == start)
                .then(|| (state.parent.clone(), state.editor.clone()))
        });
    let Some((parent, Some(body))) = body else {
        return false;
    };
    let first_row = parent.position(Point::zero(), &snapshot).row;
    if parent.edits_parent()
        && let Some(row) = row.checked_sub(first_row)
    {
        body.update(cx, |body, cx| {
            unfold_callouts_around(body, row, keeps_answers, window, cx)
        });
    }
    true
}
