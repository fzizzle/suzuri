//! Bold and italic as toggles that work on what the note says rather than on
//! the characters beside the cursor: a passage that has the emphasis loses it
//! as a whole, and anything else becomes one passage. Marks are never written
//! into code, formulas, links' addresses or the marks of something else, and
//! an edit that would not read as intended is not made at all.

use std::ops::Range;

use editor::Editor;
use gpui::{Context, Window};
use multi_buffer::MultiBufferOffset;

use crate::word_at;
use page::{Page, Solid};

mod page;
#[cfg(test)]
mod tests;

pub(crate) fn is_literal_line(text: &str, start: usize) -> bool {
    Page::read(text).is_literal(text, start)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Emphasis {
    Bold,
    Italic,
}

impl Emphasis {
    /// Underscores are understood but never written, since `_` inside a word
    /// is not emphasis in CommonMark and `*` always is.
    fn marker(self) -> &'static str {
        match self {
            Emphasis::Bold => "**",
            Emphasis::Italic => "*",
        }
    }

    /// Whether a run of `count` marks holds this emphasis. Three are both.
    fn is_in_run_of(self, count: usize) -> bool {
        match self {
            Emphasis::Bold => count == 2 || count == 3,
            Emphasis::Italic => count == 1 || count == 3,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Edit {
    Delete(Range<usize>),
    Open(usize),
    Close(usize),
}

impl Edit {
    fn start(&self) -> usize {
        match self {
            Edit::Delete(range) => range.start,
            Edit::Open(offset) | Edit::Close(offset) => *offset,
        }
    }
}

#[derive(Debug, Default)]
struct Toggle {
    edits: Vec<(Range<usize>, String)>,
    selections: Vec<Range<usize>>,
}

/// Toggles `emphasis` for all selections together, as one undoable edit.
pub(crate) fn toggle_in_editor(
    editor: &mut Editor,
    emphasis: Emphasis,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let text = editor.buffer().read(cx).snapshot(cx).text();
    let display = editor.display_snapshot(cx);
    let selections: Vec<Range<usize>> = editor
        .selections
        .all::<MultiBufferOffset>(&display)
        .iter()
        .map(|selection| selection.start.0..selection.end.0)
        .collect();
    let Some(toggle) = toggle(&text, &selections, emphasis) else {
        return;
    };
    let to_offsets =
        |range: Range<usize>| MultiBufferOffset(range.start)..MultiBufferOffset(range.end);
    let edits: Vec<_> = toggle
        .edits
        .into_iter()
        .map(|(range, text)| (to_offsets(range), text))
        .collect();
    let selections: Vec<_> = toggle.selections.into_iter().map(to_offsets).collect();
    editor.transact(window, cx, |editor, window, cx| {
        editor.edit(edits, cx);
        editor.change_selections(Default::default(), window, cx, |state| {
            state.select_ranges(selections);
        });
    });
}

/// What a selection or cursor asks for.
#[derive(Clone, Debug)]
enum Target {
    /// The text it covers, one range for each paragraph, item or cell.
    Text(Vec<Range<usize>>),
    /// A cursor with no text at it, where a pair of marks can be typed into.
    Blank(usize),
    /// A cursor between two marks with nothing in them.
    EmptyPair(Range<usize>),
    Nothing,
}

/// `None` when there is nothing to change, or no way to write it.
fn toggle(text: &str, selections: &[Range<usize>], emphasis: Emphasis) -> Option<Toggle> {
    let page = Page::read(text);
    let targets: Vec<Target> = selections
        .iter()
        .map(|selection| target(text, &page, selection, emphasis))
        .collect();
    let covered: Vec<Range<usize>> = targets
        .iter()
        .filter_map(|target| match target {
            Target::Text(ranges) => Some(ranges.iter().cloned()),
            _ => None,
        })
        .flatten()
        .collect();

    let edits = if covered.is_empty() {
        edit_pairs(&targets)
    } else if covered
        .iter()
        .all(|range| page.passage_around(range, emphasis).is_some())
    {
        remove(&page, &covered, emphasis)
    } else {
        let mut edits = add(text, &page, covered, emphasis)?;
        edits.extend(targets.iter().flat_map(|target| match target {
            Target::Blank(offset) => vec![Edit::Open(*offset), Edit::Close(*offset)],
            _ => Vec::new(),
        }));
        edits.sort_by_key(Edit::start);
        edits
    };
    if edits.is_empty() {
        return None;
    }

    let selections = selections
        .iter()
        .zip(&targets)
        .map(|(selection, target)| {
            let selection = match target {
                Target::Text(ranges) if !selection.is_empty() => {
                    match (ranges.first(), ranges.last()) {
                        (Some(first), Some(last)) => first.start..last.end,
                        _ => selection.clone(),
                    }
                }
                _ => selection.clone(),
            };
            if selection.is_empty() {
                let cursor = moved(&edits, selection.start, emphasis);
                cursor..cursor
            } else {
                moved(&edits, selection.start, emphasis)..moved(&edits, selection.end, emphasis)
            }
        })
        .collect();
    Some(Toggle {
        edits: replacements(&edits, emphasis),
        selections,
    })
}

fn target(text: &str, page: &Page, selection: &Range<usize>, emphasis: Emphasis) -> Target {
    if selection.is_empty() {
        return target_at_cursor(text, page, selection.start, emphasis);
    }
    let mut ranges = page.text_in(text, selection);
    ranges.retain_mut(|range| {
        page.passage_around(range, emphasis).is_some() || page.fit_marks(text, range, emphasis)
    });
    Target::Text(ranges)
}

fn target_at_cursor(text: &str, page: &Page, cursor: usize, emphasis: Emphasis) -> Target {
    if page.passage_around(&(cursor..cursor), emphasis).is_some() {
        return Target::Text(vec![cursor..cursor]);
    }
    if page.is_literal(text, cursor) {
        return Target::Nothing;
    }
    if let Some(range) = text_at(text, page, cursor) {
        return Target::Text(vec![range]);
    }
    if page.is_inside_solid(cursor) || page.is_at_marks(cursor) {
        return Target::Nothing;
    }

    // Between the marks of a pair, or beside marks that belong to nothing: a
    // second pair there would run together with them.
    let marks_before = marks(text[..cursor].chars().rev());
    let marks_after = marks(text[cursor..].chars());
    if marks_before.is_some() || marks_after.is_some() {
        return match (marks_before, marks_after) {
            (Some(before), Some(after)) if before == after => {
                let length = emphasis.marker().len();
                if emphasis.is_in_run_of(before.1) {
                    Target::EmptyPair(cursor - length..cursor + length)
                } else if before.1 < 3 {
                    Target::Blank(cursor)
                } else {
                    Target::Nothing
                }
            }
            _ => Target::Nothing,
        };
    }

    if page.plain_text_at(cursor).is_some() {
        return Target::Blank(cursor);
    }

    // A cursor before a line's `- ` or `## ` means the text after it, as marks
    // in front of those would make the line a plain one.
    let line_end = page.cell_end(cursor).unwrap_or_else(|| {
        text[cursor..]
            .find('\n')
            .map_or(text.len(), |index| cursor + index)
    });
    let next = page.next_content(cursor).filter(|next| *next < line_end);
    if text[cursor..next.unwrap_or(line_end)].trim().is_empty() {
        return Target::Blank(cursor);
    }
    match next {
        Some(next) if page.passage_around(&(next..next), emphasis).is_some() => {
            Target::Text(vec![next..next])
        }
        Some(next) => {
            text_at(text, page, next).map_or(Target::Nothing, |range| Target::Text(vec![range]))
        }
        None => Target::Nothing,
    }
}

/// The word at `cursor`, or the piece of code or link it is in. At the edge of
/// something emphasized that is the word on the inside.
fn text_at(text: &str, page: &Page, cursor: usize) -> Option<Range<usize>> {
    let word = |cursor: usize| {
        let range = page.plain_text_at(cursor)?;
        let word = word_at(&text[range.clone()], cursor - range.start)?;
        Some(range.start + word.start..range.start + word.end)
    };
    word(cursor)
        .or_else(|| word(page.inside_marks(cursor)))
        .or_else(|| page.piece_at(cursor))
}

fn marks(mut characters: impl Iterator<Item = char>) -> Option<(char, usize)> {
    let first = characters
        .next()
        .filter(|character| matches!(character, '*' | '_'))?;
    Some((
        first,
        1 + characters
            .take_while(|character| *character == first)
            .count(),
    ))
}

/// With no text to format, pairs are written to type into, and taken away
/// again when every cursor is in one.
fn edit_pairs(targets: &[Target]) -> Vec<Edit> {
    let blanks: Vec<Edit> = targets
        .iter()
        .filter_map(|target| match target {
            Target::Blank(offset) => Some([Edit::Open(*offset), Edit::Close(*offset)]),
            _ => None,
        })
        .flatten()
        .collect();
    if !blanks.is_empty() {
        return blanks;
    }
    targets
        .iter()
        .filter_map(|target| match target {
            Target::EmptyPair(range) => Some(Edit::Delete(range.clone())),
            _ => None,
        })
        .collect()
}

fn remove(page: &Page, covered: &[Range<usize>], emphasis: Emphasis) -> Vec<Edit> {
    let mut edits: Vec<Edit> = covered
        .iter()
        .filter_map(|range| page.passage_around(range, emphasis))
        .flat_map(|passage| page.marks_within(&passage, emphasis))
        .map(Edit::Delete)
        .collect();
    edits.sort_by_key(Edit::start);
    edits.dedup();
    edits
}

fn add(
    text: &str,
    page: &Page,
    covered: Vec<Range<usize>>,
    emphasis: Emphasis,
) -> Option<Vec<Edit>> {
    let mut passages: Vec<Range<usize>> = Vec::new();
    let mut grown: Vec<Range<usize>> = covered
        .into_iter()
        .map(|range| page.grow(text, range, emphasis))
        .collect();
    grown.sort_by_key(|range| range.start);
    for range in grown {
        match passages.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => passages.push(range),
        }
    }
    passages.retain_mut(|passage| {
        page.is_passage(passage, emphasis) || page.fit_marks(text, passage, emphasis)
    });

    // Whether marks work depends on what is beside them, so the note is read
    // again with them in place. What did not come out as meant is left alone.
    for _ in 0..2 {
        let edits = passage_edits(text, page, &passages, emphasis);
        let edited = apply(text, &edits, emphasis);
        let edited_page = Page::read(&edited);
        let count = passages.len();
        passages.retain(|passage| {
            let inside =
                moved(&edits, passage.start, emphasis)..moved(&edits, passage.end, emphasis);
            edited_page.passage_around(&inside, emphasis).is_some()
        });
        if passages.len() == count {
            let is_sound = edited_page.others(emphasis) == page.others(emphasis)
                && long_runs(&edited) <= long_runs(text);
            return is_sound.then_some(edits);
        }
    }
    None
}

fn passage_edits(
    text: &str,
    page: &Page,
    passages: &[Range<usize>],
    emphasis: Emphasis,
) -> Vec<Edit> {
    let length = emphasis.marker().len();
    let mut edits = Vec::new();
    for passage in passages {
        if page.is_passage(passage, emphasis) {
            continue;
        }
        // Marks that already stand at an edge of the new passage stay.
        let mut deletions = page.marks_within(passage, emphasis);
        let mut keeps = |mark: Range<usize>| {
            let index = deletions
                .iter()
                .position(|deletion| *deletion == mark && text[mark.clone()] == *emphasis.marker());
            index.map(|index| deletions.remove(index)).is_some()
        };
        let keeps_open = keeps(passage.start..passage.start + length);
        let keeps_close = keeps(passage.end.saturating_sub(length)..passage.end);
        if !keeps_open {
            edits.push(Edit::Open(passage.start));
        }
        edits.extend(deletions.into_iter().map(Edit::Delete));
        if !keeps_close {
            edits.push(Edit::Close(passage.end));
        }
    }
    edits
}

/// Where `offset` is after `edits`: inside the marks that are put around it.
fn moved(edits: &[Edit], offset: usize, emphasis: Emphasis) -> usize {
    let length = emphasis.marker().len();
    let mut inserted = 0;
    let mut deleted = 0;
    for edit in edits {
        match edit {
            Edit::Delete(range) => {
                deleted += offset.clamp(range.start, range.end) - range.start;
            }
            Edit::Open(at) if offset >= *at => inserted += length,
            Edit::Close(at) if offset > *at => inserted += length,
            Edit::Open(_) | Edit::Close(_) => {}
        }
    }
    offset + inserted - deleted
}

/// The edits as the editor takes them, those at one place joined.
fn replacements(edits: &[Edit], emphasis: Emphasis) -> Vec<(Range<usize>, String)> {
    let mut replacements: Vec<(Range<usize>, String)> = Vec::new();
    for edit in edits {
        let (range, text) = match edit {
            Edit::Delete(range) => (range.clone(), ""),
            Edit::Open(offset) | Edit::Close(offset) => (*offset..*offset, emphasis.marker()),
        };
        match replacements.last_mut() {
            Some((last, last_text)) if last.end == range.start => {
                last.end = range.end;
                last_text.push_str(text);
            }
            _ => replacements.push((range, text.to_string())),
        }
    }
    replacements
}

fn apply(text: &str, edits: &[Edit], emphasis: Emphasis) -> String {
    let mut output = String::with_capacity(text.len() + edits.len() * emphasis.marker().len());
    let mut copied = 0;
    for (range, replacement) in replacements(edits, emphasis) {
        output.push_str(&text[copied..range.start]);
        output.push_str(&replacement);
        copied = range.end;
    }
    output.push_str(&text[copied..]);
    output
}

/// How many runs of four or more marks there are, which no reader makes sense
/// of.
fn long_runs(text: &str) -> usize {
    let mut count = 0;
    let mut previous = '\0';
    let mut length = 0;
    for character in text.chars() {
        if character == previous && matches!(character, '*' | '_') {
            length += 1;
        } else {
            length = 1;
        }
        count += usize::from(length == 4 && matches!(character, '*' | '_'));
        previous = character;
    }
    count
}

fn is_punctuation(character: char) -> bool {
    !character.is_whitespace() && !character.is_alphanumeric()
}

impl Page {
    /// Moves the ends of `passage` past punctuation that marks would not work
    /// next to: `word**, more**` opens nothing, `word, **more**` does. False
    /// when nothing is left.
    fn fit_marks(&self, text: &str, passage: &mut Range<usize>, emphasis: Emphasis) -> bool {
        let is_edge_of_word = |outside: Option<char>, inside: Option<char>| {
            inside.is_some_and(is_punctuation)
                && outside.is_some_and(|character| {
                    !character.is_whitespace() && !is_punctuation(character)
                })
        };
        let starts_with_mark = self
            .marks_within(passage, emphasis)
            .iter()
            .any(|mark| mark.start == passage.start);
        while !starts_with_mark
            && let Some(first) = text[passage.clone()].chars().next()
            && (first.is_whitespace()
                || is_edge_of_word(text[..passage.start].chars().next_back(), Some(first)))
            && self.is_plain_text(passage.start)
        {
            passage.start += first.len_utf8();
        }
        let ends_with_mark = self
            .marks_within(passage, emphasis)
            .iter()
            .any(|mark| mark.end == passage.end);
        while !ends_with_mark
            && let Some(last) = text[passage.clone()].chars().next_back()
            && (last.is_whitespace()
                || is_edge_of_word(text[passage.end..].chars().next(), Some(last)))
            && self.is_plain_text(passage.end - last.len_utf8())
        {
            passage.end -= last.len_utf8();
        }
        passage.start < passage.end
    }

    fn piece_at(&self, cursor: usize) -> Option<Range<usize>> {
        self.solids()
            .find(|solid| {
                matches!(solid, Solid::Piece(_))
                    && solid.range().start <= cursor
                    && cursor <= solid.range().end
            })
            .map(|solid| solid.range().clone())
    }
}
