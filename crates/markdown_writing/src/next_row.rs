//! The row that Enter writes below the last one of a derivation is an offer. It gives way to what
//! is typed or pasted in its place, and it goes away again when nobody takes it.

use std::ops::Range;

use editor::Editor;
use gpui::{App, Context, Window};
use language::TransactionId;
use multi_buffer::{Anchor, MultiBuffer, MultiBufferOffset, MultiBufferSnapshot, ToOffset as _};

pub(crate) const LINE_BREAK: &str = " \\\\";

const RELATIONS: [&str; 26] = [
    "=",
    "<",
    ">",
    "\\approx",
    "\\cong",
    "\\equiv",
    "\\ge",
    "\\geq",
    "\\gg",
    "\\iff",
    "\\implies",
    "\\in",
    "\\le",
    "\\leq",
    "\\Leftrightarrow",
    "\\ll",
    "\\longrightarrow",
    "\\Longrightarrow",
    "\\ne",
    "\\neq",
    "\\propto",
    "\\rightarrow",
    "\\Rightarrow",
    "\\sim",
    "\\simeq",
    "\\to",
];

/// What stands behind an `&` in columns of its own, beside a row that is whole without it.
const BESIDE_A_ROW: [&str; 8] = [
    "text", "quad", "qquad", "mbox", "hbox", "hspace", "tag", "label",
];

/// What Enter wrote, before anybody wrote in it.
pub struct Offer {
    /// Where it begins in the note.
    pub start: usize,
    /// The row with its line break, or the whole derivation that was made of a single formula.
    pub written: String,
    /// What stood there before.
    pub replaced: String,
    /// Where the signs are in `written` that the row begins with, such as `&= `. What follows them
    /// is selected, to be written over.
    pub signs: Range<usize>,
    /// Where the row ends in `written`.
    pub end: usize,
    /// The environment that the rows are in.
    pub environment: String,
    pub transaction: Option<TransactionId>,
}

/// A row that Enter wrote, as long as the cursor is in it.
#[derive(Clone)]
pub struct NextRow {
    range: Range<Anchor>,
    written: String,
    emptied: String,
    replaced: String,
    /// Of the note when Enter had written it.
    version: clock::Global,
    transaction: Option<TransactionId>,
    /// Where that begins which is to be written over.
    own_start: Anchor,
    /// What Enter wrote right before that, such as `&= `.
    signs: String,
    /// And before the signs: a `\\` if the row above had none, and the new line.
    above: String,
    /// The `\\` that it wrote behind the row.
    line_break: &'static str,
    /// What closes the derivation.
    end_of_rows: String,
}

/// What goes of the signs that Enter wrote, now that the row reads as it does.
#[derive(Debug, PartialEq)]
enum GivesWay {
    Nothing,
    /// Another relation stands there.
    Relation,
    /// The row has its own `&`.
    Signs,
    /// It is no row, but the end of them.
    Row,
}

impl NextRow {
    /// `None` in a note of several files.
    pub fn new(offer: Offer, editor: &Editor, cx: &App) -> Option<Self> {
        let buffer = editor.buffer().read(cx);
        let version = buffer.as_singleton()?.read(cx).version();
        let snapshot = buffer.snapshot(cx);
        let Offer {
            start,
            written,
            replaced,
            signs,
            end,
            environment,
            transaction,
        } = offer;

        let row_above = written[..signs.start]
            .trim_end_matches(is_prefix_character)
            .strip_suffix('\n')
            .unwrap_or_default();
        let above = row_above
            .strip_suffix(LINE_BREAK)
            .unwrap_or(row_above)
            .len();
        Some(Self {
            // Appending to the offered text makes the whole row the reader's.
            // Include insertions at its end when deciding whether to take it back.
            range: snapshot.anchor_after(MultiBufferOffset(start))
                ..snapshot.anchor_after(MultiBufferOffset(start + written.len())),
            emptied: format!("{}{}", &written[..signs.end], &written[end..]),
            own_start: snapshot.anchor_before(MultiBufferOffset(start + signs.end)),
            above: written[above..signs.start].to_string(),
            signs: written[signs].to_string(),
            line_break: if written[end..].starts_with(LINE_BREAK) {
                LINE_BREAK
            } else {
                ""
            },
            end_of_rows: format!("\\end{{{environment}}}"),
            written,
            replaced,
            version,
            transaction,
        })
    }

