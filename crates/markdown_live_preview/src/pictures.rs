//! Pictures: finding, drawing, sizing and moving them.

use crate::{
    LivePreviewAddon,
    callout_block::refocus_main_editor,
    cell_steps,
    column::{self, TextRoom},
    comments,
    field_source::{Asks, refusal},
    frames_page, note_files, note_menu,
    note_style::block_markdown_style,
    page,
    reading::{self, page::Look},
    svg_block,
};
use editor::{Editor, RowHighlightOptions, display_map::RenderBlock};
use gpui::{
    App, ClipboardItem, Context, Empty, Entity, Focusable as _, ImageSource, IntoElement,
    MouseButton, Resource, RetainAllImageCache, SharedString, SharedUri, WeakEntity, Window,
};
use markdown::{Markdown, MarkdownElement};
use multi_buffer::{Anchor, MultiBufferRow, ToOffset as _, ToPoint as _};
use pdf_viewer::lamp_pictures;
use project::Project;
use std::{borrow::Cow, ops::Range, path::Path, path::PathBuf, rc::Rc, sync::Arc};
use text::Point;
use ui::{ContextMenu, ContextMenuEntry, prelude::*};
use util::ResultExt as _;

/// Drag payload for the image resize handle; renders no preview.
struct ImageResizeDrag {
    owner: gpui::EntityId,
    range: Range<Anchor>,
    /// The middle of the image, from the left of its block.
    middle: gpui::Pixels,
}

/// Drag payload for moving an image to another line. Carries the marker range
/// of the image being moved, which is its whole line — `push_block_rows`
/// anchors block markers to full lines, and an image only becomes a block
/// widget when it is alone on its line.
struct ImageMoveDrag {
    owner: gpui::EntityId,
    range: Range<Anchor>,
}

/// Type tag scoping the row highlight that marks where a dragged image will
/// land, so clearing it cannot disturb any other row highlight.
pub(super) struct ImageDropTarget;

/// Shows that an image is selected, and is there unseen all the time.
pub(super) const IMAGE_BORDER: gpui::Pixels = gpui::px(2.);

pub(super) struct EmptyDragPreview;

impl gpui::Render for EmptyDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// The chip that trails the pointer while an image is being dragged,
/// Obsidian-style: a comfortable distance below-right of the mouse, with the
/// drop cursor and tinted line marking where the image will land.
///
/// gpui paints the drag element at `pointer - grab_offset` and ignores
/// margins on its root, so the chip is placed with an absolutely-positioned
/// child offset by `grab_offset` plus the trailing distance, which puts it at
/// a fixed offset from the live pointer.
struct ImageDragPreview {
    name: SharedString,
    grab_offset: gpui::Point<gpui::Pixels>,
}

impl gpui::Render for ImageDragPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        div().size_0().child(
            div()
                .absolute()
                .left(self.grab_offset.x + px(16.))
                // Vertically centered on the pointer: half the chip's height.
                .top(self.grab_offset.y - px(13.))
                .occlude()
                .child(
                    h_flex()
                        .gap_1p5()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .border_1()
                        .border_color(colors.border)
                        .bg(colors.elevated_surface_background)
                        .shadow_md()
                        .child(
                            Icon::new(IconName::Image)
                                .size(IconSize::Small)
                                .color(Color::Muted),
                        )
                        .child(Label::new(self.name.clone()).size(LabelSize::Small)),
                ),
        )
    }
}

/// Where Obsidian's `|width` suffix goes in the alt text of the first image,
/// or the one that is there.
pub(super) fn image_width_range(image_markdown: &str) -> Option<Range<usize>> {
    let alt_start = image_markdown.find("![")? + 2;
    let alt_end = alt_start + image_markdown.get(alt_start..)?.find(']')?;
    let width = frames_page::width_range(image_markdown.get(alt_start..alt_end)?);
    Some(alt_start + width.start..alt_start + width.end)
}

fn press_image(editor: &mut Editor, range: &Range<Anchor>, cx: &App) {
    let before = editor.selections.disjoint_anchors_arc();
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        let source = snapshot.text_for_range(range.clone()).collect();
        addon.image_press = Some((before, source, snapshot.edit_count()));
    }
}

/// Selects a picture that was pressed. The cursor goes after it on its line, or what is typed next
/// would go to where the cursor was before. A callout's body hands it on to the note.
fn select_image(
    editor: &mut Editor,
    range: Range<Anchor>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let is_body = editor
        .addon::<LivePreviewAddon>()
        .is_some_and(|addon| addon.callout.is_some());
    if is_body || refusal(editor, Asks::Control, cx).is_none() {
        refocus_main_editor(editor, window, cx);
        press_image(editor, &range, cx);
        let place = range.end;
        let effects = editor::SelectionEffects::no_scroll();
        editor.change_selections(effects, window, cx, |selections| {
            selections.select_ranges([place..place]);
        });
    }
    // Moving the cursor ends the selection of a picture.
    cx.defer_in(window, move |editor, _, cx| {
        if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
            addon.selected_image = Some(range);
        }
        cx.notify();
    });
}

