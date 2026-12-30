//! The properties of a note: how they are read, drawn and changed.

use crate::{
    LivePreviewAddon, cell_steps,
    cells::fill_field,
    column::TextRoom,
    field_source::{self, Asks, refusal},
    leave_formula_cursor,
    let_go::{PageClick as _, ended_where_it_began},
    page, reading,
};
use editor::{Editor, display_map::RenderBlock};
use gpui::{
    App, AppContext as _, Context, Entity, Focusable as _, FontWeight, MouseButton, Rems,
    SharedString, Subscription, TextStyleRefinement, WeakEntity, Window, rems,
};
use multi_buffer::{Anchor, MultiBuffer, MultiBufferOffset, MultiBufferSnapshot, ToOffset as _};
use std::{ops::Range, sync::Arc};
use ui::{Checkbox, ToggleState, ToggleStyle, prelude::*};
use util::ResultExt as _;

const TEXT_SIZE: Rems = rems(0.85);

pub(super) fn invalidate_height(editor: &mut Editor) {
    crate::heights::invalidate(editor, |block| {
        matches!(block.kind, crate::markers::BlockRenderKind::Frontmatter)
    });
}

pub(super) struct ActivePropertyEdit {
    pub(super) frontmatter_range: Range<Anchor>,
    pub(super) target: PropertyEditTarget,
    pub(super) editor: Entity<Editor>,
    pub(super) source: field_source::FieldSource,
    _subscriptions: Vec<Subscription>,
}

#[derive(Clone, PartialEq)]
pub(super) enum PropertyEditTarget {
    Value { key: String },
    NewKey,
}

#[derive(Clone)]
pub(super) struct PropertyAddress {
    key: String,
    start: Option<usize>,
}

// Only the "Add property" field hands back a name without a row.
impl From<&str> for PropertyAddress {
    fn from(key: &str) -> Self {
        Self {
            key: key.to_owned(),
            start: None,
        }
    }
}

pub(super) struct FrontmatterProperty {
    pub(super) key: String,
    pub(super) value_span: Range<usize>,
    value_start: usize,
    pub(super) value: FrontmatterValue,
}

impl FrontmatterProperty {
    pub(super) fn address(&self) -> PropertyAddress {
        PropertyAddress {
            key: self.key.clone(),
            start: Some(self.value_span.start),
        }
    }
}

pub(super) enum FrontmatterValue {
    Scalar(String),
    Flag(bool),
    List(Vec<String>),
    Mapping(Vec<String>),
    Source(String),
}

fn summary(value: &serde_yaml::Value) -> String {
    use serde_yaml::Value::*;
    match value {
        String(text) if !text.contains(['\n', '\r']) => text.clone(),
        Number(number) => number.to_string(),
        Bool(flag) => flag.to_string(),
        _ => "…".into(),
    }
}

fn read_value(raw: &str, toml: bool) -> FrontmatterValue {
    use FrontmatterValue::*;
    use serde_yaml::Value;
    let text = raw.trim();
    match serde_yaml::from_str::<Value>(raw) {
        Ok(Value::String(words)) if toml && !words.contains(['\n', '\r']) => Source(words),
        _ if toml => Source(text.into()),
        _ if text.is_empty() => Scalar(String::new()),
        Ok(Value::Sequence(items)) => List(items.iter().map(summary).collect()),
        Ok(Value::Mapping(entries)) => Mapping(
            entries
                .iter()
                .map(|(key, value)| format!("{}: {}", summary(key), summary(value)))
                .collect(),
        ),
        _ if raw.contains('\n') || text.starts_with(['|', '>']) => Source("Multiline value".into()),
        _ if matches!(text, "true" | "false") => Flag(text == "true"),
        Ok(Value::String(words)) if words == text => Scalar(words),
        // A field may hide the quotes themselves, but no other YAML syntax.
        Ok(Value::String(words))
            if text.starts_with(['"', '\''])
                && !words.contains(['\n', '\r'])
                && text.matches('#').count() == words.matches('#').count() =>
        {
            Scalar(words)
        }
        Ok(Value::Number(_) | Value::Null | Value::Bool(_))
            if !text.contains(char::is_whitespace) && !text.starts_with(['&', '!']) =>
        {
            Scalar(text.into())
        }
        _ => Source(text.into()),
    }
}