    /// Where that begins which is to be written over.
    pub fn own_start(&self, snapshot: &MultiBufferSnapshot) -> usize {
        self.own_start.to_offset(snapshot).0
    }

    /// Whether Enter was undone.
    pub fn is_gone(&self, snapshot: &MultiBufferSnapshot) -> bool {
        self.range.start.to_offset(snapshot) == self.range.end.to_offset(snapshot)
    }

    /// Lets what Enter wrote give way to `typed`, which `write` puts in the place of `selection`, all
    /// in one step to undo. Return false when the editor still has to write
    /// the text, including when it has to finish a composition.
    pub fn make_way(
        &self,
        typed: &str,
        selection: Range<usize>,
        end: usize,
        write: impl FnOnce(&mut Editor, &mut Window, &mut Context<Editor>),
        editor: &mut Editor,
        window: &mut Window,
        cx: &mut Context<Editor>,
    ) -> bool {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        // The text being composed can be outside the cursor selection.
        // Leave the actual replacement and grouping for Undo to the editor.
        let composition = editor.text_highlights(editor::HighlightKey::InputComposition, cx);
        let composing = composition.is_some();
        let selection = match composition {
            Some((_, [marked])) => {
                marked.start.to_offset(&snapshot).0..marked.end.to_offset(&snapshot).0
            }
            Some(_) => return false,
            None => selection,
        };
        let Some(gone) = self.gives_way_to(typed, selection, end, &snapshot) else {
            return false;
        };
        let gone = gone
            .into_iter()
            .map(|range| MultiBufferOffset(range.start)..MultiBufferOffset(range.end))
            .map(|range| (range, ""));
        editor.transact(window, cx, |editor, window, cx| {
            editor.edit(gone, cx);
            if !composing {
                write(editor, window, cx);
            }
        });
        !composing
    }

    /// Deleting the selected part leaves only letters from Enter. Writing
    /// the very same letters again, here or on disk, makes them the reader's.
    fn still_offered(&self, snapshot: &MultiBufferSnapshot, range: Range<usize>) -> bool {
        let Some(buffer) = snapshot.as_singleton() else {
            return false;
        };
        if range.is_empty()
            || range.start < self.range.start.to_offset(snapshot).0
            || range.end > self.range.end.to_offset(snapshot).0
        {
            return false;
        }
        let anchors = buffer.anchor_after(range.start)..buffer.anchor_before(range.end);
        buffer
            .edits_since_in_range::<usize>(&self.version, anchors)
            .all(|edit| edit.new.is_empty())
    }

    pub fn is_unwritten(&self, snapshot: &MultiBufferSnapshot) -> bool {
        let range = self.range.start.to_offset(snapshot)..self.range.end.to_offset(snapshot);
        if !self.still_offered(snapshot, range.start.0..range.end.0) {
            return false;
        }
        let text: String = snapshot.text_for_range(range).collect();
        text == self.written || text == self.emptied
    }

    /// A second Enter replaces just the offer, leaving a blank line.
    pub(crate) fn blank_line(
        &self,
        selection: Range<usize>,
        snapshot: &MultiBufferSnapshot,
    ) -> Option<crate::Change> {
        let start = self.range.start.to_offset(snapshot).0;
        let end = self.range.end.to_offset(snapshot).0;
        if selection != (self.own_start(snapshot)..end) || !self.is_unwritten(snapshot) {
            return None;
        }
        let line = self.above.strip_prefix(LINE_BREAK).unwrap_or(&self.above);
        let text = format!("{}{line}", self.replaced);
        Some(crate::Change {
            range: start..end,
            selection: text.len()..text.len(),
            text,
        })
    }

