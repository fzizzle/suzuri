//! What stands in a line in place of hidden marks.

use crate::{
    LivePreviewAddon, LivePreviewFoldTag, PageClick as _,
    aim::DrawnFormula,
    blocks::apply_decorations,
    callout_block::{callout_parent, range_in_callout_parent},
    cell_steps, cell_text,
    field_source::Asks,
    formulas::{
        InlineMathLayout, MathCache, MathEntry, MathKey, at_editor_font_size, math_source_fallback,
    },
    leave_formula_cursor, line_break,
    links::open_link,
    markers::{InlineKind, InlineMarker},
    note_style::note_font,
    number_check, page_layer,
    reading::{self, page::Look},
};
use collections::HashSet;
use editor::{
    DisplayPoint, Editor, FoldPlaceholder, SelectionEffects,
    actions::{DeleteToNextWordEnd, DeleteToPreviousWordStart},
    display_map::{DisplaySnapshot, ToDisplayPoint as _},
    movement,
};
use gpui::{Action, App, Context, Empty, MouseButton, SharedString, WeakEntity};
use language::{Bias, SelectionGoal};
use multi_buffer::{Anchor, MultiBufferOffset, ToOffset as _};
use std::{any::TypeId, ops::Range, sync::Arc};
use ui::{Checkbox, prelude::*};
use util::ResultExt as _;

/// Sessions saved before concealment folds were excluded from persistence
/// restore them as plain `⋯` folds this addon does not own; remove any
/// untagged fold that sits exactly on a marker range.
pub(super) fn remove_stale_restored_folds(editor: &mut Editor, cx: &mut Context<Editor>) {
    let Some(markers) = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.markers.clone())
    else {
        return;
    };
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let marker_offsets: HashSet<(usize, usize)> = markers
        .inline
        .iter()
        .map(|marker| {
            (
                marker.range.start.to_offset(&snapshot).0,
                marker.range.end.to_offset(&snapshot).0,
            )
        })
        .collect();

    let display_snapshot = editor.display_snapshot(cx);
    let stale: Vec<Range<MultiBufferOffset>> = display_snapshot
        .folds_in_range(MultiBufferOffset(0)..snapshot.len())
        .filter(|fold| fold.placeholder.type_tag.is_none())
        .filter_map(|fold| {
            let start = fold.range.start.to_offset(&snapshot);
            let end = fold.range.end.to_offset(&snapshot);
            marker_offsets
                .contains(&(start.0, end.0))
                .then_some(start..end)
        })
        .collect();
    if !stale.is_empty() {
        editor.unfold_ranges(&stale, false, false, cx);
    }
}

/// Where the first folded part begins that `place` is in or goes over. To the editor a cursor in one
/// stands for all of the part, which the next letter would replace.
fn part_around(
    place: Range<MultiBufferOffset>,
    map: &DisplaySnapshot,
) -> Option<MultiBufferOffset> {
    let buffer = map.buffer_snapshot();
    map.folds_in_range(place.clone())
        .filter(|fold| fold.placeholder.type_tag.is_none())
        .map(|fold| fold.range.start.to_offset(buffer)..fold.range.end.to_offset(buffer))
        .filter(|part| part.start < place.end && place.start < part.end)
        .map(|part| part.start)
        .min()
}

/// How far a command deletes from an empty cursor. To the editor the dots of a folded part are one
/// character, and all of the part would go with them.
fn deletes_to(command: &dyn Action, map: &DisplaySnapshot, at: DisplayPoint) -> DisplayPoint {
    match command.name() {
        "editor::Backspace" => movement::left(map, at),
        "editor::Delete" => movement::right(map, at),
        "editor::DeleteToPreviousWordStart" => {
            let ignore_newlines = command
                .as_any()
                .downcast_ref::<DeleteToPreviousWordStart>()
                .is_some_and(|action| action.ignore_newlines);
            if ignore_newlines {
                movement::previous_word_start(map, at, true)
            } else {
                movement::previous_word_start_or_newline(map, at)
            }
        }
        "editor::DeleteToPreviousSubwordStart" => movement::previous_word_start_or_newline(map, at),
        "editor::DeleteToNextWordEnd" => {
            let ignore_newlines = command
                .as_any()
                .downcast_ref::<DeleteToNextWordEnd>()
                .is_some_and(|action| action.ignore_newlines);
            if ignore_newlines {
                movement::next_word_end(map, at, true)
            } else {
                movement::next_word_end_or_newline(map, at)
            }
        }
        "editor::DeleteToNextSubwordEnd" => movement::next_word_end_or_newline(map, at),
        "editor::DeleteToBeginningOfLine" => movement::line_beginning(map, at),
        "editor::DeleteToEndOfLine" | "editor::CutToEndOfLine" | "editor::KillRingCut" => {
            movement::line_end(map, at, false)
        }
        _ => at,
    }
}