/// The cursors in front of a picture and after it, on the side where the next letter goes. The
/// editor draws none on a line that the picture stands in place of.
fn picture_cursors(
    editor: &WeakEntity<Editor>,
    range: &Range<Anchor>,
    block_cx: &mut editor::display_map::BlockContext,
) -> Vec<gpui::Div> {
    let line_height = block_cx.line_height;
    let color = block_cx.app.theme().players().local().cursor;
    let Some(editor) = editor.upgrade() else {
        return Vec::new();
    };
    let is_shown = editor.update(block_cx.app, |editor, cx| {
        editor.show_local_cursors(block_cx.window, cx)
    });
    if !is_shown {
        return Vec::new();
    }
    let editor = editor.read(block_cx.app);
    let snapshot = editor.buffer().read(block_cx.app).snapshot(block_cx.app);
    let start = range.start.to_point(&snapshot);
    let end = range.end.to_point(&snapshot);
    let has_cursor = |is_there: &dyn Fn(text::Point) -> bool| {
        let selections = editor.selections.disjoint_anchors();
        selections.iter().any(|selection| {
            let head = selection.head().to_point(&snapshot);
            selection.tail().to_point(&snapshot) == head && is_there(head)
        })
    };
    let is_before = has_cursor(&|head| head.row == start.row && head <= start);
    let is_after = has_cursor(&|head| head.row == end.row && head >= end);
    let cursor = || {
        div()
            .debug_selector(|| "mdlp-picture-cursor".into())
            .absolute()
            .bottom_0()
            .w(IMAGE_BORDER)
            .h(line_height)
            .max_h_full()
            .bg(color)
    };
    // Just outside the frame that a picture has when it is selected.
    let outside = -IMAGE_BORDER * 2.;
    is_before
        .then(|| cursor().left(outside))
        .into_iter()
        .chain(is_after.then(|| cursor().right(outside)))
        .collect()
}

/// Read enough for the dimensions, not the pixels. A long header or a busy disk
/// must not keep the rest of the page waiting for this picture.
fn header_size(path: &Path, cx: &mut App) -> Option<gpui::Size<gpui::Pixels>> {
    use std::io::{Cursor, Read as _};

    crate::frame_wait::wait(cx, |left, cx| {
        if left.is_zero() {
            return None;
        }
        let path = path.to_owned();
        let renderer = cx.svg_renderer();
        let task = cx.background_executor().spawn(async move {
            if !path.metadata().ok()?.is_file() {
                return None;
            }
            // One JPEG metadata segment, or the opening tag of an SVG.
            let mut bytes = Vec::new();
            std::fs::File::open(&path)
                .ok()?
                .take(64 * 1024)
                .read_to_end(&mut bytes)
                .ok()?;
            let size = if is_svg_path(&path) {
                svg_block::header_size(&bytes, &renderer)?
            } else {
                use image::{ImageDecoder as _, metadata::Orientation};
                let mut decoder = image::ImageReader::new(Cursor::new(bytes))
                    .with_guessed_format()
                    .ok()?
                    .into_decoder()
                    .ok()?;
                let (w, h) = decoder.dimensions();
                // Do not lay out an unverified, possibly damaged header beyond
                // the maximum side used for drawings on the page.
                if w.max(h) > 8192 {
                    return None;
                }
                let (w, h) = match decoder.orientation().ok()? {
                    Orientation::Rotate90
                    | Orientation::Rotate270
                    | Orientation::Rotate90FlipH
                    | Orientation::Rotate270FlipH => (h, w),
                    _ => (w, h),
                };
                gpui::size(gpui::px(w as f32), gpui::px(h as f32))
            };
            (size.width > gpui::px(0.) && size.height > gpui::px(0.)).then_some(size)
        });
        cx.foreground_executor()
            .block_with_timeout(left, task)
            .ok()
            .flatten()
    })
}

