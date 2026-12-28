//! Links on a page. Most are drawn as their label, which takes the click itself. The ones here
//! are drawn as text, or as a mark that has no click of its own.

use std::{ops::Range, rc::Rc};

use editor::{Editor, PageLink, SelectionEffects, scroll::Autoscroll};
use gpui::{App, Context, SharedString, WeakEntity, Window};
use multi_buffer::{
    Anchor, MultiBufferOffset, MultiBufferRow, MultiBufferSnapshot, ToOffset as _, ToPoint as _,
};
use text::Point;

use super::{is_or_will_be_read, place};
use crate::{
    LivePreviewAddon,
    callout_block::{note_editor, unfold_callouts_around},
    let_go::ended_where_it_began,
    links::open_link,
    markers::{InlineKind, LinkDestination, MarkerSet},
};

/// What the text at `offset` leads to.
pub(crate) fn link_at(
    addon: &LivePreviewAddon,
    offset: MultiBufferOffset,
    snapshot: &MultiBufferSnapshot,
) -> Option<PageLink> {
    let markers = addon.markers.as_ref().filter(|_| addon.reading.on)?;
    let line_start = Point::new(offset.to_point(snapshot).row, 0);
    let line = line_at(line_start, snapshot);
    // The pointer asks this wherever it goes.
    if !line.contains('[') && !line.contains("://") {
        return None;
    }

    let holds = |range: &Range<Anchor>| {
        (range.start.to_offset(snapshot)..range.end.to_offset(snapshot)).contains(&offset)
    };
    let footnote = markers.inline.iter().find_map(|marker| match &marker.kind {
        InlineKind::Footnote {
            label,
            is_definition: false,
        } if holds(&marker.range) => Some((marker.range.start, label.clone())),
        _ => None,
    });
    if let Some((start, label)) = footnote {
        return Some(when_free(start, move |editor, window, cx| {
            note_editor(editor, cx)
                .update(cx, |note, cx| go_to_footnote(note, &label, window, cx))
                .ok();
        }));
    }

    let (start, destination) = text_link(markers, offset, snapshot)?;
    Some(when_free(start, move |editor, window, cx| {
        open_link(editor, &destination, window, cx)
    }))
}

/// Where the link leads that is written as text at `offset`, not drawn as its label.
pub(crate) fn link_in_text(
    markers: &MarkerSet,
    offset: MultiBufferOffset,
    snapshot: &MultiBufferSnapshot,
) -> Option<LinkDestination> {
    text_link(markers, offset, snapshot).map(|(_, target)| target)
}

fn text_link(
    markers: &MarkerSet,
    offset: MultiBufferOffset,
    snapshot: &MultiBufferSnapshot,
) -> Option<(Anchor, LinkDestination)> {
    let holds = |range: &Range<Anchor>| {
        (range.start.to_offset(snapshot)..range.end.to_offset(snapshot)).contains(&offset)
    };
    let (start, destination) =
        if let Some(range) = markers.link_text.iter().find(|range| holds(range)) {
            let text: String = snapshot.text_for_range(range.clone()).collect();
            let row = range.end.to_point(snapshot).row;
            let end = Point::new(row, snapshot.line_len(MultiBufferRow(row)));
            let rest: String = snapshot
                .text_for_range(range.end.to_point(snapshot)..end)
                .collect();
            let before: String = snapshot
                .text_for_range(Point::new(row, 0)..range.start.to_point(snapshot))
                .collect();
            if rest.starts_with("]]")
                && let Some((_, target)) = before.rsplit_once("[[")
            {
                // Without another name for it, the text is the name.
                let target = target.strip_suffix('|').unwrap_or(&text).trim();
                return Some((
                    range.start,
                    LinkDestination::Wikilink(SharedString::from(target.to_string())),
                ));
            }
            (
                range.start,
                destination_after(&rest, &text, &markers.definitions)?,
            )
        } else if markers.code.iter().any(holds) {
            return None;
        } else {
            let place = offset.to_point(snapshot);
            let line = line_at(Point::new(place.row, 0), snapshot);
            let range = address_at(&line, place.column as usize)?;
            let start = snapshot.anchor_after(Point::new(place.row, range.start as u32));
            (start, line[range].to_owned())
        };
    Some((
        start,
        LinkDestination::Markdown(SharedString::from(destination)),
    ))
}

/// A link that is opened by a click, once the editor it was in can be asked again.
fn when_free(
    start: Anchor,
    open: impl Fn(&WeakEntity<Editor>, &mut Window, &mut App) + 'static,
) -> PageLink {
    let open = Rc::new(open);
    PageLink {
        start,
        open: Rc::new(move |_, click, window, cx| {
            if !ended_where_it_began(click) {
                return;
            }
            let editor = cx.weak_entity();
            let open = open.clone();
            window.defer(cx, move |window, cx| open(&editor, window, cx));
        }),
    }
}

fn line_at(start: Point, snapshot: &MultiBufferSnapshot) -> String {
    let end = Point::new(start.row, snapshot.line_len(MultiBufferRow(start.row)));
    snapshot.text_for_range(start..end).collect()
}

