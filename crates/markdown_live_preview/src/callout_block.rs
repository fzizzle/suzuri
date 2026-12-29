//! A callout or quote as it is drawn, with a body that is an editor of its own.

use crate::{
    LivePreviewAddon, PageClick as _, attach_live_preview,
    callout_text::{CalloutKind, callout_bodies, parse_callout_header, quote_line_prefix_len},
    callout_title::{self, CalloutTitle},
    clicked_in_sight, column, frame_wait, frames_page, is_enabled, leave_formula_cursor,
    markers::BlockRenderKind,
    note_style::{MarkdownLivePreviewSettings, block_quote_border_color},
    page, pdf_page,
    reading::{self, page::Look},
    recompute,
    title_press::DrawnTitle,
};
use collections::HashMap;
use editor::{Editor, EditorEvent, EditorMode, display_map::RenderBlock};
use gpui::{
    App, AppContext as _, Context, ElementId, Entity, Focusable as _, IntoElement,
    RetainAllImageCache, SharedString, TextStyleRefinement, WeakEntity, Window, rems,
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
    measured: HashMap<gpui::EntityId, Measurement>,
    scheduled: bool,
    recent: std::collections::VecDeque<(gpui::EntityId, std::sync::Weak<CalloutBody>)>,
}

struct Measurement {
    body: std::sync::Weak<CalloutBody>,
    needed: bool,
    at_target: bool,
}

impl CalloutBodyCache {
    /// Keep the measured row map while a hold still points into this box.
    /// If it were evicted we would create an editor on every frame.
    pub(super) fn at_target(&mut self, id: gpui::EntityId) {
        if let Some(measured) = self.measured.get_mut(&id) {
            measured.at_target = true;
        }
    }

    /// A jump can leave all the boxes behind, so the last measured bodies
    /// need a sweep even when there is no new body to draw.
    pub(super) fn after_frame(
        cache: &Arc<parking_lot::Mutex<Self>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if !std::mem::replace(&mut cache.lock().scheduled, true) {
            let cache = cache.clone();
            window.defer(cx, move |window, cx| cache.lock().finish_frame(window, cx));
        }
    }