/// Before something is written at the cursors, or `command` deletes from them.
pub(super) fn open_at_cursors(
    editor: &mut Editor,
    command: Option<&dyn Action>,
    cx: &mut Context<Editor>,
) {
    let map = editor.display_snapshot(cx);
    let selections = editor.selections.disjoint_anchors().iter();
    let folded = selections
        .map(|selection| selection.map(|anchor| anchor.to_offset(&map)).range())
        .filter(|cursor| cursor.is_empty())
        .map(|Range { start: at, .. }| {
            let to = command.map_or(at, |command| {
                deletes_to(command, &map, at.to_display_point(&map)).to_offset(&map, Bias::Left)
            });
            at.min(to)..at.max(to)
        })
        .filter(|place| part_around(place.clone(), &map).is_some())
        .collect::<Vec<_>>();
    if !folded.is_empty() {
        editor.unfold_ranges(&folded, true, false, cx);
        // Unfolding takes away the widgets in its way.
        apply_decorations(editor, cx);
    }
}

/// Before a part is moved or copied as the one line that it is: its cursor goes to that line.
pub(super) fn leave_at_cursors(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let map = editor.display_snapshot(cx);
    let selections = editor.selections.disjoint_anchors().iter();
    let mut selections = selections
        .map(|selection| selection.map(|anchor| anchor.to_offset(&map)))
        .collect::<Vec<_>>();
    let mut is_moved = false;
    for selection in &mut selections {
        if selection.is_empty()
            && let Some(start) = part_around(selection.range(), &map)
        {
            selection.collapse_to(start, SelectionGoal::None);
            is_moved = true;
        }
    }
    if is_moved {
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |all| {
            all.select(selections)
        });
    }
}

/// Chunks carry their character positions in a `u128` bitmap, so the tab map
/// assumes no chunk exceeds 128 bytes. A placeholder is emitted as a single
/// chunk, so a label longer than that must be cut down (at a character
/// boundary) before it becomes display text; the rendered element still
/// shows the full label, and the measured width replaces this text's width
/// after the first layout.
fn placeholder_display_text(label: &SharedString) -> SharedString {
    const MAX_CHUNK_BYTES: usize = 128;
    if label.len() <= MAX_CHUNK_BYTES {
        label.clone()
    } else {
        label[..label.floor_char_boundary(MAX_CHUNK_BYTES)]
            .to_string()
            .into()
    }
}

/// An answer that was kept (`suzuri_asked`) has a long name for the file, and a short one on the
/// page.
pub(super) fn footnote_name(label: &str) -> SharedString {
    match label.strip_prefix("sz-ask-") {
        Some(number) => format!("?{number}").into(),
        None => label.to_string().into(),
    }
}