/// An Obsidian-style image widget: click to select, showing a border, a
/// corner drag handle that resizes by rewriting `|width` into the source,
/// and a code button that reveals the raw markdown.
pub(super) fn render_image_block(
    markdown: Entity<Markdown>,
    editor: WeakEntity<Editor>,
    range: Range<Anchor>,
    file: Option<note_files::Lookup>,
    indent_columns: u32,
    display_width: Option<f32>,
    destination: Option<String>,
    alt: SharedString,
    // What the picture is, where that is not in a file.
    written: Option<suzuri_ink::WrittenDrawing>,
    can_be_moved: bool,
    // It stands in place of its line, and not under it.
    is_its_line: bool,
    image_cache: Entity<RetainAllImageCache>,
    drawing_cache: Entity<suzuri_ink::DrawingCache>,
) -> RenderBlock {
    let dimensions = Arc::new(std::sync::OnceLock::new());
    Arc::new(move |block_cx| {
        let look = Look::of_weak(&editor, block_cx.app);
        let mut style = block_markdown_style(look, block_cx.window, block_cx.app);
        // Suppress the paragraph's trailing margin so the selection border
        // hugs the image instead of leaving a gap beneath it.
        style.height_is_multiple_of_line_height = true;
        let start = range.start;
        let room = TextRoom::of(indent_columns, block_cx);
        let max_width = room.width;
        // Images render at their explicit width, or capped at two thirds of
        // the pane so screenshots do not dominate the note. A column is narrow
        // enough by itself.
        let widest = if column::current(&editor, block_cx.app).is_some() {
            max_width
        } else {
            max_width * 0.66
        };
        let accent = block_cx.app.theme().colors().text_accent;
        let surface = block_cx.app.theme().colors().elevated_surface_background;

        let preview = editor.upgrade().and_then(|editor| {
            let addon = editor.read(block_cx.app).addon::<LivePreviewAddon>()?;
            let (image, width) = addon.image_resize.as_ref()?;
            (image == &range && block_cx.app.has_active_drag()).then_some(*width as f32)
        });
        let content_width = preview
            .or(display_width)
            .map(|width| gpui::px(width).min(max_width))
            .map(gpui::Length::from);

        // In a callout's body, moving or resizing would edit a copy.
        let editable = !look.is_reading()
            && editor.upgrade().is_some_and(|editor| {
                refusal(editor.read(block_cx.app), Asks::Control, block_cx.app).is_none()
            });
        let selected = !look.is_reading()
            && editor
                .upgrade()
                .map(|editor_entity| {
                    let editor_ref = editor_entity.read(block_cx.app);
                    let snapshot = editor_ref
                        .buffer()
                        .read(block_cx.app)
                        .snapshot(block_cx.app);
                    editor_ref
                        .addon::<LivePreviewAddon>()
                        .and_then(|addon| addon.selected_image.as_ref())
                        .is_some_and(|selection| {
                            selection.start.to_offset(&snapshot) == range.start.to_offset(&snapshot)
                                && selection.end.to_offset(&snapshot)
                                    == range.end.to_offset(&snapshot)
                        })
                })
                .unwrap_or(false);

        let read_editor = editor.clone();
        let select_editor = editor.clone();
        let select_range = range.clone();
        let reveal_editor = editor.clone();
        let reveal_range = range.clone();
        let drag_editor = editor.clone();
        let drag_range = range.clone();
        let resizing = range.clone();
        let move_editor = editor.clone();
        let finish = {
            let editor = editor.clone();
            let image = range.clone();
            move |cx: &mut App| {
                editor
                    .update(cx, |editor, cx| finish_image_move(editor, &image, cx))
                    .log_err();
            }
        };
        let moving = editor.clone();
        let sizing = editor.clone();
        let moved = finish.clone();
        let resized = finish.clone();
        let move_drag_range = range.clone();
        let menu_editor = editor.clone();
        let menu_range = range.clone();
        let image_path = match &file {
            Some(note_files::Lookup::Found(path)) => Some(path.clone()),
            _ => None,
        };

        // A direct image element lets the selection border hug the image
        // exactly; a reference-style image whose label nothing defines falls
        // back to the markdown renderer.
        let resolved = match (&written, &image_path) {
            (Some(drawing), _) => Some(svg_block::drawing_source(drawing, &drawing_cache)),
            (None, Some(path)) => Some(cached_image_source(path, &image_cache, &drawing_cache)),
            (None, None) if file.is_some() => None,
            (None, None) => destination.as_deref().and_then(|destination| {
                resolve_image_source(destination, None, &image_cache, &drawing_cache)
            }),
        };
        let muted = block_cx.app.theme().colors().text_muted;
        let preview_name: SharedString = destination
            .as_deref()
            .and_then(|destination| {
                Path::new(destination)
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
            })
            .map(SharedString::from)
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| {
                if alt.is_empty() {
                    SharedString::from("image")
                } else {
                    alt.clone()
                }
            });
        let move_range = range.clone();
        let image_content: gpui::AnyElement = match (&destination, resolved, &file) {
            (Some(_), Some(source), _) => {
                let fallback_alt = if alt.is_empty() {
                    preview_name.clone()
                } else {
                    alt.clone()
                };
                let source = if crate::heights::is_measuring(&editor, block_cx.app)
                    && let ImageSource::Custom(load) = &source
                {
                    let owner = editor.clone();
                    let load = load.clone();
                    let replacing = image_path
                        .as_deref()
                        .is_some_and(|path| drawing_cache.read(block_cx.app).is_stale(path));
                    ImageSource::Custom(Arc::new(move |window, cx| {
                        use crate::heights::Status;
                        let loaded = load(window, cx);
                        let status = match &loaded {
                            _ if replacing => Status::Pending,
                            None => Status::Pending,
                            Some(Ok(_)) => Status::Ready,
                            Some(Err(_)) => Status::Failed,
                        };
                        crate::heights::resource(&owner, status, cx);
                        loaded
                    }))
                } else {
                    source
                };
                gpui::img(source)
                    .when_some(image_path.clone(), |image, path| {
                        let dimensions = dimensions.clone();
                        image.with_pending_size(move |cx| {
                            *dimensions.get_or_init(|| header_size(&path, cx))
                        })
                    })
                    .id(("mdlp-image", f32::from(max_width) as u64))
                    .paint_as(Rc::new(lamp_pictures::paint_figure))
                    // Not `max_w_full`: a share of its container makes a picture
                    // narrower and leaves its box as tall as the file, with the
                    // difference as empty room under it.
                    .max_w(if content_width.is_some() {
                        max_width
                    } else {
                        widest
                    })
                    .rounded_sm()
                    // The explicit width goes on the image itself, as an
                    // absolute length, and the bordered container shrink-wraps
                    // it. Sizing the container and giving the image `w_full()`
                    // instead hits a gpui quirk: a percentage-width image with
                    // auto height lays out at the file's natural height, not
                    // the aspect-scaled one, so a widget stretched past the
                    // file's natural width overflowed its container. Pinned by
                    // `test_an_absolute_width_image_keeps_its_aspect_ratio`.
                    .when_some(content_width, |this, width| this.w(width))
                    .with_fallback(move || {
                        div()
                            .text_color(muted)
                            .child(fallback_alt.clone())
                            .into_any_element()
                    })
                    .into_any_element()
            }
            (Some(destination), None, Some(file)) => {
                let is_missing = *file == note_files::Lookup::Missing;
                note_files::render_absent_image(destination, is_missing, muted)
            }
            (Some(_), None, None) => div()
                .text_color(muted)
                .child(alt.clone())
                .into_any_element(),
            (None, ..) => MarkdownElement::new(markdown.clone(), style).into_any_element(),
        };

        let mut content = div()
            // `on_drag` is a stateful-element API, and the id must be unique
            // per block: `Block::Custom` renders this closure with no id scope
            // of its own, so a shared static id here would make every image
            // block share one element-state entry — including the pending
            // mouse-down that arms a drag, letting a different image's
            // listener claim the gesture and drag the wrong image.
            .id(block_cx.block_id)
            // A no-op outside test builds.
            .debug_selector(|| {
                format!(
                    "MDLP-IMAGE-{}",
                    destination.as_deref().unwrap_or(alt.as_ref())
                )
            })
            .relative()
            .border(IMAGE_BORDER)
            // Around the image, which may be as wide as the text.
            .mx(-IMAGE_BORDER)
            .rounded_sm()
            .map(|this| {
                if selected {
                    this.border_color(accent)
                } else {
                    this.border_color(gpui::transparent_black())
                }
            })
            .when(content_width.is_none(), |this| {
                this.max_w(widest + IMAGE_BORDER * 2.)
            })
            .child(image_content)
            .when(editable && can_be_moved, |this| {
                this.on_drag(
                    ImageMoveDrag {
                        owner: editor.entity_id(),
                        range: move_range,
                    },
                    move |_, grab_offset, window, cx| {
                        crate::keys::drag(
                            ImageDragPreview {
                                name: preview_name.clone(),
                                grab_offset,
                            },
                            moving.clone(),
                            window,
                            cx,
                            moved.clone(),
                        )
                    },
                )
            })
            // Beside it a press is one beside text.
            .when(!look.is_reading(), |this| {
                this.cursor(reading::widget_cursor(&select_editor, block_cx.app))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        select_editor
                            .update(cx, |editor, cx| {
                                select_image(editor, select_range.clone(), window, cx)
                            })
                            .log_err();
                    })
            });

        if is_its_line {
            content = content.children(picture_cursors(&editor, &range, block_cx));
        }
        if selected {
            content = content
                .child(
                    // Reveal-source button, top right.
                    div().absolute().top_1().right_1().child(
                        IconButton::new("mdlp-show-source", IconName::Code)
                            .style(ButtonStyle::Filled)
                            .on_click(crate::let_go::on_a_click(move |_, window, cx| {
                                reveal_editor
                                    .update(cx, |editor, cx| {
                                        if let Some(addon) = editor.addon_mut::<LivePreviewAddon>()
                                        {
                                            addon.source_revealed = Some(reveal_range.clone());
                                        }
                                        let snapshot = editor.buffer().read(cx).snapshot(cx);
                                        let offset = start.to_offset(&snapshot);
                                        editor.change_selections(
                                            Default::default(),
                                            window,
                                            cx,
                                            |selections| {
                                                selections.select_ranges([offset..offset]);
                                            },
                                        );
                                    })
                                    .log_err();
                            })),
                    ),
                )
                .when(editable && written.is_none(), |this| {
                    this.child(
                        // Resize handle, bottom right.
                        div()
                            .id("mdlp-resize-handle")
                            .debug_selector(|| "mdlp-resize-handle".into())
                            .absolute()
                            .bottom_neg_1()
                            .right_neg_1()
                            .size_3()
                            .rounded_full()
                            .border_2()
                            .border_color(accent)
                            .bg(surface)
                            .cursor_col_resize()
                            .on_mouse_down(MouseButton::Left, {
                                let editor = sizing.clone();
                                let image = drag_range.clone();
                                move |_, _, cx| {
                                    cx.stop_propagation();
                                    editor
                                        .update(cx, |e, cx| press_image(e, &image, cx))
                                        .log_err();
                                }
                            })
                            .on_drag(
                                ImageResizeDrag {
                                    owner: editor.entity_id(),
                                    range: drag_range,
                                    middle: room.left + room.width / 2.,
                                },
                                move |_, _, window, cx| {
                                    crate::keys::drag(
                                        EmptyDragPreview,
                                        sizing.clone(),
                                        window,
                                        cx,
                                        resized.clone(),
                                    )
                                },
                            ),
                    )
                });
        }

        let content = content
            // The editor's own right-click menu acts on the markdown buffer,
            // so its "Reveal in Finder" would open the note's folder, not the
            // image's. Stopping propagation here keeps that menu from
            // deploying and replaces it with one that targets the image file.
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                menu_editor
                    .update(cx, |editor, cx| {
                        if note_menu::is_in_selection(editor, menu_range.start, cx) {
                            return;
                        }
                        cx.stop_propagation();
                        if note_menu::close_field(editor, window, cx).is_none() {
                            return;
                        }
                        if let Some(addon) = editor
                            .addon_mut::<LivePreviewAddon>()
                            .filter(|addon| !addon.reading.on)
                        {
                            addon.selected_image = Some(menu_range.clone());
                        }
                        let menu = image_context_menu(
                            cx.weak_entity(),
                            editor.focus_handle(cx),
                            note_menu::WaysOn::new(editor, cx),
                            menu_range.clone(),
                            image_path.clone(),
                            editor.project().cloned(),
                            window,
                            cx,
                        );
                        if !reading::is_reading(editor) {
                            note_menu::go_on_escape(editor, &menu, menu_range.end, None, cx);
                        }
                        editor.deploy_mouse_context_menu(event.position, menu, window, cx);
                        cx.notify();
                    })
                    .log_err();
            });

        // The bordered container has to hug the image: as a plain child it would
        // stretch to its own `max_w` cap, leaving the selection border, the
        // `</>` button and the resize handle floating out to the right of any
        // narrower image. Pinned by
        // `test_a_block_child_fills_its_parent_but_a_flex_child_hugs`.
        let content = page::placed_ink(
            &editor,
            content.into_any_element(),
            block_cx.block_id,
            block_cx.app,
        );
        room.in_the_middle(content)
            .when(look.is_reading(), |this| {
                this.cursor(gpui::CursorStyle::Arrow).on_mouse_down(
                    MouseButton::Left,
                    move |_, window, cx| {
                        cx.stop_propagation();
                        reading::press_widget(&read_editor, window, cx);
                    },
                )
            })
            .on_drag_move::<ImageResizeDrag>(move |event, _window, cx| {
                let drag = event.drag(cx);
                if drag.owner != drag_editor.entity_id() || drag.range != resizing {
                    return;
                }
                // It stands in the middle, so both of its sides move.
                let from_middle = event.event.position.x - event.bounds.left() - drag.middle;
                let width = (from_middle * 2.).min(max_width).max(gpui::px(64.));
                let width = (f32::from(width) / 4.).round() * 4.;
                let resize = (drag.range.clone(), width as u32);
                drag_editor
                    .update(cx, |editor, cx| {
                        if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                            addon.image_resize = Some(resize);
                            cx.notify();
                        }
                    })
                    .log_err();
            })
            // `on_drag_move` fires for every pointer move while the drag is
            // live, not just those over this block, which is what lets one
            // image widget follow the pointer across the whole document. Every
            // image block hears every move, so each only handles its own.
            .on_drag_move::<ImageMoveDrag>({
                let editor = move_editor;
                let range = move_drag_range;
                move |event, window, cx| {
                    let drag = event.drag(cx);
                    if drag.owner != editor.entity_id() || drag.range != range {
                        return;
                    }
                    let position = event.event.position;
                    editor
                        .update(cx, |editor, cx| {
                            let boundary = editor
                                .buffer_row_boundary_at_position(position)
                                .map(|row| row.0);
                            track_image_drop_target(editor, &range, boundary, window, cx);
                        })
                        .log_err();
                }
            })
            // The drop can land anywhere, so it is caught on mouse up rather
            // than through `on_drop`, which only fires over this block.
            .on_mouse_up(MouseButton::Left, {
                let finish = finish.clone();
                move |_, _, cx| finish(cx)
            })
            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| finish(cx))
            .into_any_element()
    })
}