    /// Takes the row away with the signs it begins with, when what followed them was deleted.
    pub(crate) fn delete_emptied(
        &self,
        editor: &mut Editor,
        window: &mut Window,
        cx: &mut Context<Editor>,
    ) -> bool {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let range = self.range.start.to_offset(&snapshot)..self.range.end.to_offset(&snapshot);
        let text: String = snapshot.text_for_range(range.clone()).collect();
        if text != self.emptied || !self.is_unwritten(&snapshot) {
            return false;
        }
        let cursor = MultiBufferOffset(range.start.0 + self.replaced.len());
        editor.transact(window, cx, |editor, window, cx| {
            editor.edit([(range, self.replaced.as_str())], cx);
            editor.change_selections(Default::default(), window, cx, |selections| {
                selections.select_ranges([cursor..cursor]);
            });
        });
        true
    }

    /// What of it goes when `typed` comes in the place of `selection`, in the row that ends at
    /// `end`. `None` when all of it stays.
    fn gives_way_to(
        &self,
        typed: &str,
        selection: Range<usize>,
        end: usize,
        snapshot: &MultiBufferSnapshot,
    ) -> Option<Vec<Range<usize>>> {
        let own_start = self.own_start(snapshot);
        if selection.start < own_start || end < selection.end {
            return None;
        }
        let is_before = |place: usize, text: &str| {
            place.checked_sub(text.len()).is_some_and(|start| {
                snapshot.contains_str_at(MultiBufferOffset(start), text)
                    && self.still_offered(snapshot, start..place)
            })
        };
        // They can have gone already, by another key.
        let signs = if is_before(own_start, &self.signs) {
            own_start - self.signs.len()..own_start
        } else {
            own_start..own_start
        };
        let text = |range: Range<usize>| {
            snapshot
                .text_for_range(MultiBufferOffset(range.start)..MultiBufferOffset(range.end))
                .collect::<String>()
        };
        let row = format!(
            "{}{typed}{}",
            text(own_start..selection.start),
            text(selection.end..end)
        );
        let is_aligned = self.signs.starts_with('&');
        let line_break = Some(self.line_break).filter(|line_break| {
            !line_break.is_empty()
                && snapshot.contains_str_at(MultiBufferOffset(end), line_break)
                && self.still_offered(snapshot, end..end + line_break.len())
        });
        let line_break = end..end + line_break.map_or(0, str::len);

        let mut gone = Vec::new();
        match gives_way(&row, is_aligned, &self.end_of_rows) {
            GivesWay::Nothing => {}
            GivesWay::Relation if is_aligned && !signs.is_empty() => {
                gone.push(signs.start + "&".len()..own_start)
            }
            GivesWay::Relation | GivesWay::Signs => gone.push(signs),
            GivesWay::Row => {
                if !is_before(signs.start, &self.above) {
                    return None;
                }
                if self.above.starts_with(LINE_BREAK) {
                    let start = signs.start - self.above.len();
                    gone.push(start..start + LINE_BREAK.len());
                }
                gone.push(signs);
                // Only a complete, matching end on the very next line.
                // A blank line or another quote belongs to the reader.
                let prefix = self.above.strip_prefix(LINE_BREAK).unwrap_or(&self.above);
                let next_line = format!("{prefix}{}", self.end_of_rows);
                let at = MultiBufferOffset(line_break.end);
                if snapshot.contains_str_at(at, &next_line) {
                    gone.push(line_break.start..line_break.end + next_line.len());
                } else {
                    gone.push(line_break.clone());
                }
            }
        }
        if gone.last().is_none_or(|last| last.end <= own_start) && ends_with_line_break(&row) {
            gone.push(line_break);
        }
        gone.retain(|range| !range.is_empty());
        (!gone.is_empty()).then_some(gone)
    }

