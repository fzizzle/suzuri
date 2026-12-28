//! The properties of a note: how they are read, drawn and changed.

use crate::{
    LivePreviewAddon, cell_steps,
    cells::fill_field,
    column::TextRoom,
    field_source::{self, Asks, refusal},
    leave_formula_cursor,
    let_go::ended_where_it_began,
    page, reading,
};
use editor::{Editor, display_map::RenderBlock};
use gpui::{
    App, AppContext as _, Context, Entity, Focusable as _, FontWeight, MouseButton, Rems,
    SharedString, Subscription, TextStyleRefinement, WeakEntity, Window, rems,
};
use multi_buffer::{
    Anchor, MultiBuffer, MultiBufferOffset, MultiBufferSnapshot, ToOffset as _, ToPoint as _,
};
use std::{ops::Range, sync::Arc};
use text::Point;
use ui::{Checkbox, ToggleState, prelude::*};
use util::ResultExt as _;

const TEXT_SIZE: Rems = rems(0.85);

pub(super) struct ActivePropertyEdit {
    pub(super) frontmatter_range: Range<Anchor>,
    pub(super) target: PropertyEditTarget,
    pub(super) editor: Entity<Editor>,
    pub(super) source: field_source::FieldSource,
    _subscriptions: Vec<Subscription>,
}

#[derive(Clone, PartialEq)]
pub(super) enum PropertyEditTarget {
    /// Rewrites the value of the existing property line whose key this is.
    Value { key: String },
    /// The "Add property" key editor; committing inserts a `<key>: ` line
    /// before the closing delimiter.
    NewKey,
}

/// One `key: value` entry parsed from frontmatter for the Properties card.
pub(super) struct FrontmatterProperty {
    pub(super) key: String,
    /// Byte range of the raw value within the frontmatter source, starting
    /// right after the `:`/`=` separator so a rewrite replaces the padding
    /// too (mirroring how table cells rewrite between their pipes).
    pub(super) value_span: Range<usize>,
    pub(super) value: FrontmatterValue,
}

pub(super) enum FrontmatterValue {
    /// Display text with surrounding quotes stripped.
    Scalar(String),
    /// A YAML block list or inline `[a, b]` array, rendered as pills.
    List(Vec<String>),
    /// A nested YAML mapping, summarized by its direct children as
    /// `key: value` pills (`key: …` when a child nests further). Edited only
    /// through the source view, since an in-place rewrite of the parent line
    /// would leave the children orphaned.
    Mapping(Vec<String>),
}

/// Parses frontmatter (YAML `---` or TOML `+++`) into Properties-card rows.
/// Deliberately shallow: top-level `key: value` lines, inline `[a, b]`
/// arrays, and block lists. Nested mappings and multi-line scalars stay
/// unparsed and are edited through the card's `</>` source view.
pub(super) fn parse_frontmatter_properties(source: &str) -> Vec<FrontmatterProperty> {
    let mut lines = Vec::new();
    let mut offset = 0;
    for line in source.split('\n') {
        lines.push((offset, line));
        offset += line.len() + 1;
    }

    let mut properties = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let (line_start, line) = lines[index];
        index += 1;
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed == "---"
            || trimmed == "+++"
            || trimmed.starts_with('#')
            || line.starts_with(char::is_whitespace)
        {
            continue;
        }
        let plain = || line.find(':').or_else(|| line.find('='));
        let separator = if line.starts_with('"') {
            let mut quoted = serde_json::Deserializer::from_str(line).into_iter::<String>();
            if matches!(quoted.next(), Some(Ok(_))) {
                let end = quoted.byte_offset();
                line[end..].find([':', '=']).map(|at| end + at)
            } else {
                // Keep a half-written name readable while its quote is open.
                plain()
            }
        } else {
            plain()
        };
        let Some(separator) = separator else {
            continue;
        };
        let key = line[..separator].trim();
        if key.is_empty() {
            continue;
        }
        let value_start = separator + 1;
        let raw_value = line[value_start..].trim();
        let value_span = line_start + value_start..line_start + line.len();
        let value = if raw_value.is_empty() {
            let mut items = Vec::new();
            let mut entries = Vec::new();
            let mut child_indent = None;
            while let Some((_, next)) = lines.get(index).copied() {
                let next_trimmed = next.trim();
                let continues = !next_trimmed.is_empty()
                    && (next.starts_with(char::is_whitespace) || next_trimmed.starts_with("- "));
                if !continues {
                    break;
                }
                index += 1;
                if let Some(item) = next_trimmed.strip_prefix('-') {
                    let item = unquote(item.trim());
                    if !item.is_empty() {
                        items.push(item.to_string());
                    }
                    continue;
                }
                if next_trimmed.starts_with('#') {
                    continue;
                }
                let indent = next.len() - next.trim_start().len();
                if *child_indent.get_or_insert(indent) != indent {
                    continue;
                }
                let Some((child_key, child_value)) = next_trimmed.split_once(':') else {
                    continue;
                };
                let child_value = unquote(child_value.trim());
                let child_value = if child_value.is_empty() {
                    "…"
                } else {
                    child_value
                };
                entries.push(format!("{}: {child_value}", child_key.trim()));
            }
            if !items.is_empty() {
                FrontmatterValue::List(items)
            } else if !entries.is_empty() {
                FrontmatterValue::Mapping(entries)
            } else {
                FrontmatterValue::Scalar(String::new())
            }
        } else if let Some(inner) = raw_value
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            FrontmatterValue::List(
                inner
                    .split(',')
                    .map(|item| unquote(item.trim()).to_string())
                    .filter(|item| !item.is_empty())
                    .collect(),
            )
        } else {
            FrontmatterValue::Scalar(unquote(raw_value).to_string())
        };
        properties.push(FrontmatterProperty {
            key: key.to_string(),
            value_span,
            value,
        });
    }
    properties
}