pub(super) fn fold_placeholder(
    marker: &InlineMarker,
    look: Look,
    is_marked: bool,
    is_struck: bool,
    is_missing: bool,
    editor: WeakEntity<Editor>,
) -> FoldPlaceholder {
    // Pure hides collapse to zero-width text; bullets and checkboxes keep the
    // default placeholder text, whose visual is replaced by the rendered
    // element at its measured width.
    let collapsed_text = match &marker.kind {
        InlineKind::Hide { .. } | InlineKind::LineBreak { .. } => {
            Some(SharedString::new_static(""))
        }
        // The label stands in for the link in the display text, so soft
        // wrapping and the cursor's column math see the width that is drawn.
        InlineKind::Link { label, .. } => Some(placeholder_display_text(label)),
        InlineKind::Citation { rendered } => Some(placeholder_display_text(rendered)),
        InlineKind::Bullet
        | InlineKind::Checkbox { .. }
        | InlineKind::Footnote { .. }
        | InlineKind::Math { .. } => None,
    };
    if let InlineKind::LineBreak { breaks, .. } = marker.kind {
        return line_break::hidden_placeholder(breaks);
    }
    let render: Arc<dyn Send + Sync + Fn(_, _, &mut App) -> gpui::AnyElement> = match &marker.kind {
        InlineKind::Hide { .. } | InlineKind::LineBreak { .. } => {
            Arc::new(|_, _, _| Empty.into_any_element())
        }
        InlineKind::Bullet => Arc::new(|_, _, _| {
            at_editor_font_size(|font_size, cx| {
                div()
                    .font(note_font(cx))
                    .text_size(font_size)
                    .text_color(cx.theme().colors().text)
                    .child("•")
                    .into_any_element()
            })
            .into_any_element()
        }),
        InlineKind::Checkbox {
            checked,
            marker_range,
        } => {
            let checked = *checked;
            let marker_range = marker_range.clone();
            Arc::new(move |fold_id, _, cx| {
                let editor = editor.clone();
                let marker_range = marker_range.clone();
                let colors = cx.theme().colors();
                let frame = colors.text_muted;
                let fill = if checked {
                    colors.element_background
                } else {
                    gpui::transparent_black()
                };
                // Toggling is the checkbox's job, so it claims the press
                // instead of letting the editor place the cursor on the
                // marker: that would reveal the source, drop this element,
                // and lose the click before it could fire.
                //
                // Keep the box at a fixed pixel size inside the fixed
                // container so a larger UI font size never pushes its left
                // border past the edge of a callout body, and draw its border
                // in muted text colour so empty boxes remain visible on light
                // pages where theme borders are faint.
                h_flex()
                    .id(fold_id)
                    .debug_selector(move || {
                        format!("mdlp-task-{}", if checked { "done" } else { "open" })
                    })
                    .size(Checkbox::container_size())
                    .justify_center()
                    .cursor_pointer()
                    .on_page_click(move |_, _, cx| {
                        toggle_task_marker(&editor, &marker_range, checked, cx);
                    })
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .justify_center()
                            .items_center()
                            .size(gpui::px(16.))
                            .rounded_xs()
                            .bg(fill)
                            .border_1()
                            .border_color(frame)
                            .hover(move |this| this.border_color(frame.alpha(0.7)))
                            .when(checked, |this| {
                                this.child(
                                    gpui::svg()
                                        .path(IconName::Check.path())
                                        .size(gpui::px(14.))
                                        .flex_none()
                                        .text_color(colors.text_accent),
                                )
                            }),
                    )
                    .into_any_element()
            })
        }
        InlineKind::Link { destination, label } => {
            let destination = destination.clone();
            let label = label.clone();
            Arc::new(move |fold_id, _, _| {
                let editor = editor.clone();
                let destination = destination.clone();
                let label = label.clone();
                at_editor_font_size(move |font_size, cx| {
                    let colors = cx.theme().colors();
                    let words = div()
                        .when(is_struck, |this| {
                            let name = label.clone();
                            this.debug_selector(move || format!("mdlp-struck-{name}"))
                                .text_color(colors.text_muted)
                                .line_through()
                        })
                        .child(label);
                    div()
                        .id(fold_id)
                        .debug_selector(move || {
                            if is_missing {
                                "mdlp-missing-link".into()
                            } else {
                                "mdlp-link".into()
                            }
                        })
                        .cursor_pointer()
                        .font(look.font(cx))
                        .text_size(font_size)
                        // The colour of a link promises that it leads somewhere.
                        .text_color(if is_missing {
                            colors.text_muted
                        } else {
                            colors.text_accent
                        })
                        .when(look.is_reading(), |this| this.underline())
                        .hover(|style| style.underline())
                        .child(words)
                        .on_page_click(move |_, window, cx| {
                            open_link(&editor, &destination, window, cx);
                        })
                        .into_any_element()
                })
                .into_any_element()
            })
        }
        InlineKind::Citation { rendered } => {
            let rendered = rendered.clone();
            Arc::new(move |_, _, _| {
                let rendered = rendered.clone();
                at_editor_font_size(move |font_size, cx| {
                    let colors = cx.theme().colors();
                    // The same chip the key carries in source, so a rendered
                    // citation and a revealed one read as the same object.
                    div()
                        .font(look.font(cx))
                        .text_size(font_size)
                        .text_color(if is_struck {
                            colors.text_muted
                        } else {
                            colors.text
                        })
                        .when(is_struck, |this| this.line_through())
                        .bg(colors.editor_document_highlight_read_background)
                        .rounded_sm()
                        .child(rendered)
                        .into_any_element()
                })
                .into_any_element()
            })
        }
        InlineKind::Footnote { label, .. } => {
            let label = footnote_name(label);
            Arc::new(move |_, _, _| {
                let label = label.clone();
                at_editor_font_size(move |font_size, cx| {
                    // The editor centers an inline element in the line, so the
                    // only way to raise a marker above the baseline is to pad it
                    // asymmetrically: bottom padding of 2d shifts it up by d.
                    let raise = font_size * 0.3;
                    div()
                        .pb(raise * 2.0)
                        .font(look.font(cx))
                        .text_size(font_size * 0.75)
                        .text_color(cx.theme().colors().text_accent)
                        .child(label)
                        .into_any_element()
                })
                .into_any_element()
            })
        }
        InlineKind::Math { source, style } => {
            let source = source.clone();
            let style = *style;
            let range = marker.range.clone();
            Arc::new(move |fold_id: editor::display_map::FoldId, _, cx| {
                let source = source.clone();
                let editor = editor.clone();
                let range = range.clone();
                let is_read = reading::is_read(&editor, cx);
                let is_quiet =
                    is_struck || is_read && reading::book::is_quiet(&editor, &range.start, cx);
                let (text_color, lit) = page_layer::formula_color(&editor, &range, is_quiet, cx);
                at_editor_font_size(move |font_size, cx| {
                    let key = MathKey {
                        source: source.clone(),
                        style,
                    };
                    let drawn = match cx
                        .try_global::<MathCache>()
                        .and_then(|cache| cache.entries.get(&key))
                    {
                        Some(MathEntry::Ready {
                            ink,
                            baseline_fraction,
                            width_em,
                            height_em,
                            number_mismatch,
                            unknown,
                            ..
                        }) => {
                            let layout = InlineMathLayout::new(
                                *baseline_fraction,
                                *width_em,
                                *height_em,
                                font_size,
                                look,
                                cx,
                            );
                            let formula = DrawnFormula::new(key.clone(), *width_em, *height_em);
                            let selector = formula.selector();
                            div()
                                .relative()
                                .h(layout.element_height())
                                .w(layout.width)
                                .pt(layout.pad_top)
                                .pb(layout.pad_bottom)
                                .on_children_prepainted(formula.follow())
                                .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                                    formula.aim(&editor, &range, event, window, cx)
                                })
                                .child(
                                    match &lit {
                                        Some(part) => {
                                            let lit = cx.theme().colors().text_accent;
                                            ink.element_with(part, text_color, lit, cx)
                                        }
                                        None => ink.element(text_color, cx),
                                    }
                                    .debug_selector(selector)
                                    .h(layout.height)
                                    .w(layout.width),
                                )
                                .when(is_struck, |this| {
                                    let name = source.clone();
                                    this.child(
                                        div()
                                            .debug_selector(move || format!("mdlp-struck-{name}"))
                                            .absolute()
                                            .top(layout.strike)
                                            .left_0()
                                            .w_full()
                                            .h(gpui::px(1.))
                                            .bg(text_color),
                                    )
                                })
                                .children(number_check::unknown_word(
                                    fold_id,
                                    unknown.as_ref().filter(|_| !is_read),
                                    layout.pad_top + layout.height,
                                ))
                                .children(number_check::mismatch_line(
                                    fold_id,
                                    number_mismatch.as_ref().filter(|_| !is_read),
                                    layout.pad_top + layout.height,
                                    cx,
                                ))
                                .into_any_element()
                        }
                        // While a render is in flight — and permanently for a
                        // formula that does not parse — fall back to the LaTeX
                        // source, so the text never disappears out from under
                        // the user.
                        entry => math_source_fallback(fold_id, source, entry, font_size, look, cx),
                    };
                    if !is_marked {
                        return drawn;
                    }
                    // The editor lays this out in the height of its row, which a fraction further
                    // on can have made taller. The words beside it are marked as high.
                    h_flex()
                        .h_full()
                        .bg(cell_text::mark_background(cx))
                        .child(div().flex_none().child(drawn))
                        .into_any_element()
                })
                .into_any_element()
            })
        }
    };
    FoldPlaceholder {
        render,
        constrain_width: false,
        merge_adjacent: false,
        type_tag: Some(TypeId::of::<LivePreviewFoldTag>()),
        collapsed_text,
        ..FoldPlaceholder::default()
    }
}

