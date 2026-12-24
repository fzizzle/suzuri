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

use crate::{
    AskMeLater, BlockRenderKind, InlineKind, LinkDestination, LivePreviewAddon, MARKDOWN,
    MarkerSet, OpenIn, ToggleSheet, ask_again, open_link_in, reading,
};

/// What was clicked.
enum Thing {
    Link(LinkDestination),
    Formula(SharedString),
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
    if !is_body {
        let is_selected = editor
            .selections
            .all::<MultiBufferOffset>(&map)
            .iter()
            .any(|selection| (selection.start..selection.end).contains(&offset));
        if !is_selected {
            // What the menu does is done at the cursor.
            editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
                selections.select_ranges([offset..offset]);
            });
        }
    }

    let is_read = reading::is_reading(editor);
    let can_cover = markers.is_some();
    let can_ask = ask_again::line_to_ask_about(editor, cx).is_some();
    let weak_editor = cx.weak_entity();
    let focus_handle = editor.focus_handle(cx);
    Some(ContextMenu::build(window, cx, move |menu, _, _| {
        let menu = menu
            .context(focus_handle)
            .when(!is_body && !is_read, |menu| {
                menu.action("Cut", Box::new(Cut))
            })
            .when(!is_body, |menu| menu.action("Copy", Box::new(Copy)))
            .when(!is_body && !is_read, |menu| {
                menu.action("Paste", Box::new(Paste))
            });
        let has_things = !matches!(thing, Thing::Line) || can_cover || can_ask;
        let menu = menu.when(!is_body && has_things, |menu| menu.separator());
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
            Thing::Formula(source) => menu.entry("Copy LaTeX", None, move |_, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(source.trim().to_string()));
            }),
            Thing::Line => menu
                .when(can_cover, |menu| {
                    let label = if has_sheet {
                        "Uncover the Page"
                    } else {
                        "Cover the Page Below"
                    };
                    menu.action(label, Box::new(ToggleSheet))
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
        InlineKind::Math { source, .. } => Some(Thing::Formula(source.clone())),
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
                    BlockRenderKind::Math { source } => Some(Thing::Formula(source.clone().into())),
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
