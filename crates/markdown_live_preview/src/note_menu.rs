//! The right-click menu of a note. The editor's own is for code: definitions, references, calls.
//! This one has cut, copy and paste, and then what fits the thing under the mouse.

use std::ops::Range;

use editor::{
    DisplayPoint, Editor, SelectionEffects,
    actions::{Copy, Cut, Paste},
};
use gpui::{App, ClipboardItem, Context, Entity, Focusable as _, SharedString, Window};
use multi_buffer::{Anchor, MultiBufferOffset, MultiBufferSnapshot, ToOffset as _};
use text::Bias;
use ui::{ContextMenu, prelude::*};
use util::ResultExt as _;

use crate::{
    AskMeLater, BlockRenderKind, InlineKind, LinkDestination, LivePreviewAddon, MARKDOWN,
    MarkerSet, OpenIn, ToggleSheet, ask_again, open_link_in, reading, sheet,
};

/// What was clicked.
enum Thing {
    Link(LinkDestination),
    Formula {
        source: SharedString,
        /// Where it is written, with its `$$`, when it is not a part of a sentence.
        block: Option<Range<MultiBufferOffset>>,
    },
    Line,
}

/// `None` for an editor that is no note, which has the editor's own menu.
pub(crate) fn build(
    editor: &mut Editor,
    point: DisplayPoint,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> Option<Entity<ContextMenu>> {
    let is_markdown = editor
        .buffer()
        .read(cx)
        .as_singleton()?
        .read(cx)
        .language()
        .is_some_and(|language| language.name().as_ref() == MARKDOWN);
    if !is_markdown {
        return None;
    }
    let addon = editor.addon::<LivePreviewAddon>()?;
    let markers = addon.markers.clone();
    let has_sheet = addon.sheet.is_some();
    let is_body = addon.callout.is_some();
    // A cell of a notebook.
    if !is_body && !editor.mode().is_full() {
        return None;
    }

    let map = editor.display_snapshot(cx);
    let offset = point.to_offset(&map, Bias::Left);
    let thing = markers.as_ref().map_or(Thing::Line, |markers| {
        thing_at(markers, offset, map.buffer_snapshot())
    });
    // The text of a callout is a copy, whose cursor and selection are the note's.
    if is_body && matches!(thing, Thing::Line) {
        return None;
    }
    let is_selected = editor
        .selections
        .all::<MultiBufferOffset>(&map)
        .iter()
        .any(|selection| (selection.start..selection.end).contains(&offset));
    if !is_body && !is_selected {
        // What the menu does is done at the cursor.
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
            selections.select_ranges([offset..offset]);
        });
    }

    let is_read = reading::is_reading(editor);
    // On a page the cursor has no line to copy.
    let can_copy = !is_body && (!is_read || reading::has_selected_text(editor, cx));
    let can_cut = !is_body && !is_read;
    // Without a selection the line of the cursor would be cut, which is only the first `$$`.
    let formula = match &thing {
        Thing::Formula {
            block: Some(block), ..
        } if can_cut && !is_selected => Some(block.clone()),
        _ => None,
    };
    let formula_text = formula.clone().map(|range| {
        map.buffer_snapshot()
            .text_for_range(range)
            .collect::<String>()
    });
    let cursor = editor.selections.newest_anchor().head();
    let can_cover = has_sheet || sheet::sheet_below(editor, cursor, cx).is_some();
    let can_ask = ask_again::line_to_ask_about(editor, cx).is_some();
    let weak_editor = cx.weak_entity();
    let focus_handle = editor.focus_handle(cx);
    Some(ContextMenu::build(window, cx, move |menu, _, _| {
        let menu = menu.context(focus_handle.clone());
        let menu = match formula.zip(formula_text) {
            Some((range, text)) => {
                let editor = weak_editor.clone();
                menu.entry("Cut", Some(Box::new(Cut)), move |window, cx| {
                    editor
                        .update(cx, |editor, cx| {
                            let effects = SelectionEffects::no_scroll();
                            editor.change_selections(effects, window, cx, |selections| {
                                selections.select_ranges([range.clone()]);
                            });
                        })
                        .log_err();
                    window.focus(&focus_handle, cx);
                    window.dispatch_action(Box::new(Cut), cx);
                })
                .entry("Copy", Some(Box::new(Copy)), move |_, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                })
            }
            None => menu
                .when(can_cut, |menu| menu.action("Cut", Box::new(Cut)))
                .when(can_copy, |menu| menu.action("Copy", Box::new(Copy))),
        };
        let has_things = !matches!(thing, Thing::Line) || can_cover || can_ask;
        let menu = menu
            .when(can_cut, |menu| menu.action("Paste", Box::new(Paste)))
            .when(!can_copy && !has_things, |menu| {
                menu.action_disabled_when(true, "Copy", Box::new(Copy))
            });
        let menu = menu.when(can_copy && has_things, |menu| menu.separator());
        match thing {
            Thing::Link(destination) => {
                let can_open_beside = leads_to_a_file(&destination);
                let open = move |place: OpenIn| {
                    let editor = weak_editor.clone();
                    let destination = destination.clone();
                    move |window: &mut Window, cx: &mut App| {
                        open_link_in(place, &editor, &destination, window, cx)
                    }
                };
                menu.entry("Open", None, open(OpenIn::Place))
                    .when(can_open_beside, |menu| {
                        menu.entry("Open Beside", None, open(OpenIn::Beside))
                    })
            }
            Thing::Formula { source, .. } => menu.entry("Copy LaTeX", None, move |_, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(source.trim().to_string()));
            }),
            Thing::Line => menu
                .when(can_cover, |menu| {
                    let label = if has_sheet {
                        "Uncover the Page"
                    } else {
                        "Cover the Page Below"
                    };
                    // The command itself is first of all for a question that is asked again.
                    menu.entry(label, Some(Box::new(ToggleSheet)), move |window, cx| {
                        weak_editor
                            .update(cx, |editor, cx| sheet::toggle(editor, window, cx))
                            .log_err();
                    })
                })
                .when(can_ask, |menu| {
                    menu.action("Ask Me About This Line…", Box::new(AskMeLater))
                }),
        }
    }))
}