// Block markers end before the final line break. The note reader includes it.
fn card_block(source: &str) -> Option<suzuri_note_text::PropertyBlock> {
    suzuri_note_text::property_block(&format!("{source}\n"))
}

/// The colon after the name of a property, which can have others between its quotes.
fn colon_after_name(line: &str) -> Option<usize> {
    let quote = line.chars().next().filter(|first| "\"'".contains(*first));
    let mut is_open = false;
    let mut letters = line.char_indices().peekable();
    while let Some((at, letter)) = letters.next() {
        let next = letters.peek().map(|(_, next)| *next);
        if is_open && letter == '\\' && quote == Some('"') {
            letters.next();
        } else if Some(letter) == quote {
            // Two in a row stand for one between the quotes.
            is_open = !is_open;
        } else if letter == ':' && !is_open && next.is_none_or(char::is_whitespace) {
            return Some(at);
        }
    }
    None
}

pub(super) fn parse_frontmatter_properties(source: &str) -> Vec<FrontmatterProperty> {
    let Some(block) = card_block(source) else {
        return Vec::new();
    };
    let mut offset = block.body.start;
    let mut lines = source[block.body]
        .split_inclusive('\n')
        .map(|line| {
            let start = offset;
            offset += line.len();
            (start, line.trim_end_matches(['\n', '\r']))
        })
        .peekable();
    let mut properties = Vec::new();
    while let Some((start, line)) = lines.next() {
        if line.starts_with(char::is_whitespace) || line.starts_with('#') {
            continue;
        }
        let separator = if block.toml {
            line.find('=')
        } else {
            // Keep a half-written name readable while its quote is open.
            colon_after_name(line).or_else(|| line.find(':'))
        };
        let Some(separator) = separator else { continue };
        let key = line[..separator].trim();
        if key.is_empty() {
            continue;
        }
        let mut value_span = start + separator + 1..start + line.len();
        // Keep blank lines and comments between children. YAML also allows
        // a sequence at the same indentation as its parent key.
        while let Some(&(at, next)) = lines.peek() {
            if next.trim().is_empty() || next.trim_start().starts_with('#') {
                lines.next();
                continue;
            }
            if !next.starts_with(char::is_whitespace) && !next.starts_with("- ") && next != "-" {
                break;
            }
            value_span.end = at + next.len();
            lines.next();
        }
        let raw = &source[value_span.clone()];
        properties.push(FrontmatterProperty {
            key: key.into(),
            value: read_value(raw, block.toml),
            value_start: value_span.end - raw.trim_start().len(),
            value_span,
        });
    }
    properties
}

/// JavaScript tools store plain dates at midnight UTC. Keep those dates
/// unchanged even where the local time would be the previous evening.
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

fn card_source(snapshot: &MultiBufferSnapshot, range: &Range<Anchor>) -> Option<(usize, String)> {
    let start = range.start.to_offset(snapshot);
    let end = range.end.to_offset(snapshot);
    if start > end || end > snapshot.len() {
        return None;
    }
    Some((start.0, snapshot.text_for_range(start..end).collect()))
}

fn resolve_property(
    snapshot: &MultiBufferSnapshot,
    range: &Range<Anchor>,
    address: &PropertyAddress,
) -> Option<FrontmatterProperty> {
    let (start, source) = card_source(snapshot, range)?;
    let mut rows = parse_frontmatter_properties(&source)
        .into_iter()
        .filter(|row| {
            row.key == address.key && address.start.is_none_or(|at| at == row.value_span.start)
        });
    let mut property = rows.next()?;
    if rows.next().is_some() {
        return None;
    }
    property.value_start += start;
    property.value_span = start + property.value_span.start..start + property.value_span.end;
    Some(property)
}