/// Only Enter or a drop writes the width, so autosave never sees a trial size.
pub(super) fn resize_image_to_width(
    editor: &mut Editor,
    range: &Range<Anchor>,
    width: u32,
    cx: &mut Context<Editor>,
) {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let start = range.start.to_offset(&snapshot);
    let end = range.end.to_offset(&snapshot);
    if start >= end {
        return;
    }
    let current: String = snapshot.text_for_range(start..end).collect();
    // A comment before the image can hold one too.
    let hidden = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.markers.as_ref())
        .map(|markers| markers.hidden_offsets(&snapshot))
        .unwrap_or_default()
        .into_iter()
        .filter(|hidden| start.0 <= hidden.start && hidden.end <= end.0)
        .map(|hidden| hidden.start - start.0..hidden.end - start.0)
        .collect::<Vec<_>>();
    let Some(old_width) = image_width_range(&comments::blank_ranges(&current, &hidden)) else {
        return;
    };
    let new_width = format!("|{width}");
    if current[old_width.clone()] == new_width {
        return;
    }
    let old_width = start + old_width.start..start + old_width.end;
    let Ok(_) = cell_steps::change_note(editor, Asks::Control, cx, |note| {
        note.replace([(old_width, new_width)]);
    }) else {
        return;
    };
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.last_resize_at = Some(std::time::Instant::now());
        // Keep the widget selected across the rewrite.
        addon.selected_image = Some(range.clone());
    }
}