    /// Takes the row out of the text again, and out of what can be undone. Only if what Enter wrote
    /// still stands there to the letter, or without what was to be written over: anything else in
    /// it was written by somebody, here or in another program, and then all of it stays.
    pub fn take_back(self, editor: &mut Editor, cx: &mut Context<Editor>) {
        editor.buffer().clone().update(cx, |buffer, cx| {
            let nobody_wrote_in = |buffer: &MultiBuffer, cx: &App| {
                let snapshot = buffer.snapshot(cx);
                let range =
                    self.range.start.to_offset(&snapshot)..self.range.end.to_offset(&snapshot);
                self.is_unwritten(&snapshot).then_some(range)
            };
            let Some(range) = nobody_wrote_in(buffer, cx) else {
                return;
            };
            // Undoing takes away the letters that Enter wrote, and not others that say the same.
            let is_untouched = buffer.as_singleton().is_some_and(|buffer| {
                let buffer = buffer.read(cx);
                let range = buffer.anchor_before(range.start.0)..buffer.anchor_after(range.end.0);
                !buffer.has_edits_since_in_range(&self.version, range)
            });
            if let Some(transaction) = self.transaction.filter(|_| is_untouched) {
                buffer.undo_transaction(transaction, cx);
                buffer.forget_transaction(transaction, cx);
            }
            // The step can be gone, as when the note was read from the disk again.
            if let Some(range) = nobody_wrote_in(buffer, cx) {
                buffer.finalize_last_transaction(cx);
                buffer.edit([(range, self.replaced.as_str())], None, cx);
                buffer.finalize_last_transaction(cx);
            }
        });
    }
}

/// `row` is what is written behind the signs that Enter wrote. While a command is still being
/// typed it can become another one, and nothing goes.
fn gives_way(row: &str, is_aligned: bool, end_of_rows: &str) -> GivesWay {
    let row = row.trim_start();
    let Some(first) = next_token(row) else {
        return GivesWay::Nothing;
    };
    let is_finished = |token: &str, rest: &str| token.len() == 1 || !rest.is_empty();
    let rest = &row[first.len()..];
    if row.trim_end() == end_of_rows {
        return GivesWay::Row;
    }
    if first == "&" {
        return GivesWay::Signs;
    }
    if RELATIONS.contains(&first) && is_finished(first, rest) {
        return GivesWay::Relation;
    }

    let mut groups = 0usize;
    let mut brackets = 0usize;
    let mut index = 0;
    while let Some(token) = next_token(&row[index..]) {
        index += token.len();
        match token {
            "{" | "\\begin" => groups += 1,
            "}" | "\\end" => groups = groups.saturating_sub(1),
            _ if groups > 0 => {}
            "\\\\" | "%" => break,
            "&" => {
                return if begins_the_right_side(&row[index..]) {
                    GivesWay::Signs
                } else {
                    GivesWay::Nothing
                };
            }
            "(" | "[" | "\\{" => brackets += 1,
            ")" | "]" | "\\}" => brackets = brackets.saturating_sub(1),
            // Rows that are not aligned are often equations of their own.
            _ if !is_aligned
                && brackets == 0
                && RELATIONS.contains(&token)
                && is_finished(token, &row[index..]) =>
            {
                return GivesWay::Signs;
            }
            _ => {}
        }
    }
    GivesWay::Nothing
}

/// Whether what follows an `&` is the other side of the row, and not a remark in columns beside it.
fn begins_the_right_side(text: &str) -> bool {
    let text = text.trim_start();
    let Some(token) = next_token(text) else {
        return false;
    };
    match token.strip_prefix('\\') {
        None => token != "&",
        // A space, or a command of which there is no more yet than the backslash.
        Some("" | " " | "," | ":" | ";" | "!" | "\\") => false,
        Some(name) => !BESIDE_A_ROW
            .iter()
            .any(|beside| beside.starts_with(name) || name.starts_with(beside)),
    }
}

fn ends_with_line_break(row: &str) -> bool {
    let row = row.trim_end();
    let backslashes = row.len() - row.trim_end_matches('\\').len();
    backslashes > 0 && backslashes.is_multiple_of(2)
}

pub(crate) fn is_prefix_character(character: char) -> bool {
    matches!(character, ' ' | '\t' | '>')
}

/// A command such as `\frac` or `\\`, or a single character.
pub(crate) fn next_token(source: &str) -> Option<&str> {
    let mut characters = source.chars();
    let mut len = characters.next()?.len_utf8();
    if source.starts_with('\\') {
        let letters = source[len..]
            .bytes()
            .take_while(u8::is_ascii_alphabetic)
            .count();
        len += if letters > 0 {
            letters
        } else {
            characters.next().map_or(0, char::len_utf8)
        };
    }
    Some(&source[..len])
}