/// Shortens ISO 8601 timestamps for the Properties card. Tools that write
/// frontmatter from JavaScript store a plain date as `new Date(..)
/// .toISOString()`, i.e. midnight UTC, so that case shows as the date alone
/// rather than shifting to the previous day in western timezones. The source
/// text is untouched; editing the value still shows it verbatim.
pub(super) fn display_scalar_property(text: &str) -> String {
    use chrono::{DateTime, Local, NaiveDateTime, NaiveTime, Utc};

    if let Ok(timestamp) = DateTime::parse_from_rfc3339(text) {
        let utc = timestamp.with_timezone(&Utc);
        if utc.time() == NaiveTime::MIN {
            return utc.format("%Y-%m-%d").to_string();
        }
        return timestamp
            .with_timezone(&Local)
            .format("%Y-%m-%d %H:%M")
            .to_string();
    }
    if let Ok(timestamp) = NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.f") {
        return if timestamp.time() == NaiveTime::MIN {
            timestamp.format("%Y-%m-%d").to_string()
        } else {
            timestamp.format("%Y-%m-%d %H:%M").to_string()
        };
    }
    text.to_string()
}

fn unquote(value: &str) -> &str {
    for quote in ['"', '\''] {
        if let Some(inner) = value
            .strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
        {
            return inner;
        }
    }
    value
}

fn card_source(snapshot: &MultiBufferSnapshot, range: &Range<Anchor>) -> Option<(usize, String)> {
    let start = range.start.to_offset(snapshot);
    let end = range.end.to_offset(snapshot);
    if start > end || end > snapshot.len() {
        return None;
    }
    Some((start.0, snapshot.text_for_range(start..end).collect()))
}

/// Re-resolves a scalar property's value span from live text (spans captured
/// at render time go stale whenever an edit lands before the widget
/// refreshes). Returns the absolute byte range starting right after the
/// separator, and its current text.
pub(super) fn resolve_property_value_span(
    snapshot: &MultiBufferSnapshot,
    frontmatter_range: &Range<Anchor>,
    key: &str,
) -> Option<(Range<usize>, String)> {
    let (start, source) = card_source(snapshot, frontmatter_range)?;
    let property = parse_frontmatter_properties(&source)
        .into_iter()
        .find(|property| property.key == key)?;
    if !matches!(property.value, FrontmatterValue::Scalar(_)) {
        return None;
    }
    let text = source.get(property.value_span.clone())?.to_string();
    let span = start + property.value_span.start..start + property.value_span.end;
    Some((span, text))
}

/// Rewrites `key`'s value in place; used by the bool checkbox toggle.
fn set_property_value(
    editor: &WeakEntity<Editor>,
    frontmatter_range: &Range<Anchor>,
    key: &str,
    new_value: &str,
    cx: &mut App,
) {
    editor
        .update(cx, |editor, cx| {
            let changed = cell_steps::change_note(editor, Asks::Control, cx, |note| {
                let snapshot = note.snapshot();
                let Some((span, _)) =
                    resolve_property_value_span(&snapshot, frontmatter_range, key)
                else {
                    return;
                };
                note.replace([(
                    MultiBufferOffset(span.start)..MultiBufferOffset(span.end),
                    format!(" {new_value}"),
                )]);
            });
            if changed.is_ok() {
                leave_formula_cursor(editor, cx);
            }
        })
        .log_err();
}