/// Records the boundary a dragged image would land at and shows it two ways:
/// the editor's own cursor moves to the drop point — a caret walking through
/// the text as the reader drags, the same feedback dragging text gives — and
/// the line the image will land above is tinted. `boundary` means "lands
/// above this row"; it is `None` when the pointer is outside the text area,
/// and may be one past the last row.
fn track_image_drop_target(
    editor: &mut Editor,
    range: &Range<Anchor>,
    boundary: Option<u32>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let unchanged = editor.addon::<LivePreviewAddon>().is_some_and(|addon| {
        addon
            .image_move
            .as_ref()
            .is_some_and(|(_, row)| *row == boundary)
    });
    if unchanged {
        return;
    }
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.image_move = Some((range.clone(), boundary));
    }
    editor.clear_row_highlights::<ImageDropTarget>();
    if let Some(boundary) = boundary {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let max_row = snapshot.max_point().row;
        let cursor = if boundary > max_row {
            snapshot.max_point()
        } else {
            Point::new(boundary, 0)
        };
        let cursor = snapshot.point_to_offset(cursor);
        let row = boundary.min(max_row);
        let start = snapshot.anchor_before(Point::new(row, 0));
        let end = snapshot.anchor_after(Point::new(row, snapshot.line_len(MultiBufferRow(row))));
        editor.highlight_rows::<ImageDropTarget>(
            start..end,
            |cx| {
                let mut color = cx.theme().colors().text_accent;
                color.a = 0.2;
                color
            },
            RowHighlightOptions {
                autoscroll: false,
                include_gutter: true,
            },
            cx,
        );
        editor.change_selections(
            editor::SelectionEffects::default().nav_history(false),
            window,
            cx,
            |selections| {
                selections.select_ranges([cursor..cursor]);
            },
        );
    }
    cx.notify();
}