    fn finish_frame(&mut self, window: &Window, cx: &App) {
        self.scheduled = false;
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
        self.measured.retain(|id, measurement| {
            let needed = std::mem::take(&mut measurement.needed);
            if self.recent.iter().any(|(recent, _)| recent == id) {
                return false;
            }
            let Some(body) = measurement.body.upgrade() else {
                return false;
            };
            let mut state = body.state.lock();
            let Some(editor) = state
                .editor
                .as_ref()
                .filter(|editor| editor.entity_id() == *id)
            else {
                return false;
            };
            let addon = editor.read(cx).addon::<LivePreviewAddon>();
            // Live sizes (for example a picture in a table) are measured on
            // every visit. Keep that editor only while it is being visited.
            let is_live = addon.is_some_and(|addon| addon.heights.has_live_inputs);
            if std::mem::take(&mut measurement.at_target) || needed && is_live {
                return true;
            }
            if !Self::has_reader_state(editor, window, cx)
                && (is_live || crate::heights::is_settled(editor.read(cx), cx))
            {
                state.editor = None;
            }
            false
        });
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
        let width = column::prose_width(block_cx);
        // The title row is the only stateful element in the block, so the
        // block's own id is enough to keep it distinct from every other
        // callout on screen.
        let title_id = block_cx.block_id;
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
        let editor_body = body.as_ref().map(|body| {
            let side = if side_line {
                SIDE_LINE_WIDTH + SIDE_LINE_GAP
            } else {
                Pixels::ZERO
            };
            let width = column::body_width(width, &[gutter_width, side], block_cx.window);
            body.render(width, block_cx.window, block_cx.app)
        });
        let toggle_editor = editor.clone();
        let toggle_range = range.clone();

        column::with_even_room()
            .relative()
            .child(drawn_title.kept_by(&editor, block_cx.block_id))
            .pl(gutter_width)
            .w(width)
            .cursor(reading::widget_cursor(&editor, block_cx.app))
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
                                this.on_page_click(move |_, window, cx| {
                                    toggle_callout(
                                        &toggle_editor,
                                        &toggle_range,
                                        collapsed,
                                        window,
                                        cx,
                                    );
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

fn quote_insets(window: &Window, cx: &App) -> (Pixels, Pixels) {
    let settings = MarkdownLivePreviewSettings::get_global(cx);
    (
        settings.block_quote_border_width.map_or(px(4.), px),
        settings
            .block_quote_gap
            .map_or_else(|| window.rem_size(), px),
    )
}

/// How far a plain quote pushes its text in from the left edge in a columned page.
/// (`EditorMargins::for_width` sets `gutter.margin = 0` when a `PageColumn` is active.)
pub fn quote_inset(window: &Window, cx: &App) -> Pixels {
    let (border, gap) = quote_insets(window, cx);
    border + gap
}

pub(super) fn render_quote_block(
    body: Option<CalloutBodyEditor>,
    editor: WeakEntity<Editor>,
    indent_columns: u32,
) -> RenderBlock {
    Arc::new(move |block_cx| {
        let (border, gap) = quote_insets(block_cx.window, block_cx.app);
        let border_color = block_quote_border_color(block_cx.app);
        let gutter_width =
            block_cx.margins.gutter.full_width() + block_cx.em_width * indent_columns as f32;
        let max_width = crate::column::prose_width(block_cx);
        let body_element = body.as_ref().map(|body| {
            let width =
                column::body_width(max_width, &[gutter_width, border, gap], block_cx.window);
            body.render(width, block_cx.window, block_cx.app)
        });

        column::with_even_room()
            .debug_selector(|| "mdlp-prose-block".into())
            .pl(gutter_width)
            .w(max_width)
            .cursor(reading::widget_cursor(&editor, block_cx.app))
            .child(
                v_flex()
                    .debug_selector(|| "markdown-quote".into())
                    .border_l(border)
                    .pl(gap)
                    .border_color(border_color)
                    .map(|quote| match body_element {
                        Some(element) => quote.child(element),
                        None => quote.h(block_cx.line_height),
                    }),
            )
            .into_any_element()
    })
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
    pub(super) fn render(
        &self,
        width: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) -> CalloutBodyElement {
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
        {
            CalloutBodyCache::after_frame(&self.cache, window, cx);
            let mut cache = self.cache.lock();
            let is_only_measured = outer_editor
                .upgrade()
                .is_some_and(|outer| outer.read(cx).is_measuring_ahead());
            let body = Arc::downgrade(&self.body);
            if is_only_measured {
                cache.measured.insert(
                    editor.entity_id(),
                    Measurement {
                        body,
                        needed: true,
                        at_target: false,
                    },
                );
            } else {
                cache.drawn.insert(editor.entity_id(), body);
            }
        }
        let text_style = TextStyleRefinement {
            color: muted.then(|| cx.theme().colors().text_muted),
            ..look.text_style(cx)
        };
        let column = column::of_body(&outer_editor, cx);
        // A plain quote is no box, and hands on what it hears.
        let is_box = self.body.state.lock().parent.is_callout();
        let excerpt = outer_editor
            .upgrade()
            .and_then(|outer| outer.read(cx).addon::<LivePreviewAddon>()?.excerpt)
            .map(|excerpt| if is_box { excerpt.within() } else { excerpt });
        editor.update(cx, |editor, cx| {
            if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                addon.excerpt = excerpt;
            }
            editor.set_text_style_refinement(text_style);
            editor.set_page_column(column, cx);
        });
        CalloutBodyElement {
            width,
            child: editor.clone().into_any_element(),
            editor,
            outer: outer_editor,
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
        let editor = body_editor(
            source,
            self.language.clone(),
            self.language_registry.clone(),
            self.project.clone(),
            Some(parent),
            window,
            cx,
        );
        editor.update(cx, |editor, _| {
            if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                addon.image_cache = self.image_cache.clone();
                addon.drawing_cache = self.drawing_cache.clone();
                addon.pdf_pages = self.pdf_pages.clone();
                addon.diagrams = self.diagrams.clone();
                addon.places = self.places.clone();
            }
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
        editor.update(cx, recompute);
        editor
    }
}

/// A break in a box keeps its ground and leaves the title with the first stretch.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Excerpt {
    pub lit: bool,
    /// How many boxes, counted from the outer one, began before the stretch.
    pub open_top: usize,
    /// How many go on after it.
    pub open_bottom: usize,
}

impl Excerpt {
    pub const DIMMED: f32 = 0.42;

    pub fn opacity(self) -> f32 {
        if self.lit { 1. } else { Self::DIMMED }
    }

    /// What it says of the boxes inside of a box.
    fn within(self) -> Self {
        Self {
            open_top: self.open_top.saturating_sub(1),
            open_bottom: self.open_bottom.saturating_sub(1),
            ..self
        }
    }
}

/// A stretch of a page with its own layout, independent of the window's reading mode.
pub struct PageExcerpt {
    pub(crate) editor: Entity<Editor>,
    measured: Arc<parking_lot::Mutex<Option<gpui::Size<Pixels>>>>,
}

impl PageExcerpt {
    /// Call during layout of the preceding page, before the excerpt comes into view.
    pub fn prepare(
        note: &Entity<Editor>,
        path: &std::path::Path,
        source: SharedString,
        excerpt: Excerpt,
        width: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Self> {
        let buffer = note.read(cx).buffer().read(cx).as_singleton()?;
        let language = buffer.read(cx).language().cloned()?;
        let registry = buffer.read(cx).language_registry();
        let editor = body_editor(source, Some(language), registry, None, None, window, cx);
        editor.update(cx, |editor, cx| {
            editor.addon_mut::<LivePreviewAddon>()?.excerpt = Some(excerpt);
            crate::show_version_of(editor, path.to_owned(), cx);
            Some(())
        })?;
        let size = Arc::new(parking_lot::Mutex::new(None));
        let known = size.clone();
        cx.observe(&editor, move |_, _| *known.lock() = None)
            .detach();
        let body = Self {
            editor,
            measured: size,
        };
        body.height(width, window, cx);
        Some(body)
    }

    /// Keep a settled measurement through the slide. A rewrap or a picture arriving
    /// invalidates it through the editor, including the limits of the book's scroll.
    pub fn height(&self, width: Pixels, window: &mut Window, cx: &mut App) -> Pixels {
        if let Some(size) = *self.measured.lock()
            && size.width == width
        {
            return size.height;
        }
        editor::BlockSpace::prepare_body(&self.editor, width, window, cx);
        let available = gpui::size(width.into(), gpui::AvailableSpace::MinContent);
        let size = div()
            .w(width)
            .child(self.editor.clone())
            .into_any_element()
            .layout_as_root(available, window, cx);
        if crate::heights::is_settled(self.editor.read(cx), cx) {
            *self.measured.lock() = Some(size);
        }
        size.height
    }

    pub fn draw(&self, width: Pixels, window: &mut Window, cx: &mut App) -> Div {
        page::finish_frame(&self.editor, cx);
        self.height(width, window, cx);
        div()
            .relative()
            .w(width)
            .child(self.editor.clone())
            .child(div().absolute().inset_0().occlude())
    }
}

fn body_editor(
    source: SharedString,
    language: Option<Arc<Language>>,
    registry: Option<Arc<LanguageRegistry>>,
    project: Option<Entity<Project>>,
    parent: Option<CalloutParent>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<Editor> {
    let buffer = cx.new(|cx| {
        let mut buffer = Buffer::local(source.to_string(), cx);
        if let Some(language_registry) = registry {
            buffer.set_language_registry(language_registry);
        }
        buffer.set_sync_parse_timeout(frame_wait::for_a_box(cx));
        buffer.set_language(language, cx);
        buffer.set_capability(Capability::ReadOnly, cx);
        buffer
    });
    let multibuffer = cx.new(|cx| MultiBuffer::singleton(buffer, cx));
    cx.new(|cx| {
        let mut editor = Editor::new(
            EditorMode::AutoHeight {
                min_lines: 1,
                max_lines: None,
            },
            multibuffer,
            project,
            window,
            cx,
        );
        editor.set_read_only(true);
        editor.set_show_gutter(false, cx);
        if parent.as_ref().is_none_or(CalloutParent::is_callout) {
            // The default inset would put the body to the right of its
            // title and of the paragraphs around the callout.
            editor.set_offset_content(false, cx);
        }
        editor.set_use_modal_editing(false);
        editor.set_soft_wrap_mode(SoftWrap::EditorWidth, cx);
        editor.disable_mouse_wheel_zoom();
        editor.disable_scrollbars_and_minimap(window, cx);
        attach_live_preview(&mut editor, parent, window, cx);
        editor
    })
}

/// Prepare the body before its child reports a height to the surrounding block.
/// Prepaint only records the body that was actually drawn.
pub(super) struct CalloutBodyElement {
    width: Pixels,
    editor: Entity<Editor>,
    child: AnyElement,
    /// The editor that the callout or the quote is in.
    outer: WeakEntity<Editor>,
    places: Arc<parking_lot::Mutex<page::Places>>,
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
        editor::BlockSpace::prepare_body(&self.editor, self.width, window, cx);
        // Whole rows in writing share their spare pixels above and below
        // the box. Complete a temporary opening to a whole row at the foot,
        // so that it cannot change the space above any of the text.
        if !reading::is_reading(self.editor.read(cx))
            && let Some((_, height)) = self.editor.read(cx).opening(cx)
        {
            let line = self.editor.update(cx, |body, cx| {
                body.style(cx).text.line_height_in_pixels(window.rem_size())
            });
            self.child = div()
                .pb(line * (height / line).ceil() - height)
                .child(self.editor.clone())
                .into_any_element();
        }
        let layout = self.child.request_layout(window, cx);
        if let Some(outer) = self.outer.upgrade()
            && outer.read(cx).is_measuring_ahead()
        {
            outer.update(cx, |outer, _| {
                outer.measuring_body(self.editor.downgrade(), layout)
            });
        }
        (layout, ())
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
        page::record_body(&self.places, self.outer.entity_id(), &self.editor);
        self.child.prepaint(window, cx);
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

/// How many quotes, callouts and embeds surround this editor.
pub(super) fn box_depth(editor: &Editor, cx: &App) -> usize {
    let mut depth = 0;
    let mut next = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.callout.as_ref())
        .map(|parent| parent.editor.clone());
    while let Some(parent) = next.and_then(|weak| weak.upgrade()) {
        depth += 1;
        next = parent
            .read(cx)
            .addon::<LivePreviewAddon>()
            .and_then(|addon| addon.callout.as_ref())
            .map(|parent| parent.editor.clone());
    }
    depth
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
    window: &Window,
    cx: &mut App,
) {
    let (parent, title) = range_in_note(editor, range.start..range.start, cx);
    let nested = editor.entity_id() != parent.entity_id();
    parent
        .update(cx, |note, cx| {
            note.release_page();
            // The scroll anchor counts rows of the whole box. A change to
            // the part below the title must not change its place in them.
            if nested {
                note.remember_body_line(
                    title.start,
                    (editor.entity_id(), range.start),
                    None,
                    window,
                    cx,
                );
            }
            leave_formula_cursor(note, cx);
        })
        .log_err();
    editor
        .update(cx, |editor, cx| {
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
        // It goes along with what is written right above it.
        let range = snapshot.anchor_after(start)..range.end;
        addon.callout_collapse.push((range, collapsed));
    }
    recompute(editor, cx);
}

/// What the folded callouts of a note keep from view now, in bytes of the note: all their rows but
/// that of the title. Those inside quotes and other callouts are among them. None as long as nothing
/// of its page is drawn.
pub fn folded_on_page(editor: &Editor, cx: &App) -> Option<Vec<Range<usize>>> {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let start_of = |row| {
        let start = snapshot.clip_point(Point::new(row, 0), language::Bias::Left);
        start.to_offset(&snapshot).0
    };
    let rows = folded_rows(editor, cx)?.into_iter();
    let bytes = rows.map(|rows| start_of(rows.start)..start_of(rows.end));
    Some(bytes.collect())
}

fn folded_rows(editor: &Editor, cx: &App) -> Option<Vec<Range<u32>>> {
    let addon = editor.addon::<LivePreviewAddon>()?;
    if addon.markers.is_none() {
        // The source shows all of it.
        return (!is_enabled(addon, cx)).then(Vec::new);
    }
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
        let inside = body.and_then(|(parent, body)| {
            let rows = folded_rows(body?.read(cx), cx)?;
            Some((parent, rows))
        });
        if let Some((parent, inside)) = inside {
            let row = |row| parent.position(Point::new(row, 0), &snapshot).row;
            let inside = inside.into_iter();
            folded.extend(inside.map(|rows| row(rows.start)..row(rows.end - 1) + 1));
        } else {
            // Nobody has opened or closed anything in a body that has not been drawn.
            let source = snapshot
                .text_for_range(Point::new(start, 0)..end)
                .collect::<String>();
            let row = |at: usize| start + source[..at].lines().count() as u32;
            // The first is its own then, which the reader has opened.
            let begins_folded = matches!(parse_callout_header(&source), Some((.., Some(true))));
            let bodies = callout_bodies(&source).folded.into_iter();
            let inside = bodies.skip(usize::from(begins_folded));
            folded.extend(inside.map(|body| row(body.start)..row(body.end)));
        }
    }
    folded.retain(|rows| !rows.is_empty());
    Some(folded)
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