fn is_checkbox(text: &str) -> bool {
    matches!(text, "true" | "false")
}

pub(super) fn value_at(
    snapshot: &MultiBufferSnapshot,
    range: &Range<Anchor>,
    at: MultiBufferOffset,
) -> Option<String> {
    let (start, source) = card_source(snapshot, range)?;
    let at = at.0.checked_sub(start)?;
    parse_frontmatter_properties(&source)
        .into_iter()
        .find(|property| {
            matches!(&property.value, FrontmatterValue::Scalar(text) if !is_checkbox(text))
                && property.value_span.start <= at
                && at <= property.value_span.end
        })
        .map(|property| property.key)
}

/// Compare with the start of the field in the current text. A new name
/// starts before its own value, so Backtab skips that whole line.
fn adjacent_value(
    snapshot: &MultiBufferSnapshot,
    range: &Range<Anchor>,
    at: Anchor,
    backwards: bool,
) -> Option<String> {
    let (start, source) = card_source(snapshot, range)?;
    let at = at.to_offset(snapshot).0.checked_sub(start)?;
    let mut fields = parse_frontmatter_properties(&source).into_iter().filter(
        |property| matches!(&property.value, FrontmatterValue::Scalar(text) if !is_checkbox(text)),
    );
    let next = if backwards {
        fields.rfind(|property| property.value_span.start < at)
    } else {
        fields.find(|property| property.value_span.start > at)
    };
    next.map(|property| property.key)
}

/// The field and its source must start with the same words.
pub(super) fn start_property_edit(
    weak_editor: WeakEntity<Editor>,
    frontmatter_range: Range<Anchor>,
    key: Option<String>,
    window: &mut Window,
    cx: &mut App,
) {
    // A reload can put the edge of a sheet inside the card. The
    // whole card stays hidden until its last line is uncovered.
    let Some(main_editor) = weak_editor
        .upgrade()
        .filter(|note| field_source::begin(note, frontmatter_range.end, cx))
    else {
        return;
    };
    let snapshot = main_editor.read(cx).buffer().read(cx).snapshot(cx);
    let (target, span) = if let Some(key) = key {
        let Some((span, _)) = resolve_property_value_span(&snapshot, &frontmatter_range, &key)
        else {
            return;
        };
        let span = MultiBufferOffset(span.start)..MultiBufferOffset(span.end);
        (PropertyEditTarget::Value { key }, span)
    } else {
        let at = Point::new(frontmatter_range.end.to_point(&snapshot).row, 0).to_offset(&snapshot);
        (PropertyEditTarget::NewKey, at..at)
    };
    let source = field_source::FieldSource::new(&snapshot, span);
    let property_editor = cx.new(|cx| {
        let mut editor = Editor::single_line(window, cx);
        // The words stay where they are while the field is open.
        editor.set_text_style_refinement(TextStyleRefinement {
            font_size: Some(TEXT_SIZE.into()),
            ..Default::default()
        });
        if target == PropertyEditTarget::NewKey {
            editor.set_placeholder_text("Property name", window, cx);
        } else {
            fill_field(&mut editor, source.text.trim(), window, cx);
        }
        editor
    });
    let mut subscriptions = main_editor.update(cx, |editor, cx| {
        field_source::watch(editor, &property_editor, window, cx)
    });

    property_editor.update(cx, |editor, cx| {
        subscriptions.extend(cell_steps::register(&weak_editor, editor));
        let weak = weak_editor.clone();
        let range = frontmatter_range.clone();
        let finish = move |how, window: &mut Window, cx: &mut App| {
            weak.update(cx, |editor, cx| {
                field_source::retire(editor, how, window, cx)
            })
            .ok()?
        };
        let note = weak_editor.clone();
        let card = range.clone();
        let tab = move |backwards: bool, window: &mut Window, cx: &mut App| {
            let key = note.update(cx, |editor, cx| {
                let how = if backwards {
                    field_source::Exit::Move
                } else {
                    field_source::Exit::Submit
                };
                let left = field_source::leave(editor, how, cx)?;
                if !backwards && left.key.is_some() {
                    return left.key;
                }
                let snapshot = editor.buffer().read(cx).snapshot(cx);
                let key = adjacent_value(&snapshot, &card, left.at?, backwards);
                if key.is_none() {
                    // Leave the keys at Nowhere, even beside an empty line below the card.
                    crate::callout_block::refocus_main_editor(editor, window, cx);
                }
                key
            });
            if let Ok(Some(key)) = key {
                start_property_edit(note.clone(), card.clone(), Some(key), window, cx);
            }
        };
        let back = tab.clone();
        let enter = finish.clone();
        subscriptions.extend([
            editor.register_action(move |_: &editor::actions::Newline, window, cx| {
                if let Some(key) =
                    enter(field_source::Exit::Submit, window, cx).and_then(|left| left.key)
                {
                    start_property_edit(weak_editor.clone(), range.clone(), Some(key), window, cx);
                }
            }),
            editor.register_action(move |_: &editor::actions::Tab, window, cx| {
                tab(false, window, cx);
            }),
            editor.register_action(move |_: &editor::actions::Backtab, window, cx| {
                back(true, window, cx);
            }),
            editor.register_action(move |_: &editor::actions::Cancel, window, cx| {
                finish(field_source::Exit::Cancel, window, cx);
            }),
        ]);
    });

    let focus_handle = property_editor.read(cx).focus_handle(cx);
    window.focus(&focus_handle, cx);

    main_editor.update(cx, |editor, cx| {
        crate::keys::set(editor, crate::keys::KeysAt::Field, cx);
        if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
            addon.open = Some(field_source::OpenField::Property(ActivePropertyEdit {
                frontmatter_range,
                target,
                source,
                editor: property_editor,
                _subscriptions: subscriptions,
            }));
        }
        cx.notify();
    });
}

