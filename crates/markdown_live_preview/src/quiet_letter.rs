//! Most letters change nothing but the words of a paragraph: every mark of the note stays what it
//! is, and moves along with the text by itself. Reading the whole note again for each of them made
//! typing slow in a long one, so that waits until typing rests.

use std::{ops::Range, time::Duration};

use editor::Editor;
use gpui::{Context, Task};
use language::{BufferSnapshot, ParseStatus, SyntaxLayer};
use multi_buffer::{Anchor, ToOffset as _};
use tree_sitter::Node;

use crate::{
    LivePreviewAddon, MARKDOWN, MARKDOWN_INLINE,
    extraction::is_quarto_editor,
    markers::{BlockRenderKind, MarkerSet},
    reading::is_reading,
    recompute, spaces,
};

/// How long no letter is typed before the note is read as a whole again.
const REST: Duration = Duration::from_millis(400);

#[derive(Default)]
pub(crate) struct QuietLetters {
    /// The note as the markers were read from it, with nothing left to parse.
    read: Option<BufferSnapshot>,
    rest: Option<Task<()>>,
}

impl QuietLetters {
    #[cfg(test)]
    pub(crate) fn is_waiting(&self) -> bool {
        self.rest.is_some()
    }
}

/// Call it when the note was read as a whole.
pub(crate) fn note_was_read(editor: &mut Editor, cx: &mut Context<Editor>) {
    let buffer = editor.buffer().read(cx).as_singleton();
    let read = buffer
        .map(|buffer| buffer.read(cx))
        .filter(|buffer| *buffer.parse_status().borrow() == ParseStatus::Idle)
        .map(|buffer| buffer.snapshot());
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.quiet_letters = QuietLetters { read, rest: None };
    }
}

/// Whether all that was typed since the note was read as a whole is letters in one paragraph that
/// change no mark. The note is then read again once typing rests.
pub(crate) fn can_wait(editor: &mut Editor, cx: &mut Context<Editor>) -> bool {
    if !prepare_quiet_edit(editor, cx) {
        return false;
    }
    let rest = cx.spawn(async move |editor, cx| {
        cx.background_executor().timer(REST).await;
        // The note was closed meanwhile.
        editor.update(cx, recompute).ok();
    });
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.quiet_letters.rest = Some(rest);
        if addon.question_strip.asked_again.is_some() {
            // The question belongs to its original line only while the words still match.
            crate::ask_again::refresh(editor, cx);
        }
    }
    true
}

fn prepare_quiet_edit(editor: &mut Editor, cx: &Context<Editor>) -> bool {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return false;
    };
    let (Some(markers), Some(read)) = (&addon.markers, &addon.quiet_letters.read) else {
        return false;
    };
    if addon.sheet.is_some()
        || addon.last_reveal.is_none()
        || addon.source_for_command.is_on_the_page()
        || is_reading(editor)
        || is_quarto_editor(editor, cx)
        || has_words_twice(markers)
    {
        return false;
    }
    let multibuffer = editor.buffer().read(cx);
    let Some(buffer) = multibuffer.as_singleton() else {
        return false;
    };
    let buffer = buffer.read(cx);
    if *buffer.parse_status().borrow() != ParseStatus::Idle {
        return false;
    }
    let now = buffer.snapshot();
    let Some(edit) = Edit::since(read, &now) else {
        return false;
    };
    // The pinned wording comes from the question itself, even in a plain paragraph.
    if addon.question_strip.questions.iter().any(|question| {
        question.source.start <= edit.old.start && edit.old.start <= question.source.end
    }) || !edit.changes_only_words(read, &now)
    {
        return false;
    }
    let snapshot = multibuffer.snapshot(cx);
    if is_at_a_mark(markers, |range| {
        range.start.to_offset(&snapshot).0 <= edit.new.end
            && edit.new.start <= range.end.to_offset(&snapshot).0
    }) {
        return false;
    }
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.question_strip.follow_words(edit.new.start, now.len());
    }
    true
}

/// Whether the note shows a section of its own once more, `![[#Heading]]`, which follows each letter.
fn has_words_twice(markers: &MarkerSet) -> bool {
    markers.blocks.iter().any(
        |block| matches!(&block.kind, BlockRenderKind::Embed { target, .. } if target.is_empty()),
    )
}

/// Whether the edit is in or at something that is drawn from its own text. Marks around it, as bold
/// text, only become longer.
fn is_at_a_mark(markers: &MarkerSet, touches: impl Fn(&Range<Anchor>) -> bool) -> bool {
    let blocks = markers
        .blocks
        .iter()
        .chain(&markers.pictures)
        .map(|block| &block.range);
    let ranges = [
        &markers.hidden,
        &markers.definition_ranges,
        &markers.indented_code,
        &markers.ordered_markers,
        &markers.citations,
        &markers.citation_groups,
        &markers.bare_citations,
        &markers.tags,
        &markers.code,
        &markers.link_text,
    ];
    blocks
        .chain(markers.inline.iter().map(|marker| &marker.range))
        .chain(ranges.into_iter().flatten())
        .any(touches)
}