pub(super) fn resolve_property_value_span(
    snapshot: &MultiBufferSnapshot,
    range: &Range<Anchor>,
    address: &PropertyAddress,
) -> Option<(Range<MultiBufferOffset>, String)> {
    let row = resolve_property(snapshot, range, address)?;
    let words = match row.value {
        FrontmatterValue::Scalar(words) => words,
        // Typing in an empty value can turn it into a flag during this visit.
        FrontmatterValue::Flag(flag) => flag.to_string(),
        _ => return None,
    };
    let span = row.value_span;
    Some((
        MultiBufferOffset(span.start)..MultiBufferOffset(span.end),
        words,
    ))
}

impl ActivePropertyEdit {
    fn start(&self, snapshot: &MultiBufferSnapshot) -> Option<usize> {
        let start = self.frontmatter_range.start.to_offset(snapshot).0;
        self.source.offsets(snapshot).start.0.checked_sub(start)
    }

    pub(super) fn value(
        &self,
        snapshot: &MultiBufferSnapshot,
        key: &str,
    ) -> Option<(Range<MultiBufferOffset>, String)> {
        let address = PropertyAddress {
            key: key.to_owned(),
            start: Some(self.start(snapshot)?),
        };
        resolve_property_value_span(snapshot, &self.frontmatter_range, &address)
    }
}

fn written_value(original: &str, text: &str) -> String {
    let old = original.trim();
    let quoted = old.starts_with(['"', '\'']);
    let text = if quoted { text } else { text.trim() };
    if matches!(read_value(original, false), FrontmatterValue::Scalar(words) if text == words) {
        return original.to_owned();
    }
    if !quoted && text.is_empty() {
        return String::new();
    }
    let same_kind = |is: fn(&str) -> bool| is(text) && (old.is_empty() || is(old));
    if same_kind(|s| s.parse::<serde_yaml::Number>().is_ok())
        || same_kind(|s| matches!(s, "true" | "false" | "True" | "False" | "TRUE" | "FALSE"))
        || same_kind(|s| {
            s.parse::<chrono::NaiveDate>().is_ok()
                || chrono::DateTime::parse_from_rfc3339(s).is_ok()
                || s.parse::<chrono::NaiveDateTime>().is_ok()
                || chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.f").is_ok()
        })
    {
        return format!(" {text}");
    }
    if old.starts_with('\'') && !text.chars().any(char::is_control) {
        return format!(" '{}'", text.replace('\'', "''"));
    }
    // A bare word must be text under both YAML schemas. Non-letter starts
    // include timestamps, octal, binary and numbers with separators in 1.1.
    if !quoted
        && (text.starts_with(char::is_alphabetic)
            || (text.starts_with(|c: char| c.is_ascii_digit()) && text.contains(' ')))
        && !text.contains(':')
        && !matches!(
            text.to_ascii_lowercase().as_str(),
            "y" | "n" | "yes" | "no" | "on" | "off"
        )
        && serde_yaml::to_string(text).is_ok_and(|plain| plain.trim_end() == text)
    {
        return format!(" {text}");
    }
    format!(" {}", serde_json::Value::String(text.into()))
}

fn set_property_value(
    editor: &WeakEntity<Editor>,
    frontmatter_range: &Range<Anchor>,
    address: &PropertyAddress,
    checked: bool,
    cx: &mut App,
) {
    editor
        .update(cx, |editor, cx| {
            let changed = cell_steps::change_note(editor, Asks::Control, cx, |note| {
                let snapshot = note.snapshot();
                let Some(row) = resolve_property(&snapshot, frontmatter_range, address) else {
                    return;
                };
                if !matches!(row.value, FrontmatterValue::Flag(flag) if flag == checked) {
                    return;
                }
                let span = row.value_span;
                note.replace([(
                    MultiBufferOffset(span.start)..MultiBufferOffset(span.end),
                    written_value(&checked.to_string(), &(!checked).to_string()),
                )]);
            });
            if changed.is_ok() {
                leave_formula_cursor(editor, cx);
            }
        })
        .log_err();
}

fn editable_values(source: &str) -> impl DoubleEndedIterator<Item = FrontmatterProperty> {
    parse_frontmatter_properties(source)
        .into_iter()
        .filter(|property| matches!(property.value, FrontmatterValue::Scalar(_)))
}