pub(super) fn write_active_value(
    active: &mut ActivePropertyEdit,
    buffer: &Entity<MultiBuffer>,
    mut blocked: Option<field_source::Refusal>,
    cx: &mut Context<Editor>,
) -> Result<field_source::Written, field_source::Refusal> {
    let snapshot = buffer.read(cx).snapshot(cx);
    let span = active.source.offsets(&snapshot);
    let field = active.editor.read(cx).text(cx).replace('\n', " ");
    let text = field.trim();
    let replacement = match &active.target {
        PropertyEditTarget::Value { key } => {
            if text == active.source.text.trim() {
                return Ok(field_source::Written::Already);
            }
            // The value may now be a list. Check the key independently of its type.
            if !field_source::has_key(&snapshot, span.start, key) {
                blocked = Some(field_source::Refusal::Changed);
            }
            if text == active.source.original.trim() {
                active.source.original.clone()
            } else if text.is_empty() {
                String::new()
            } else {
                format!(" {text}")
            }
        }
        PropertyEditTarget::NewKey => {
            let key = field_source::name(text);
            if field_source::new_key(&active.source.text) == Some(key.as_str()) {
                return Ok(field_source::Written::Already);
            }
            let row = active.frontmatter_range.end.to_point(&snapshot).row;
            if span.end != Point::new(row, 0).to_offset(&snapshot) {
                blocked = Some(field_source::Refusal::Changed);
            }
            let before: String = snapshot
                .text_for_range(active.frontmatter_range.start.to_offset(&snapshot)..span.start)
                .collect();
            if key.is_empty()
                || parse_frontmatter_properties(&before)
                    .iter()
                    .any(|property| property.key == key)
            {
                String::new()
            } else {
                let suffix = active
                    .source
                    .original
                    .rsplit_once(':')
                    .map_or(" \n", |(_, suffix)| suffix);
                format!("{key}:{suffix}")
            }
        }
    };
    active.source.write(buffer, span, replacement, blocked, cx)
}