/// All that was typed, from the first change to the last.
struct Edit {
    old: Range<usize>,
    new: Range<usize>,
}

impl Edit {
    fn since(read: &BufferSnapshot, now: &BufferSnapshot) -> Option<Self> {
        let mut edits = now.edits_since::<usize>(read.version());
        let first = edits.next()?;
        let last = edits.last().unwrap_or_else(|| first.clone());
        Some(Self {
            old: first.old.start..last.old.end,
            new: first.new.start..last.new.end,
        })
    }

    /// Where a place outside of the edit is now.
    fn moved(&self, offset: usize) -> usize {
        if offset <= self.old.start {
            offset
        } else {
            offset + self.new.end - self.old.end
        }
    }

    fn is_moved(&self, old: &Node, new: &Node) -> bool {
        old.kind_id() == new.kind_id()
            && self.moved(old.start_byte()) == new.start_byte()
            && self.moved(old.end_byte()) == new.end_byte()
    }

    /// Whether the note is made of the same parts as before, and the edit is in the words of a
    /// paragraph.
    fn changes_only_words(&self, read: &BufferSnapshot, now: &BufferSnapshot) -> bool {
        has_only_words(read, &self.old)
            && has_only_words(now, &self.new)
            && self.is_in_the_same_paragraph(read, now).unwrap_or(false)
    }

    fn is_in_the_same_paragraph(
        &self,
        read: &BufferSnapshot,
        now: &BufferSnapshot,
    ) -> Option<bool> {
        let (old_note, new_note) = (
            layer(read, &self.old, MARKDOWN)?,
            layer(now, &self.new, MARKDOWN)?,
        );
        let old_words = words_at(old_note.node(), &self.old)?;
        let new_words = words_at(new_note.node(), &self.new)?;
        // All that they are in ends as much later as is typed, so what follows is the same.
        let (mut old, mut new) = (Some(old_words), Some(new_words));
        while let (Some(old_part), Some(new_part)) = (old, new) {
            if !self.is_moved(&old_part, &new_part) {
                return Some(false);
            }
            (old, new) = (old_part.parent(), new_part.parent());
        }
        if old.is_some() || new.is_some() {
            return Some(false);
        }
        let old = layer(read, &self.old, MARKDOWN_INLINE)?;
        let new = layer(now, &self.new, MARKDOWN_INLINE)?;
        Some(self.has_the_same_marks(old.node(), new.node()))
    }

    /// Compares what the words are made of, and refuses an edit at the edge of a mark or in one
    /// that is more than another font.
    fn has_the_same_marks(&self, old: Node, new: Node) -> bool {
        if !self.is_moved(&old, &new) || old.named_child_count() != new.named_child_count() {
            return false;
        }
        old.named_children(&mut old.walk())
            .zip(new.named_children(&mut new.walk()))
            .all(|(old, new)| {
                let is_beside = old.end_byte() < self.old.start || self.old.end < old.start_byte();
                let is_around = old.start_byte() < self.old.start
                    && self.old.end < old.end_byte()
                    && matches!(old.kind(), "emphasis" | "strong_emphasis" | "strikethrough");
                (is_beside || is_around) && self.has_the_same_marks(old, new)
            })
    }
}

/// What `range` is in, in the grammar of this name.
fn layer<'a>(
    note: &'a BufferSnapshot,
    range: &Range<usize>,
    name: &str,
) -> Option<SyntaxLayer<'a>> {
    note.syntax_layers_for_range(range.clone(), true)
        .find(|layer| {
            let node = layer.node();
            layer.language.name().as_ref() == name
                && node.start_byte() < range.start
                && range.end <= node.end_byte()
        })
}

/// The words of the paragraph that hold all of `range` and something before it.
fn words_at<'a>(note: Node<'a>, range: &Range<usize>) -> Option<Node<'a>> {
    let before = range.start.checked_sub(1)?;
    let mut node = note.descendant_for_byte_range(before, range.end)?;
    while node.kind() != "inline" {
        node = node.parent()?;
    }
    let is_around = node.start_byte() < range.start && range.end <= node.end_byte();
    (is_around && node.parent()?.kind() == "paragraph").then_some(node)
}

/// Whether nothing in `range`, nor in the words it is a part of, can belong to a mark.
fn has_only_words(note: &BufferSnapshot, range: &Range<usize>) -> bool {
    let is_plain = |character: char| {
        !matches!(
            character,
            '\n' | '\t'
                | '['
                | ']'
                | '{'
                | '}'
                | '<'
                | '>'
                | '$'
                | '\\'
                | '|'
                | '!'
                | '~'
                | '*'
                | '_'
                | '`'
                | '@'
                | '='
                | '#'
                | '%'
                | '^'
                | '&'
        ) && !spaces::has_no_width(character)
    };
    let is_in_word = |character: &char| !character.is_whitespace();
    note.text_for_range(range.clone())
        .flat_map(str::chars)
        .chain(note.reversed_chars_at(range.start).take_while(is_in_word))
        .chain(note.chars_at(range.end).take_while(is_in_word))
        .all(is_plain)
}