/// Distinct from every [`marker_content_key`], which are small integers or
/// hashes of a label.
pub(super) const SOFT_BREAK_CONTENT_KEY: u64 = u64::MAX;

/// The single space a joined line break is drawn as.
pub(super) fn soft_break_placeholder(look: Look) -> FoldPlaceholder {
    FoldPlaceholder {
        render: Arc::new(move |_, _, _| {
            at_editor_font_size(move |font_size, cx| {
                div()
                    .font(look.font(cx))
                    .text_size(font_size)
                    .child(" ")
                    .into_any_element()
            })
            .into_any_element()
        }),
        constrain_width: false,
        merge_adjacent: false,
        type_tag: Some(TypeId::of::<LivePreviewFoldTag>()),
        collapsed_text: Some(SharedString::new_static(" ")),
        ..FoldPlaceholder::default()
    }
}

pub(super) fn hidden_placeholder() -> FoldPlaceholder {
    FoldPlaceholder {
        render: Arc::new(|_, _, _| Empty.into_any_element()),
        constrain_width: false,
        merge_adjacent: false,
        type_tag: Some(TypeId::of::<LivePreviewFoldTag>()),
        collapsed_text: Some(SharedString::new_static("")),
        ..FoldPlaceholder::default()
    }
}

pub(super) fn marker_content_key(kind: &InlineKind) -> u64 {
    match kind {
        InlineKind::Hide { .. } => 0,
        InlineKind::LineBreak { breaks: true, .. } => line_break::BREAKS_CONTENT_KEY,
        InlineKind::LineBreak { breaks: false, .. } => line_break::HIDDEN_CONTENT_KEY,
        InlineKind::Bullet => 1,
        InlineKind::Checkbox { checked, .. } => 2 + u64::from(*checked),
        // The label is what the placeholder draws, so a `[^1]` edited into
        // `[^2]` over an unchanged range must not reuse the old concealment.
        InlineKind::Footnote { label, .. } => {
            use std::hash::{Hash as _, Hasher as _};
            let mut hasher = collections::FxHasher::default();
            label.hash(&mut hasher);
            4 + hasher.finish()
        }
        // A style change re-renders every group over unchanged ranges.
        InlineKind::Citation { rendered } => {
            use std::hash::{Hash as _, Hasher as _};
            let mut hasher = collections::FxHasher::default();
            rendered.hash(&mut hasher);
            6 + hasher.finish()
        }
        // Both take part: the label is what is drawn, the destination is
        // what a click opens, and either can change over an unchanged range.
        InlineKind::Link { destination, label } => {
            use std::hash::{Hash as _, Hasher as _};
            let mut hasher = collections::FxHasher::default();
            destination.hash(&mut hasher);
            label.hash(&mut hasher);
            4 + hasher.finish()
        }
        // Editing a formula changes what its placeholder must draw even though
        // its range is unchanged, so the source has to take part in the key or
        // the concealment is reused with a stale image.
        InlineKind::Math { source, style } => {
            use std::hash::{Hash as _, Hasher as _};
            let mut hasher = collections::FxHasher::default();
            source.hash(&mut hasher);
            style.hash(&mut hasher);
            // Keep clear of the discriminants above. Footnotes hash into the
            // same space; the differing seed text makes a collision no more
            // likely than between two formulas.
            4 + hasher.finish()
        }
    }
}