/// Only Enter or a release while the picture is drawn can take the pending edit.
fn finish_image_move(editor: &mut Editor, image: &Range<Anchor>, cx: &mut Context<Editor>) {
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    if addon
        .image_move
        .as_ref()
        .is_some_and(|(own, _)| own != image)
        || addon
            .image_resize
            .as_ref()
            .is_some_and(|(own, _)| own != image)
    {
        return;
    }
    let Some((_, source, _)) = addon.image_press.take() else {
        return;
    };
    let resize = addon.image_resize.take();
    let moving = addon.image_move.take();
    if moving.is_some() {
        editor.clear_row_highlights::<ImageDropTarget>();
    }
    // A replacement can still have the same anchors.
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    if snapshot
        .bytes_in_range(image.clone())
        .flatten()
        .ne(source.as_bytes())
    {
        return;
    }
    if let Some((range, width)) = resize {
        resize_image_to_width(editor, &range, width, cx);
    } else if let Some((range, Some(row))) = moving {
        move_image_to_row(editor, &range, &source, row, cx);
    }
}

/// Moves an image's whole line so it lands above `target_row`, as one undo
/// step; `target_row` may be one past the last row, meaning the end of the
/// document. Moving the line rather than the image span is safe because only
/// an image that is alone on its line can be moved.
///
/// Blank lines are adjusted around both ends so the image stays a block of its
/// own: dropped against a paragraph it would otherwise join that paragraph, and
/// lifted out from between two blank lines it would otherwise leave a widening
/// gap behind.
pub(super) fn move_image_to_row(
    editor: &mut Editor,
    range: &Range<Anchor>,
    line_text: &str,
    target_row: u32,
    cx: &mut Context<Editor>,
) {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let row = range.start.to_point(&snapshot).row;
    let max_row = snapshot.max_point().row;
    let target_row = target_row.min(max_row + 1);
    // Landing above its own line, or above the line under it, leaves the image
    // exactly where it already is.
    if target_row == row || target_row == row + 1 {
        return;
    }

    let line = |row: u32| -> String {
        let start = Point::new(row, 0);
        let end = Point::new(row, snapshot.line_len(MultiBufferRow(row)));
        snapshot.text_for_range(start..end).collect()
    };
    let is_blank = |row: u32| line(row).trim().is_empty();
    if range.start.to_point(&snapshot).column != 0
        || range.end.to_point(&snapshot) != Point::new(row, snapshot.line_len(MultiBufferRow(row)))
    {
        return;
    }

    // The line's own newline travels with it, or the one in front of it when
    // the image is the last line in the buffer.
    let cut = if row < max_row {
        // An image sitting alone between two blank lines takes one of them
        // with it, so repeated moves do not widen the gap it leaves behind.
        let stranded_blank = row > 0 && row + 1 < max_row && is_blank(row - 1) && is_blank(row + 1);
        let cut_end_row = if stranded_blank { row + 2 } else { row + 1 };
        Point::new(row, 0)..Point::new(cut_end_row, 0)
    } else if row > 0 {
        Point::new(row - 1, snapshot.line_len(MultiBufferRow(row - 1)))
            ..Point::new(row, snapshot.line_len(MultiBufferRow(row)))
    } else {
        Point::new(row, 0)..Point::new(row, snapshot.line_len(MultiBufferRow(row)))
    };

    let (insert_at, insert_text, prefix_len) = if target_row > max_row {
        let prefix = if is_blank(max_row) { "\n" } else { "\n\n" };
        (
            snapshot.max_point(),
            format!("{prefix}{line_text}"),
            prefix.len(),
        )
    } else {
        let prefix = if target_row > 0 && !is_blank(target_row - 1) {
            "\n"
        } else {
            ""
        };
        let suffix = if is_blank(target_row) { "" } else { "\n" };
        (
            Point::new(target_row, 0),
            format!("{prefix}{line_text}\n{suffix}"),
            prefix.len(),
        )
    };

    let cut = snapshot.point_to_offset(cut.start)..snapshot.point_to_offset(cut.end);
    let insert_at = snapshot.point_to_offset(insert_at);
    // Where the image ends up, in the edited buffer: the insertion point, past
    // any blank line added in front of it, less whatever the cut removed from
    // above it.
    let landed_offset = if cut.end <= insert_at {
        insert_at + prefix_len - (cut.end - cut.start)
    } else {
        insert_at + prefix_len
    };
    let mut edits = vec![(cut, String::new()), (insert_at..insert_at, insert_text)];
    edits.sort_by_key(|(range, _)| range.start);

    if cell_steps::change_note(editor, Asks::Control, cx, |note| note.replace(edits)).is_err() {
        return;
    }
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        // The edit refreshes selections, which would otherwise deselect the
        // widget the reader just dropped.
        addon.last_resize_at = Some(std::time::Instant::now());
    }

    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let landed_row = landed_offset.to_point(&snapshot).row;
    let start = snapshot.anchor_before(Point::new(landed_row, 0));
    let end = snapshot.anchor_after(Point::new(
        landed_row,
        snapshot.line_len(MultiBufferRow(landed_row)),
    ));
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.selected_image = Some(start..end);
    }
}