pub(super) fn render_frontmatter_block(
    editor: WeakEntity<Editor>,
    range: Range<Anchor>,
    source: String,
) -> RenderBlock {
    let properties = Arc::new(parse_frontmatter_properties(&source));

    Arc::new(move |block_cx| {
        let colors = block_cx.app.theme().colors().clone();
        let room = TextRoom::of(&editor, 0, block_cx);
        let is_read = reading::is_read(&editor, block_cx.app);

        // The single-line editor mounted in the row being edited, if any.
        let active = editor.upgrade().and_then(|entity| {
            let editor_ref = entity.read(block_cx.app);
            let snapshot = editor_ref
                .buffer()
                .read(block_cx.app)
                .snapshot(block_cx.app);
            editor_ref
                .addon::<LivePreviewAddon>()
                .and_then(LivePreviewAddon::open_property)
                .filter(|active| {
                    active.frontmatter_range.start.to_offset(&snapshot)
                        == range.start.to_offset(&snapshot)
                })
                .map(|active| {
                    (
                        active.target.clone(),
                        active.editor.clone(),
                        active.source.text.clone(),
                    )
                })
        });

        let reveal_source = {
            let weak = editor.clone();
            let reveal_range = range.clone();
            move |window: &mut Window, cx: &mut App| {
                if reading::is_read(&weak, cx) {
                    return;
                }
                weak.update(cx, |editor, cx| {
                    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                        addon.source_revealed = Some(reveal_range.clone());
                    }
                    let snapshot = editor.buffer().read(cx).snapshot(cx);
                    let offset = reveal_range.start.to_offset(&snapshot);
                    editor.change_selections(Default::default(), window, cx, |selections| {
                        selections.select_ranges([offset..offset]);
                    });
                })
                .log_err();
            }
        };

        // Reveal the frontmatter's raw source, mirroring the table widget's
        // `</>` button in its right-hand rail.
        let source_button = div()
            .id("mdlp-frontmatter-source")
            .h(gpui::px(22.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_color(colors.text_muted)
            .opacity(0.)
            .group_hover("mdlp-frontmatter", |this| this.opacity(0.7))
            .hover(|this| this.opacity(1.))
            .child(
                Icon::new(IconName::Code)
                    .size(IconSize::XSmall)
                    .color(Color::Muted),
            )
            .tooltip(ui::Tooltip::text("Edit frontmatter source"))
            .on_mouse_down(MouseButton::Left, {
                let reveal_source = reveal_source.clone();
                move |_, window, cx| {
                    cx.stop_propagation();
                    reveal_source(window, cx);
                }
            });

        // Styled after Zed's own markdown preview, which renders frontmatter
        // as a bordered two-column table with a muted key column.
        let mut table = v_flex();

        for (index, property) in properties.iter().enumerate() {
            let key = property.key.clone();
            // The new line is already in the file. Show its name only once, in the field.
            if let Some((PropertyEditTarget::NewKey, _, written)) = &active
                && field_source::new_key(written) == Some(key.as_str())
            {
                continue;
            }
            let active_value_editor = match &active {
                Some((PropertyEditTarget::Value { key: active_key }, active_editor, _))
                    if *active_key == key =>
                {
                    Some(active_editor.clone())
                }
                _ => None,
            };

            // Both drawn and being written.
            let words = |words: AnyElement| {
                div()
                    .debug_selector(move || format!("mdlp-property-words-{index}"))
                    .child(words)
            };
            let value_element: AnyElement = if let Some(active_editor) = active_value_editor {
                div()
                    .w_full()
                    .px_1()
                    .child(words(active_editor.into_any_element()))
                    .into_any_element()
            } else {
                match &property.value {
                    FrontmatterValue::List(items) | FrontmatterValue::Mapping(items) => h_flex()
                        .id(("mdlp-property-list", index))
                        .flex_wrap()
                        .gap_1()
                        .cursor_pointer()
                        .children(items.iter().map(|item| {
                            div()
                                .px_1p5()
                                .rounded_md()
                                .bg(colors.element_background)
                                .child(SharedString::from(item.clone()))
                        }))
                        .tooltip(ui::Tooltip::text(
                            if matches!(property.value, FrontmatterValue::List(_)) {
                                "Edit list in source"
                            } else {
                                "Edit in source"
                            },
                        ))
                        .on_mouse_down(MouseButton::Left, {
                            let reveal_source = reveal_source.clone();
                            move |_, window, cx| {
                                cx.stop_propagation();
                                reveal_source(window, cx);
                            }
                        })
                        .into_any_element(),
                    FrontmatterValue::Scalar(text) if is_checkbox(text) => {
                        let checked = text == "true";
                        let weak = editor.clone();
                        let toggle_range = range.clone();
                        Checkbox::new(
                            ("mdlp-property-bool", index),
                            if checked {
                                ToggleState::Selected
                            } else {
                                ToggleState::Unselected
                            },
                        )
                        .on_click_ext(move |_, click, _, cx| {
                            cx.stop_propagation();
                            if !ended_where_it_began(click) {
                                return;
                            }
                            set_property_value(
                                &weak,
                                &toggle_range,
                                &key,
                                if checked { "false" } else { "true" },
                                cx,
                            );
                        })
                        .into_any_element()
                    }
                    FrontmatterValue::Scalar(text) => {
                        let weak = editor.clone();
                        let edit_range = range.clone();
                        div()
                            .id(("mdlp-property-value", index))
                            .w_full()
                            .px_1()
                            .rounded_sm()
                            .cursor_text()
                            .hover(|this| this.bg(colors.element_hover))
                            .map(|this| {
                                if text.is_empty() {
                                    this.text_color(colors.text_muted).child("Empty")
                                } else {
                                    let text = SharedString::from(display_scalar_property(text));
                                    this.child(words(text.into_any_element()))
                                }
                            })
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                cx.stop_propagation();
                                start_property_edit(
                                    weak.clone(),
                                    edit_range.clone(),
                                    Some(key.clone()),
                                    window,
                                    cx,
                                );
                            })
                            .into_any_element()
                    }
                }
            };

            table = table.child(
                h_flex()
                    .relative()
                    .items_stretch()
                    .children(page::table_row_place(
                        &editor,
                        index,
                        block_cx.block_id,
                        block_cx.app,
                    ))
                    .child(
                        div()
                            .w(rems(9.))
                            .px_2()
                            .py_1()
                            .border_l_1()
                            .border_r_1()
                            .border_b_1()
                            .when(index == 0, |this| this.border_t_1())
                            .border_color(colors.border_variant)
                            .bg(colors.elevated_surface_background)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(SharedString::from(property.key.clone())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .px_2()
                            .py_1()
                            .border_r_1()
                            .border_b_1()
                            .when(index == 0, |this| this.border_t_1())
                            .border_color(colors.border_variant)
                            .flex()
                            .items_center()
                            .debug_selector(move || format!("mdlp-property-field-{index}"))
                            .child(value_element),
                    ),
            );
        }

        let add_property: AnyElement =
            if let Some((PropertyEditTarget::NewKey, active_editor, _)) = &active {
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .child(
                        Icon::new(IconName::Plus)
                            .size(IconSize::XSmall)
                            .color(Color::Muted),
                    )
                    .child(div().w_full().child(active_editor.clone()))
                    .into_any_element()
            } else {
                let weak = editor.clone();
                let add_range = range.clone();
                h_flex()
                    .id("mdlp-add-property")
                    .debug_selector(|| "mdlp-add-property".into())
                    .gap_1p5()
                    .items_center()
                    .cursor_pointer()
                    .text_color(colors.text_muted)
                    .opacity(0.6)
                    .hover(|this| this.opacity(1.))
                    .child(
                        Icon::new(IconName::Plus)
                            .size(IconSize::XSmall)
                            .color(Color::Muted),
                    )
                    .child("Add property")
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        start_property_edit(weak.clone(), add_range.clone(), None, window, cx);
                    })
                    .into_any_element()
            };
        div()
            .pl(room.left)
            .w(room.right())
            .pb(gpui::px(4.))
            .group("mdlp-frontmatter")
            .when(is_read, |this| {
                this.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            })
            .child(
                v_flex()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    // Zed's markdown preview leaves generous air above the
                    // frontmatter table; without it the card hugs the tab
                    // bar. The padding lives on this opaquely-painted wrapper
                    // rather than the block's outer div: the editor still
                    // paints the replaced first line's cursor at the block's
                    // origin, and the background is what keeps that bar from
                    // showing through the breathing room.
                    .when(!is_read, |this| {
                        this.pt(gpui::px(14.)).bg(colors.editor_background)
                    })
                    .gap_1()
                    .text_size(TEXT_SIZE)
                    .child(
                        h_flex()
                            .relative()
                            .items_start()
                            .child(table.flex_grow(1.))
                            // In the margin, so that the table ends where the
                            // text does.
                            .when(!is_read, |this| {
                                this.child(
                                    v_flex()
                                        .absolute()
                                        .top_0()
                                        .left_full()
                                        .w(gpui::px(22.))
                                        .child(source_button),
                                )
                            }),
                    )
                    // A last key can arrive before the lock notification.
                    .when(
                        matches!(active, Some((PropertyEditTarget::NewKey, ..)))
                            || editor.upgrade().is_some_and(|editor| {
                                refusal(editor.read(block_cx.app), Asks::Field, block_cx.app)
                                    .is_none()
                            }),
                        |this| this.child(add_property),
                    ),
            )
            .into_any_element()
    })
}