pub(super) fn toggle_task_marker(
    editor: &WeakEntity<Editor>,
    marker_range: &Range<Anchor>,
    currently_checked: bool,
    cx: &mut App,
) {
    if let Some(parent) = callout_parent(editor, cx) {
        // An embed's text lives in another file, so toggling a checkbox inside
        // it (or inside a callout within it) must never edit the host note.
        if !parent.edits_parent() {
            return;
        }
        if let Some((parent_editor, range)) = range_in_callout_parent(editor, marker_range, cx) {
            toggle_task_marker(&parent_editor, &range, currently_checked, cx);
        }
        return;
    }
    editor
        .update(cx, |editor, cx| {
            let changed = cell_steps::change_note(editor, Asks::Tick, cx, |note| {
                let snapshot = note.snapshot();
                let range =
                    marker_range.start.to_offset(&snapshot)..marker_range.end.to_offset(&snapshot);
                let existing: String = snapshot.text_for_range(range.clone()).collect();
                let expected = if currently_checked { "[x]" } else { "[ ]" };
                if existing.eq_ignore_ascii_case(expected) {
                    let replacement = if currently_checked { "[ ]" } else { "[x]" };
                    note.replace([(range, replacement)]);
                }
            });
            if changed.is_ok() {
                leave_formula_cursor(editor, cx);
            }
        })
        .log_err();
}