/// The destination of a link, from what follows its text.
fn destination_after(rest: &str, text: &str, definitions: &str) -> Option<String> {
    let rest = rest.strip_prefix(']')?;
    if let Some(inner) = rest.strip_prefix('(') {
        let inner = inner.trim_start();
        if let Some(bracketed) = inner.strip_prefix('<') {
            return Some(bracketed.split_once('>')?.0.to_string());
        }
        let mut open = 0;
        let end = inner.find(|character: char| {
            match character {
                '(' => open += 1,
                ')' if open == 0 => return true,
                ')' => open -= 1,
                _ => {}
            }
            character.is_whitespace()
        })?;
        return Some(inner[..end].to_string()).filter(|destination| !destination.is_empty());
    }
    let label = rest
        .strip_prefix('[')
        .and_then(|rest| Some(rest.split_once(']')?.0))
        .filter(|label| !label.is_empty())
        .unwrap_or(text);
    definitions.lines().find_map(|line| {
        let (defined, destination) = line.trim_start().strip_prefix('[')?.split_once("]:")?;
        if !defined.trim().eq_ignore_ascii_case(label.trim()) {
            return None;
        }
        let destination = destination.split_whitespace().next()?;
        Some(destination.trim_matches(['<', '>']).to_string())
    })
}

/// The web addresses written out in `text`.
fn addresses(text: &str) -> impl Iterator<Item = Range<usize>> {
    ["https://", "http://"].into_iter().flat_map(move |scheme| {
        text.match_indices(scheme).filter_map(move |(start, _)| {
            let address = text[start..]
                .split(|character: char| character.is_whitespace() || "<>\"|`".contains(character))
                .next()?
                .trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '*', '_']);
            (address.len() > scheme.len()).then(|| start..start + address.len())
        })
    })
}

/// The web address around byte `column` of `line`.
fn address_at(line: &str, column: usize) -> Option<Range<usize>> {
    addresses(line).find(|range| range.contains(&column))
}

/// What is drawn as a link on a page: the text of links, and web addresses as they are written.
pub(crate) fn link_text(markers: &MarkerSet, snapshot: &MultiBufferSnapshot) -> Vec<Range<Anchor>> {
    let mut links = markers.link_text.clone();
    let others = links
        .iter()
        .chain(&markers.code)
        .map(|range| range.start.to_offset(snapshot).0..range.end.to_offset(snapshot).0)
        .collect::<Vec<_>>();
    let text = snapshot.text();
    links.extend(
        addresses(&text)
            .filter(|address| {
                !others
                    .iter()
                    .any(|other| other.start < address.end && address.start < other.end)
            })
            .map(|address| {
                snapshot.anchor_after(MultiBufferOffset(address.start))
                    ..snapshot.anchor_before(MultiBufferOffset(address.end))
            }),
    );
    links.sort_by(|left, right| left.start.cmp(&right.start, snapshot));
    links
}

fn go_to_footnote(note: &mut Editor, label: &str, window: &mut Window, cx: &mut Context<Editor>) {
    let snapshot = note.buffer().read(cx).snapshot(cx);
    let definition = format!("[^{label}]:");
    let text = snapshot.text();
    let mut line_start = 0;
    for line in text.split_inclusive('\n') {
        let content = line.trim_start_matches([' ', '\t', '>']);
        if content.starts_with(&definition) {
            let position = MultiBufferOffset(line_start + line.len() - content.len());
            jump_to(note, position, true, false, window, cx);
            return;
        }
        line_start += line.len();
    }
}

/// Shows the text at `position`, however deep in folded callouts it is. With `leaves_here` the way
/// back leads to what is on the screen now. Returns false, and does nothing, when the note is
/// being written.
pub(crate) fn jump_to(
    editor: &mut Editor,
    position: MultiBufferOffset,
    leaves_here: bool,
    heading: bool,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    if !is_or_will_be_read(editor, window, cx) {
        return false;
    }
    if leaves_here {
        place::settle_cursor(editor, place::Wanted::Anything, window, cx);
    }
    editor.change_selections(
        SelectionEffects::scroll(Autoscroll::focused()).nav_history(leaves_here),
        window,
        cx,
        |selections| selections.select_ranges([position..position]),
    );
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let row = position.to_point(&snapshot).row;
    unfold_callouts_around(editor, row, false, window, cx);
    let at = snapshot.anchor_after(position);
    if heading {
        super::uncover(editor, at..at, cx);
        super::chosen_row::moved_otherwise(editor);
        editor.show_heading(at, cx);
    } else {
        place::bring_into_view(editor, at, window, cx);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_destination_after_the_text_of_a_link() {
        let definitions = "[Paper]: https://example.org/a \"title\"\n[b]: <other.md>";
        for (rest, text, destination) in [
            ("](other.md) and (more)", "x", Some("other.md")),
            ("](a_(b).md \"title\")", "x", Some("a_(b).md")),
            ("](<two words.md>)", "x", Some("two words.md")),
            ("][paper] rest", "x", Some("https://example.org/a")),
            ("][]", "b", Some("other.md")),
            ("][c]", "b", None),
            ("]()", "x", None),
        ] {
            assert_eq!(
                destination_after(rest, text, definitions).as_deref(),
                destination,
                "{rest}"
            );
        }
    }

    #[test]
    fn test_address_in_a_line() {
        let line = "see https://example.org/a?b=1, or (http://example.com).";
        let at = |column| address_at(line, column).map(|range| &line[range]);
        assert_eq!(at(4), Some("https://example.org/a?b=1"));
        assert_eq!(at(28), Some("https://example.org/a?b=1"));
        assert_eq!(at(29), None);
        assert_eq!(at(40), Some("http://example.com"));
        assert_eq!(at(1), None);
    }
}
