//! Links on a page. Most are drawn as their label, which takes the click itself. The ones here
//! are drawn as text, or as a mark that has no click of its own.

use std::{ops::Range, rc::Rc};

use editor::{Editor, PageLink, SelectionEffects, scroll::Autoscroll};
use gpui::{App, Context, SharedString, WeakEntity, Window};
use multi_buffer::{
    Anchor, MultiBufferOffset, MultiBufferRow, MultiBufferSnapshot, ToOffset as _, ToPoint as _,
};
use text::Point;

use super::{is_or_will_be_read, is_reading, place};
use crate::{
    InlineKind, LinkDestination, LivePreviewAddon, MarkerSet, note_editor, open_link,
    unfold_callouts_around,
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
        } if holds(&marker.range) => Some(label.clone()),
        _ => None,
    });
    if let Some(label) = footnote {
        return Some(when_free(move |editor, window, cx| {
            note_editor(editor, cx)
                .update(cx, |note, cx| go_to_footnote(note, &label, window, cx))
                .ok();
        }));
    }

    let destination = link_in_text(markers, offset, snapshot)?;
    Some(when_free(move |editor, window, cx| {
        open_link(editor, &destination, window, cx)
    }))
}

/// Where the link leads that is written as text at `offset`, not drawn as its label.
pub(crate) fn link_in_text(
    markers: &MarkerSet,
    offset: MultiBufferOffset,
    snapshot: &MultiBufferSnapshot,
) -> Option<LinkDestination> {
    let holds = |range: &Range<Anchor>| {
        (range.start.to_offset(snapshot)..range.end.to_offset(snapshot)).contains(&offset)
    };
    let destination = if let Some(range) = markers.link_text.iter().find(|range| holds(range)) {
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
            return Some(LinkDestination::Wikilink(SharedString::from(
                target.to_string(),
            )));
        }
        destination_after(&rest, &text, &markers.definitions)
    } else if markers.code.iter().any(holds) {
        None
    } else {
        let place = offset.to_point(snapshot);
        let line = line_at(Point::new(place.row, 0), snapshot);
        address_at(&line, place.column as usize).map(str::to_string)
    }?;
    Some(LinkDestination::Markdown(SharedString::from(destination)))
}

/// A link that is opened once the editor it was clicked in can be asked again.
fn when_free(open: impl Fn(&WeakEntity<Editor>, &mut Window, &mut App) + 'static) -> PageLink {
    let open = Rc::new(open);
    Rc::new(move |_, window, cx| {
        let editor = cx.weak_entity();
        let open = open.clone();
        window.defer(cx, move |window, cx| open(&editor, window, cx));
    })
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
fn address_at(line: &str, column: usize) -> Option<&str> {
    let range = addresses(line).find(|range| range.contains(&column))?;
    line.get(range)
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
            jump_to(note, position, true, window, cx);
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
    place::bring_into_view(editor, snapshot.anchor_after(position), window, cx);
    true
}

/// Whether a link in `editor` that leads nowhere is passed over in silence: writing makes notes,
/// reading does not.
pub(crate) fn passes_over_missing(editor: &WeakEntity<Editor>, cx: &App) -> bool {
    note_editor(editor, cx)
        .read_with(cx, |note, _| is_reading(note))
        .unwrap_or(false)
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
        assert_eq!(address_at(line, 4), Some("https://example.org/a?b=1"));
        assert_eq!(address_at(line, 28), Some("https://example.org/a?b=1"));
        assert_eq!(address_at(line, 29), None);
        assert_eq!(address_at(line, 40), Some("http://example.com"));
        assert_eq!(address_at(line, 1), None);
    }
}