fn is_svg_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("svg"))
}

pub(super) fn resolve_image_source(
    destination: &str,
    base_directory: Option<&std::path::Path>,
    image_cache: &Entity<RetainAllImageCache>,
    drawing_cache: &Entity<suzuri_ink::DrawingCache>,
) -> Option<ImageSource> {
    if destination.starts_with("data:") {
        return None;
    }
    if destination.starts_with("http://") || destination.starts_with("https://") {
        return Some(ImageSource::Resource(Resource::Uri(SharedUri::from(
            destination.to_string(),
        ))));
    }
    let path = local_image_path(destination, base_directory)?;
    Some(cached_image_source(&path, image_cache, drawing_cache))
}

fn cached_image_source(
    path: &Path,
    image_cache: &Entity<RetainAllImageCache>,
    drawing_cache: &Entity<suzuri_ink::DrawingCache>,
) -> ImageSource {
    if is_svg_path(path) {
        let file: Arc<Path> = Arc::from(path);
        let drawing_cache = drawing_cache.clone();
        return ImageSource::Custom(Arc::new(move |window, cx| {
            let page = lamp_pictures::page_colors(cx);
            drawing_cache.update(cx, |drawing_cache, cx| {
                drawing_cache.load(&file, page, window, cx)
            })
        }));
    }
    // Deliberately not `ImageSource::Resource`: that reads through gpui's
    // app-level asset cache, which has no eviction, so a file rewritten in
    // place would keep serving its first-decoded bitmap. Routing every local
    // image through the editor's own cache is what makes the eviction in
    // `register_editor` possible.
    let resource = Resource::Path(Arc::from(path));
    let image_cache = image_cache.clone();
    ImageSource::Custom(Arc::new(move |window, cx| {
        image_cache.update(cx, |image_cache, cx| {
            image_cache.load(&resource, window, cx)
        })
    }))
}