fn thing_at(
    markers: &MarkerSet,
    offset: MultiBufferOffset,
    snapshot: &MultiBufferSnapshot,
) -> Thing {
    let offsets =
        |range: &Range<Anchor>| range.start.to_offset(snapshot)..range.end.to_offset(snapshot);
    let drawn = |marker: &crate::InlineMarker| match &marker.kind {
        InlineKind::Link { destination, .. } => Some(Thing::Link(destination.clone())),
        InlineKind::Math { source, .. } => Some(Thing::Formula {
            source: source.clone(),
            block: None,
        }),
        _ => None,
    };
    // A click on the right half of what is drawn is at the end of its source.
    let around = |range: Range<MultiBufferOffset>| range.start <= offset && offset <= range.end;
    markers
        .inline
        .iter()
        .filter(|marker| offsets(&marker.range).contains(&offset))
        .find_map(drawn)
        .or_else(|| {
            markers
                .inline
                .iter()
                .filter(|marker| around(offsets(&marker.range)))
                .find_map(drawn)
        })
        .or_else(|| reading::link_in_text(markers, offset, snapshot).map(Thing::Link))
        .or_else(|| {
            markers
                .blocks
                .iter()
                .filter(|block| around(offsets(&block.range)))
                .find_map(|block| match &block.kind {
                    BlockRenderKind::Math { source } => Some(Thing::Formula {
                        source: source.clone().into(),
                        block: Some(offsets(&block.range)),
                    }),
                    _ => None,
                })
        })
        .unwrap_or(Thing::Line)
}

/// Whether a link leads out of this note and not to the web, so that what it opens can be put
/// beside it.
fn leads_to_a_file(destination: &LinkDestination) -> bool {
    let (LinkDestination::Wikilink(target) | LinkDestination::Markdown(target)) = destination;
    let target = target.trim();
    let is_address = target.contains("://") || target.starts_with("mailto:");
    !is_address && !target.starts_with('#') && !target.is_empty()
}