pub(super) fn value_at(
    snapshot: &MultiBufferSnapshot,
    range: &Range<Anchor>,
    at: MultiBufferOffset,
) -> Option<PropertyAddress> {
    let (start, source) = card_source(snapshot, range)?;
    let at = at.0.checked_sub(start)?;
    editable_values(&source)
        .find(|row| row.value_span.start <= at && at <= row.value_span.end)
        .map(|row| row.address())
}

/// Compare with the start of the field in the current text. A new name
/// starts before its own value, so Backtab skips that whole line.
fn adjacent_value(
    snapshot: &MultiBufferSnapshot,
    range: &Range<Anchor>,
    at: Anchor,
    backwards: bool,
) -> Option<PropertyAddress> {
    let (start, source) = card_source(snapshot, range)?;
    let at = at.to_offset(snapshot).0.checked_sub(start)?;
    let mut fields = editable_values(&source);
    let next = if backwards {
        fields.rfind(|property| property.value_span.start < at)
    } else {
        fields.find(|property| property.value_span.start > at)
    };
    next.map(|property| property.address())
}

/// The field and its source must start with the same words.
pub(super) fn start_property_edit(
    weak_editor: WeakEntity<Editor>,
    frontmatter_range: Range<Anchor>,
    key: Option<PropertyAddress>,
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
    let (target, span, words) = if let Some(address) = key {
        let Some((span, words)) =
            resolve_property_value_span(&snapshot, &frontmatter_range, &address)
        else {
            return;
        };
        (PropertyEditTarget::Value { key: address.key }, span, words)
    } else {
        let Some((start, source)) = card_source(&snapshot, &frontmatter_range) else {
            return;
        };
        let Some(block) = card_block(&source).filter(|block| !block.toml) else {
            return;
        };
        let at = MultiBufferOffset(start + block.body.end);
        (PropertyEditTarget::NewKey, at..at, String::new())
    };
    let source = field_source::FieldSource::new(&snapshot, span);
    let property_editor = cx.new(|cx| {
        let mut editor = Editor::single_line(window, cx);
        editor.set_text_style_refinement(TextStyleRefinement {
            font_size: Some(TEXT_SIZE.into()),
            ..Default::default()
        });
        if target == PropertyEditTarget::NewKey {
            editor.set_placeholder_text("Property name", window, cx);
        } else {
            fill_field(&mut editor, &words, window, cx);
        }
        editor
    });
    let mut subscriptions = main_editor.update(cx, |editor, cx| {
        field_source::watch(
            editor,
            &property_editor,
            frontmatter_range.start,
            window,
            cx,
        )
    });

    property_editor.update(cx, |editor, _| {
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
                    return left.key.as_deref().map(Into::into);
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
                    start_property_edit(
                        weak_editor.clone(),
                        range.clone(),
                        Some(key.as_str().into()),
                        window,
                        cx,
                    );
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
        invalidate_height(editor);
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
    let (start, mut source) = card_source(&snapshot, &active.frontmatter_range).unwrap_or_default();
    let block = card_block(&source).filter(|block| !block.toml);
    let replacement = match &active.target {
        PropertyEditTarget::Value { key } => {
            match active.value(&snapshot, key) {
                Some((current, words)) if current == span => {
                    if field == words {
                        return Ok(field_source::Written::Already);
                    }
                }
                _ => blocked = Some(field_source::Refusal::Changed),
            }
            written_value(&active.source.original, &field)
        }
        PropertyEditTarget::NewKey => {
            let key = field_source::name(&field);
            if field_source::new_key(&active.source.text) == Some(key.as_str()) {
                return Ok(field_source::Written::Already);
            }
            if !block.as_ref().is_some_and(|block| {
                start + block.body.start <= span.start.0 && start + block.body.end == span.end.0
            }) {
                blocked = Some(field_source::Refusal::Changed);
            }
            if key.is_empty()
                || parse_frontmatter_properties(&source)
                    .iter()
                    .any(|property| {
                        property.key == key && start + property.value_span.start < span.start.0
                    })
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
    if blocked.is_none()
        && let Some(block) = block
    {
        let readable = |s: &str| serde_yaml::from_str::<serde_yaml::Value>(s).is_ok();
        if readable(&source[block.body]) {
            source.replace_range(span.start.0 - start..span.end.0 - start, &replacement);
            if !card_block(&source).is_some_and(|after| readable(&source[after.body])) {
                blocked = Some(field_source::Refusal::InvalidProperties);
            }
        }
    }
    active.source.write(buffer, span, replacement, blocked, cx)
}

pub(super) fn render_frontmatter_block(
    editor: WeakEntity<Editor>,
    range: Range<Anchor>,
    source: String,
) -> RenderBlock {
    let can_add = card_block(&source).is_some_and(|block| !block.toml);
    let properties = Arc::new(parse_frontmatter_properties(&source));

    Arc::new(move |block_cx| {
        let colors = block_cx.app.theme().colors().clone();
        let room = TextRoom::of(0, block_cx);
        let key_width = rems(9.)
            .to_pixels(block_cx.window.rem_size())
            .min(room.width * 0.4);
        let is_read = reading::is_read(&editor, block_cx.app);

        // The single-line editor mounted in the row being edited, if any.
        let (active, selected) = if let Some(entity) = editor.upgrade() {
            let editor_ref = entity.read(block_cx.app);
            let snapshot = editor_ref
                .buffer()
                .read(block_cx.app)
                .snapshot(block_cx.app);
            let active = editor_ref
                .addon::<LivePreviewAddon>()
                .and_then(LivePreviewAddon::open_property)
                .filter(|active| {
                    !field_source::leaving_new_key(active, block_cx.window, block_cx.app)
                })
                .filter(|active| {
                    active.frontmatter_range.start.to_offset(&snapshot)
                        == range.start.to_offset(&snapshot)
                })
                .map(|active| {
                    (
                        active.target.clone(),
                        active.editor.clone(),
                        active.source.text.clone(),
                        active.start(&snapshot),
                    )
                });
            // The editor paints its selection behind this opaque card. A partial selection
            // of the opening delimiter does not include the card.
            let selected = !is_read
                && active.is_none()
                && editor_ref
                    .selections
                    .disjoint_anchors()
                    .iter()
                    .chain(editor_ref.selections.pending_anchor())
                    .any(|selection| {
                        selection.start.to_offset(&snapshot) <= range.start.to_offset(&snapshot)
                            && selection.end.to_offset(&snapshot) >= range.end.to_offset(&snapshot)
                    });
            (active, selected)
        } else {
            (None, false)
        };
        let background = if selected {
            colors
                .editor_background
                .blend(block_cx.app.theme().players().local().selection)
        } else {
            colors.editor_background
        };

        let reveal_source = |address: Option<PropertyAddress>| {
            let weak = editor.clone();
            let reveal_range = range.clone();
            move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
                let Some(note) = weak
                    .upgrade()
                    .filter(|note| field_source::begin(note, reveal_range.end, cx))
                else {
                    return;
                };
                note.update(cx, |editor, cx| {
                    let snapshot = editor.buffer().read(cx).snapshot(cx);
                    let at = if let Some(address) = &address {
                        let Some(row) = resolve_property(&snapshot, &reveal_range, address) else {
                            return;
                        };
                        row.value_start
                    } else {
                        let Some((start, source)) = card_source(&snapshot, &reveal_range) else {
                            return;
                        };
                        let Some(block) = card_block(&source) else {
                            return;
                        };
                        start + block.body.start
                    };
                    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                        addon.source_revealed = Some(reveal_range.clone());
                    }
                    field_source::put_cursor(editor, MultiBufferOffset(at), window, cx);
                    window.focus(&editor.focus_handle(cx), cx);
                });
            }
        };

        let source_button = div()
            .id("mdlp-frontmatter-source")
            .debug_selector(|| "mdlp-frontmatter-source".into())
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
            .on_page_click(reveal_source(None));

        let mut table = v_flex();

        for (index, property) in properties.iter().enumerate() {
            // The new line is already in the file. Show its name only once, in the field.
            if let Some((PropertyEditTarget::NewKey, _, written, _)) = &active
                && field_source::new_key(written) == Some(property.key.as_str())
            {
                continue;
            }
            let active_value_editor = match &active {
                Some((PropertyEditTarget::Value { key }, field, _, Some(at)))
                    if *key == property.key && *at == property.value_span.start =>
                {
                    Some(field.clone())
                }
                _ => None,
            };

            let editable = matches!(property.value, FrontmatterValue::Scalar(_));
            let handle_press = active_value_editor.is_none()
                && !matches!(property.value, FrontmatterValue::Flag(_));
            let words = |words: AnyElement| {
                div()
                    .debug_selector(move || format!("mdlp-property-words-{index}"))
                    .child(words)
            };
            let value_element: AnyElement = if let Some(active_editor) = active_value_editor {
                div()
                    .w_full()
                    .px_1()
                    .child(words(page::placed_field(&editor, active_editor, block_cx)))
                    .into_any_element()
            } else {
                match &property.value {
                    FrontmatterValue::List(items) | FrontmatterValue::Mapping(items) => h_flex()
                        .id(("mdlp-property-list", index))
                        .debug_selector(|| "mdlp-property-list".into())
                        .flex_wrap()
                        .gap_1()
                        .cursor_pointer()
                        .tooltip(ui::Tooltip::text("Edit in source"))
                        .children(items.iter().map(|item| {
                            div()
                                .px_1p5()
                                .rounded_md()
                                .bg(colors.element_background)
                                .child(SharedString::from(item.clone()))
                        }))
                        .into_any_element(),
                    FrontmatterValue::Source(text) => div()
                        .text_color(colors.text_muted)
                        .child(SharedString::from(format!("{text} · Edit in source")))
                        .into_any_element(),
                    FrontmatterValue::Flag(checked) => {
                        let checked = *checked;
                        let address = property.address();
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
                        .style(ToggleStyle::Custom(colors.text_muted))
                        .on_click_ext(move |_, click, _, cx| {
                            cx.stop_propagation();
                            if !ended_where_it_began(click) {
                                return;
                            }
                            set_property_value(&weak, &toggle_range, &address, checked, cx);
                        })
                        .into_any_element()
                    }
                    FrontmatterValue::Scalar(text) => div()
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
                        .into_any_element(),
                }
            };

            table = table.child(
                h_flex()
                    .relative()
                    .items_stretch()
                    .id(("mdlp-property-row", index))
                    .when(handle_press, |row| {
                        let address = property.address();
                        if !editable {
                            return row
                                .cursor_pointer()
                                .on_page_click(reveal_source(Some(address)));
                        }
                        let weak = editor.clone();
                        let card = range.clone();
                        row.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            cx.stop_propagation();
                            start_property_edit(
                                weak.clone(),
                                card.clone(),
                                Some(address.clone()),
                                window,
                                cx,
                            );
                        })
                    })
                    .children(page::table_row_place(
                        &editor,
                        index,
                        block_cx.block_id,
                        block_cx.app,
                    ))
                    .child(
                        div()
                            .w(key_width)
                            .flex_shrink_0()
                            .min_w_0()
                            .px_2()
                            .py_1()
                            .border_l_1()
                            .border_r_1()
                            .border_b_1()
                            .when(index == 0, |this| this.border_t_1())
                            .border_color(colors.border_variant)
                            .when(!selected, |this| {
                                this.bg(colors.elevated_surface_background)
                            })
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
            if let Some((PropertyEditTarget::NewKey, active_editor, ..)) = &active {
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .child(
                        Icon::new(IconName::Plus)
                            .size(IconSize::XSmall)
                            .color(Color::Muted),
                    )
                    .child(div().w_full().child(page::placed_field(
                        &editor,
                        active_editor.clone(),
                        block_cx,
                    )))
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
                    .on_page_click(move |_, window, cx| {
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
                    // Hide the cursor that the editor paints under the card.
                    .when(!is_read, |this| this.pt(gpui::px(14.)).bg(background))
                    .gap_1()
                    .text_size(TEXT_SIZE)
                    .child(
                        h_flex()
                            .relative()
                            .items_start()
                            .child(table.flex_grow(1.).min_w_0())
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
                            || can_add
                                && editor.upgrade().is_some_and(|editor| {
                                    refusal(editor.read(block_cx.app), Asks::Field, block_cx.app)
                                        .is_none()
                                }),
                        |this| this.child(add_property),
                    ),
            )
            .into_any_element()
    })
}