/// The image source for a local picture belonging to `editor`: local SVGs go
/// through the editor's [`suzuri_ink::DrawingCache`], and all other pictures
/// through its [`RetainAllImageCache`].
pub fn picture_source(editor: &Entity<Editor>, file: &Path, cx: &App) -> ImageSource {
    let path = std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
    if let Some(addon) = editor.read(cx).addon::<LivePreviewAddon>() {
        cached_image_source(&path, &addon.image_cache, &addon.drawing_cache)
    } else {
        ImageSource::Resource(Resource::Path(Arc::from(path)))
    }
}

/// An image's destination as written, or the one its label is defined with.
pub(super) fn image_destination<'a>(
    destination: Option<&'a str>,
    source: &str,
) -> Option<Cow<'a, str>> {
    match destination {
        Some(destination) => Some(Cow::Borrowed(destination)),
        None => note_files::reference_image_destination(source).map(Cow::Owned),
    }
}

/// The on-disk file an image link points at, or `None` for remote and
/// data-URI images and for links whose file does not exist.
pub(super) fn local_image_path(
    destination: &str,
    base_directory: Option<&Path>,
) -> Option<PathBuf> {
    if destination.starts_with("data:")
        || destination.starts_with("http://")
        || destination.starts_with("https://")
    {
        return None;
    }
    // Markdown links percent-encode spaces; the filesystem stores them raw.
    let decoded = urlencoding::decode(destination)
        .map(|decoded| decoded.into_owned())
        .unwrap_or_else(|_| destination.to_string());
    let path = Path::new(&decoded);
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        base_directory?.join(path)
    };
    // Canonicalizing proves the file exists *and* collapses `..` and symlinks,
    // so a note that spells its image `../images/x.png` keys the cache by the
    // same path the worktree reports when that file changes. Without it the two
    // spellings hash differently and the eviction in `register_editor` silently
    // matches nothing — which is the common case, since a shared `images/`
    // folder beside the notes is an ordinary vault layout.
    std::fs::canonicalize(&path).ok()
}

/// The right-click menu for an image widget. What it copies is the image's
/// line of the note, which shows the same image where it is pasted.
fn image_context_menu(
    editor: WeakEntity<Editor>,
    focus_handle: gpui::FocusHandle,
    ways_on: note_menu::WaysOn,
    range: Range<Anchor>,
    image_path: Option<PathBuf>,
    project: Option<Entity<Project>>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<ContextMenu> {
    ContextMenu::build(window, cx, |menu, _, _| {
        let reveal_path = image_path.clone();
        let menu = menu.context(focus_handle);
        let menu = menu
            .entry("Copy", None, move |_, cx| {
                let source = editor.read_with(cx, |editor, cx| {
                    let snapshot = editor.buffer().read(cx).snapshot(cx);
                    snapshot.text_for_range(range.clone()).collect::<String>()
                });
                if let Some(source) = source.log_err() {
                    cx.write_to_clipboard(ClipboardItem::new_string(source));
                }
            })
            .item(
                ContextMenuEntry::new("Show in Folder")
                    .disabled(image_path.is_none())
                    .handler(move |_, cx| {
                        let Some(path) = reveal_path.as_deref() else {
                            return;
                        };
                        match project.as_ref() {
                            Some(project) => {
                                project.update(cx, |project, cx| project.reveal_path(path, cx))
                            }
                            None => cx.reveal_path(path),
                        }
                    }),
            );
        ways_on.lines(menu)
    })
}
