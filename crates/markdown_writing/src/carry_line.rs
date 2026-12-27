//! Enter at the end of a row in an aligned derivation starts the next row
//! from the last right-hand side, which is what the next step is written from.

use std::ops::Range;

use editor::{Addon, Editor, actions::Paste};
use gpui::{Context, Window};
use language::Point;
use multi_buffer::{MultiBufferOffset, MultiBufferRow};

use crate::{
    Change, apply_changes, enclosing_block,
    next_row::{LINE_BREAK, NextRow, Offer, is_prefix_character, next_token},
};

const ENVIRONMENTS: [&str; 5] = ["aligned", "align", "align*", "split", "gathered"];

const RELATIONS: [&str; 12] = [
    "=",
    "<",
    ">",
    "\\approx",
    "\\le",
    "\\leq",
    "\\ge",
    "\\geq",
    "\\equiv",
    "\\simeq",
    "\\sim",
    "\\Rightarrow",
];

const ALIGNMENT: &str = "&= ";

/// Carries the row the only cursor is on, or returns false, leaving the buffer
/// untouched, when Enter means something else there.
pub(crate) fn carry_line_at_cursor(
    editor: &mut Editor,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    if editor.read_only(cx) {
        return false;
    }
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let display = editor.display_snapshot(cx);
    let selections = editor.selections.all::<MultiBufferOffset>(&display);
    let [selection] = selections.as_slice() else {
        return false;
    };

    if !selection.is_empty() {
        let Some(CarriedRow(row)) = editor.addon::<CarriedRow>() else {
            return false;
        };
        let Some(change) = row.blank_line(selection.start.0..selection.end.0, &snapshot) else {
            return false;
        };
        editor.unregister_addon::<CarriedRow>();
        apply_changes(editor, vec![change], window, cx);
        return true;
    }

    // Nearly every Enter in a note is on a line without an `&`, and should not
    // pay for a copy of the whole text.
    let row = snapshot.offset_to_point(selection.start).row;
    let line = Point::new(row, 0)..Point::new(row, snapshot.line_len(MultiBufferRow(row)));
    if !snapshot
        .text_for_range(line)
        .any(|chunk| chunk.contains('&'))
    {
        return false;
    }

    let text = snapshot.text();
    let Some(change) = carry_line(&text, selection.start.0..selection.end.0) else {
        return false;
    };
    let block_at = |offset| {
        let (buffer, offset) = snapshot.point_to_buffer_offset(MultiBufferOffset(offset))?;
        enclosing_block(buffer, offset.0)
    };
    // The start of the line, because the cursor can be at the end of the note,
    // where there is no block. Indented code is fine there: indented rows after
    // a blank line parse as that, but are still a derivation.
    let row_in_code =
        block_at(line_at(&text, selection.start.0).start) == Some("fenced_code_block");
    let Some(derivation) = enclosing_derivation(&text, selection.start.0) else {
        return false;
    };
    let begin_in_code = block_at(derivation.begin)
        .is_some_and(|block| matches!(block, "fenced_code_block" | "indented_code_block"));
    if row_in_code || begin_in_code {
        return false;
    }

    // Enter soon after typing would join the typing's undo step, and undoing
    // the carried row would take the row it came from along.
    editor.finalize_last_transaction(cx);
    let selection = change.selection.clone();
    let offer = Offer {
        start: change.range.start,
        written: change.text.clone(),
        replaced: text[change.range.clone()].to_string(),
        signs: selection.start.saturating_sub(ALIGNMENT.len())..selection.start,
        end: selection.end,
        environment: derivation.name.to_string(),
        transaction: apply_changes(editor, vec![change], window, cx),
    };
    editor.finalize_last_transaction(cx);
    if let Some(row) = NextRow::new(offer, editor, cx) {
        editor.register_addon(CarriedRow(row));
    }
    // A next row often starts with a bracket, which would otherwise be put
    // around the carried text instead of replacing it.
    editor.suspend_auto_surround();
    true
}

/// The row that Enter started, as long as the cursor is in it.
struct CarriedRow(NextRow);

impl Addon for CarriedRow {
    fn typed_text(&self) -> Option<editor::TypedText> {
        Some(type_in_carried_row)
    }

    fn to_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// See [`Addon::typed_text`]. All that takes the place of nothing that Enter wrote is typed as
/// everywhere else.
fn type_in_carried_row(
    editor: &mut Editor,
    text: Option<&str>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    let Some(text) = text else {
        return false;
    };
    let write = |editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>| {
        editor.handle_input(text, window, cx)
    };
    write_in_carried_row(text, write, editor, window, cx)
}

pub(crate) fn paste_in_carried_row(
    editor: &mut Editor,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    if editor.read_only(cx) || editor.addon::<CarriedRow>().is_none() {
        return false;
    }
    let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
        return false;
    };
    let write = |editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>| {
        editor.paste(&Paste, window, cx)
    };
    write_in_carried_row(&text, write, editor, window, cx)
}

fn write_in_carried_row(
    text: &str,
    write: impl FnOnce(&mut Editor, &mut Window, &mut Context<Editor>),
    editor: &mut Editor,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    let Some(CarriedRow(row)) = editor.addon::<CarriedRow>() else {
        return false;
    };
    let row = row.clone();
    let display = editor.display_snapshot(cx);
    let selections = editor.selections.all::<MultiBufferOffset>(&display);
    let [selection] = selections.as_slice() else {
        return false;
    };
    let snapshot = display.buffer_snapshot();
    let line = snapshot.offset_to_point(selection.start).row;
    let line_len = snapshot.line_len(MultiBufferRow(line));
    let line_end = snapshot.point_to_offset(Point::new(line, line_len));
    row.make_way(
        text,
        selection.start.0..selection.end.0,
        line_end.0,
        write,
        editor,
        window,
        cx,
    )
}

/// Backspace behind the signs that Enter wrote, with nothing after them, takes the row away.
pub(crate) fn delete_carried_row(
    editor: &mut Editor,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    let Some(CarriedRow(row)) = editor.addon::<CarriedRow>() else {
        return false;
    };
    let row = row.clone();
    let display = editor.display_snapshot(cx);
    let selections = editor.selections.all::<MultiBufferOffset>(&display);
    let [selection] = selections.as_slice() else {
        return false;
    };
    let own_start = MultiBufferOffset(row.own_start(display.buffer_snapshot()));
    !editor.read_only(cx)
        && selection.start == own_start
        && selection.end == own_start
        && row.delete_emptied(editor, window, cx)
}

/// Once the cursor is somewhere else, a row that nobody wrote in goes away again.
pub(crate) fn leave_carried_row(editor: &mut Editor, cx: &mut Context<Editor>) {
    let Some(CarriedRow(row)) = editor.addon::<CarriedRow>() else {
        return;
    };
    let row = row.clone();
    let display = editor.display_snapshot(cx);
    let snapshot = display.buffer_snapshot();
    let line = snapshot
        .offset_to_point(MultiBufferOffset(row.own_start(snapshot)))
        .row;
    let is_in_row = editor
        .selections
        .all::<Point>(&display)
        .iter()
        .all(|selection| selection.start.row == line && selection.end.row == line);
    if !is_in_row {
        editor.unregister_addon::<CarriedRow>();
        row.take_back(editor, cx);
    }
}

/// The first Enter can only offer a row at a single cursor.
fn carry_line(text: &str, selection: Range<usize>) -> Option<Change> {
    if !selection.is_empty() {
        return None;
    }
    let derivation = enclosing_derivation(text, selection.start)?;
    start_next_row(text, derivation.rows, selection.start)
}

fn start_next_row(text: &str, rows: usize, cursor: usize) -> Option<Change> {
    let line = line_at(text, cursor);
    let prefix = line_prefix(&text[line.clone()]);
    let source_start = rows.max(line.start + prefix.len());
    let source = &text[source_start..line.end];
    let row = last_row(source)?;

    let column = cursor.checked_sub(source_start)?;
    let inside_line_break = row
        .line_break
        .as_ref()
        .is_some_and(|line_break| line_break.start < column && column < line_break.end);
    if column < row.text_end || inside_line_break {
        return None;
    }

    let line_break = if row.line_break.is_some() {
        ""
    } else {
        LINE_BREAK
    };
    let before = format!("{line_break}\n{prefix}{ALIGNMENT}");
    let text = format!("{before}{}", row.right_hand_side);
    Some(Change {
        range: source_start + source.trim_end().len()..line.end,
        selection: before.len()..text.len(),
        text,
    })
}

struct Derivation<'a> {
    name: &'a str,
    /// The offset of its `\begin`.
    begin: usize,
    /// Where its first row starts, after the `\begin{…}`.
    rows: usize,
}

/// The derivation `offset` is directly inside, and not in a matrix, say,
/// within one of its rows.
fn enclosing_derivation(text: &str, offset: usize) -> Option<Derivation<'_>> {
    let mut closed = 0;
    let mut end = offset;
    loop {
        let position = text[..end].rfind(['\\', '$'])?;
        let found = &text[position..offset];
        if (found.starts_with("\\begin{") || found.starts_with("\\end{"))
            && (is_in_code_span(text, position) || is_commented(text, position))
        {
            // Only mentioned, as in "rows go in `\begin{aligned}`".
        } else if let Some(rest) = found.strip_prefix("\\begin{") {
            if closed == 0 {
                let (name, _) = rest.split_once('}')?;
                return ENVIRONMENTS.contains(&name).then_some(Derivation {
                    name,
                    begin: position,
                    rows: position + "\\begin{".len() + name.len() + "}".len(),
                });
            }
            closed -= 1;
        } else if found.starts_with("\\end{") {
            closed += 1;
        } else if text[..=position].ends_with("$$") {
            // Another formula's fence: a `\begin` before it is not ours.
            return None;
        }
        end = position;
    }
}

/// An escaped percent sign belongs to the formula.
fn is_commented(text: &str, offset: usize) -> bool {
    let mut before = &text[line_at(text, offset).start..offset];
    while let Some(token) = next_token(before) {
        if token == "%" {
            return true;
        }
        before = &before[token.len()..];
    }
    false
}

/// Whether `offset` is in inline code. Looks at its line alone, although a code
/// span can go on over a line break.
fn is_in_code_span(text: &str, offset: usize) -> bool {
    let line = line_at(text, offset);
    let mut rest = &text[line.start..line.end];
    let mut column = offset - line.start;
    while let Some(open) = rest.find('`')
        && open < column
    {
        let fence_len = backticks(&rest[open..]);
        let content = open + fence_len;
        // Only a run of the same length closes it.
        let mut close = content;
        let end = loop {
            let Some(next) = rest[close..].find('`') else {
                break content;
            };
            let run_len = backticks(&rest[close + next..]);
            close += next + run_len;
            if run_len == fence_len {
                break close;
            }
        };
        if column < end {
            return true;
        }
        rest = &rest[end..];
        column -= end;
    }
    false
}

fn backticks(text: &str) -> usize {
    text.len() - text.trim_start_matches('`').len()
}

pub(crate) fn line_at(text: &str, offset: usize) -> Range<usize> {
    let start = text[..offset].rfind('\n').map_or(0, |index| index + 1);
    let end = text[offset..]
        .find('\n')
        .map_or(text.len(), |index| offset + index);
    start..end
}

/// The quote markers and indentation a line starts with.
fn line_prefix(line: &str) -> &str {
    &line[..line.len() - line.trim_start_matches(is_prefix_character).len()]
}

struct Row {
    /// Where the row's text ends, before its `\\` and any spaces.
    text_end: usize,
    /// The `\\` with its `[…]`.
    line_break: Option<Range<usize>>,
    right_hand_side: String,
}

/// The last row in `source`, one line of a derivation without its prefix.
/// `None` when that row has nothing to carry.
fn last_row(source: &str) -> Option<Row> {
    #[derive(PartialEq)]
    enum OpeningKind {
        /// Braces and environments hide everything in them from the row.
        Group,
        /// These only hide relations, as in `P(X = 1)`.
        Bracket,
        /// `\left`, closed by a `\right` with any delimiter, or a `.` for none.
        Left,
    }
    struct Opening {
        kind: OpeningKind,
        relation_before: Option<usize>,
    }

    let mut has_alignment = false;
    let mut relation_end = None;
    let mut line_break: Option<Range<usize>> = None;
    let mut openings: Vec<Opening> = Vec::new();
    let mut labels: Vec<Range<usize>> = Vec::new();

    let mut index = 0;
    while let Some(token) = next_token(&source[index..]) {
        let start = index;
        index += token.len();
        if token.trim().is_empty() {
            continue;
        }
        if line_break.take().is_some() {
            has_alignment = false;
            relation_end = None;
            openings.clear();
        }
        let in_group = openings
            .iter()
            .any(|opening| opening.kind == OpeningKind::Group);
        match token {
            // A `\\` added after a comment would be part of it.
            "%" => return None,
            "\\\\" if !in_group => {
                let rest = &source[index..];
                if rest.starts_with('[')
                    && let Some(close) = rest.find(']')
                {
                    index += close + 1;
                }
                line_break = Some(start..index);
            }
            "&" if !in_group => {
                has_alignment = true;
                relation_end = None;
                openings.clear();
            }
            "\\tag" | "\\label" => {
                if source[index..].starts_with('*') {
                    index += 1;
                }
                if source[index..].starts_with('{') {
                    index += group_len(&source[index..])?;
                    labels.push(start..index);
                }
            }
            "\\left" | "\\right" => {
                // What follows is a delimiter, even a `<`.
                let rest = &source[index..];
                index += rest.len() - rest.trim_start().len();
                index += next_token(&source[index..]).map_or(0, str::len);
                if token == "\\left" {
                    openings.push(Opening {
                        kind: OpeningKind::Left,
                        relation_before: relation_end,
                    });
                } else if let Some(position) = openings
                    .iter()
                    .rposition(|opening| opening.kind != OpeningKind::Bracket)
                    && openings[position].kind == OpeningKind::Left
                {
                    relation_end = openings[position].relation_before;
                    openings.truncate(position);
                }
            }
            "{" | "\\begin" => openings.push(Opening {
                kind: OpeningKind::Group,
                relation_before: relation_end,
            }),
            "}" | "\\end" => {
                if let Some(position) = openings
                    .iter()
                    .rposition(|opening| opening.kind == OpeningKind::Group)
                {
                    relation_end = openings[position].relation_before;
                    openings.truncate(position);
                } else {
                    // Opened on an earlier line, so the line so far was in it.
                    has_alignment = false;
                    relation_end = None;
                    openings.clear();
                }
            }
            "(" | "[" | "\\{" => openings.push(Opening {
                kind: OpeningKind::Bracket,
                relation_before: relation_end,
            }),
            // Any of them closes any other, for intervals such as `[0, 1)`.
            ")" | "]" | "\\}" => {
                if let Some(opening) =
                    openings.pop_if(|opening| opening.kind == OpeningKind::Bracket)
                {
                    relation_end = opening.relation_before;
                }
            }
            _ if RELATIONS.contains(&token) => relation_end = Some(index),
            _ => {}
        }
    }
    if !has_alignment
        || openings
            .iter()
            .any(|opening| opening.kind == OpeningKind::Group)
    {
        return None;
    }

    let row_end = line_break
        .as_ref()
        .map_or(source.len(), |line_break| line_break.start);
    let text_end = source[..row_end].trim_end().len();
    let mut right_hand_side = String::new();
    let mut from = relation_end?;
    for label in labels {
        if label.start >= from {
            right_hand_side.push_str(&source[from..label.start]);
            from = label.end;
        }
    }
    right_hand_side.push_str(&source[from..text_end]);
    let right_hand_side = right_hand_side.trim().to_string();
    (!right_hand_side.is_empty()).then_some(Row {
        text_end,
        line_break,
        right_hand_side,
    })
}

/// The length of the `{…}` that `source` starts with.
fn group_len(source: &str) -> Option<usize> {
    let mut depth = 0;
    let mut index = 0;
    while let Some(token) = next_token(&source[index..]) {
        index += token.len();
        match token {
            "{" => depth += 1,
            "}" if depth == 1 => return Some(index),
            "}" => depth -= 1,
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{markdown_editor, parse, run, write};
    use editor::{
        actions::{Backspace, MoveRight, Newline, Paste, SelectLeft, Undo},
        test::editor_test_context::EditorTestContext,
    };
    use zed_actions::editor::{MoveDown, MoveUp};

    fn enter(marked: &str) -> Option<String> {
        let (text, selection) = parse(marked);
        let change = carry_line(&text, selection)?;
        Some(run(marked, |_, _| change.clone()))
    }

    /// Enter within an `aligned` block, given and returned as its rows alone.
    fn enter_in_aligned(rows: &str) -> Option<String> {
        let before = "$$\n\\begin{aligned}\n";
        let after = "\n\\end{aligned}\n$$";
        let result = enter(&format!("{before}{rows}{after}"))?;
        let rows = result
            .strip_prefix(before)
            .and_then(|rest| rest.strip_suffix(after))
            .expect("only the rows change");
        Some(rows.to_string())
    }

    #[test]
    fn enter_at_the_end_of_a_row_carries_its_right_hand_side() {
        assert_eq!(
            enter_in_aligned("y &= x + 1ˇ").as_deref(),
            Some("y &= x + 1 \\\\\n&= «x + 1»")
        );
        assert_eq!(
            enter_in_aligned("  y &= x + 1  ˇ ").as_deref(),
            Some("  y &= x + 1 \\\\\n  &= «x + 1»")
        );
        assert_eq!(
            enter_in_aligned("y &= λˇ").as_deref(),
            Some("y &= λ \\\\\n&= «λ»")
        );
    }

    #[test]
    fn a_line_break_already_there_is_kept_as_it_is() {
        for line_break in ["\\\\", " \\\\", " \\\\[4pt]"] {
            let expected = format!("y &= x{line_break}\n&= «x»");
            assert_eq!(
                enter_in_aligned(&format!("y &= x{line_break}ˇ")).as_ref(),
                Some(&expected)
            );
            assert_eq!(
                enter_in_aligned(&format!("y &= xˇ{line_break}")).as_ref(),
                Some(&expected)
            );
        }
        assert_eq!(enter_in_aligned("y &= x \\\\ˇ[4pt]"), None);
        assert_eq!(enter_in_aligned("y &= x \\ˇ\\"), None);
    }

    #[test]
    fn every_supported_environment_carries_and_others_do_not() {
        for name in ["aligned", "align", "align*", "split", "gathered"] {
            assert_eq!(
                enter(&format!("\\begin{{{name}}}\ny &= xˇ\n\\end{{{name}}}")),
                Some(format!(
                    "\\begin{{{name}}}\ny &= x \\\\\n&= «x»\n\\end{{{name}}}"
                ))
            );
        }
        assert_eq!(enter("\\begin{cases}\ny &= xˇ\n\\end{cases}"), None);
        assert_eq!(enter("a table & y = xˇ"), None);
        assert_eq!(
            enter("\\begin{aligned}\na &= b\n\\end{aligned}\ny &= xˇ"),
            None
        );
        assert_eq!(enter("$$\n\\begin{aligned}\n$$\n\ny &= xˇ"), None);
    }

    #[test]
    fn an_environment_named_in_inline_code_is_not_a_derivation() {
        for mention in [
            "Steps go in `\\begin{aligned}`.",
            "The `&` lines up rows in `\\begin{aligned}`.",
            "Write ``a ` b \\begin{aligned}``.",
        ] {
            assert_eq!(enter(&format!("{mention}\nR & D share = 5ˇ")), None);
        }
        assert!(enter("`a` and `b`: \\begin{aligned}\ny &= xˇ").is_some());
        assert!(enter("a stray ` before \\begin{aligned}\ny &= xˇ").is_some());
    }

    #[test]
    fn quote_markers_and_indentation_carry_over() {
        assert_eq!(
            enter("> [!note]\n> \\begin{aligned}\n> y &= xˇ\n> \\end{aligned}").as_deref(),
            Some("> [!note]\n> \\begin{aligned}\n> y &= x \\\\\n> &= «x»\n> \\end{aligned}")
        );
        assert_eq!(
            enter("> > \\begin{aligned}\n> >   y &= xˇ\n> > \\end{aligned}").as_deref(),
            Some("> > \\begin{aligned}\n> >   y &= x \\\\\n> >   &= «x»\n> > \\end{aligned}")
        );
    }

    #[test]
    fn the_right_hand_side_follows_the_last_relation_of_the_row() {
        let carried = |row: &str| {
            let result = enter_in_aligned(&format!("{row}ˇ"))?;
            let (_, carried) = result.split_once("\n&= «")?;
            Some(carried.strip_suffix('»')?.to_string())
        };
        assert_eq!(carried("y &\\approx 3.2").as_deref(), Some("3.2"));
        assert_eq!(carried("y &\\leq a < b").as_deref(), Some("b"));
        assert_eq!(carried("a &= b & c &= d").as_deref(), Some("d"));
        assert_eq!(carried("a &= b \\\\ c &= d").as_deref(), Some("d"));
        assert_eq!(
            carried("y &= \\frac{a=b}{c}").as_deref(),
            Some("\\frac{a=b}{c}")
        );
        assert_eq!(
            carried("y &= \\sum_{i=1}^{n} i").as_deref(),
            Some("\\sum_{i=1}^{n} i")
        );
        assert_eq!(carried("y &= P(X = 1)").as_deref(), Some("P(X = 1)"));
        assert_eq!(carried("I &= [0, 1) = J").as_deref(), Some("J"));
        assert_eq!(carried("I &= ]0, 1[ = J").as_deref(), Some("J"));
        assert_eq!(
            carried("y &= \\left< u \\right>").as_deref(),
            Some("\\left< u \\right>")
        );
        for group in [
            "\\left\\{ a = b \\right.",
            "\\left. a = b \\right|",
            "\\left\\langle a = (b \\right\\rangle",
            "\\left ( a = [0, 1 \\right )",
            "\\left( \\left\\{ a = b \\right. \\right)",
        ] {
            assert_eq!(carried(&format!("y &= {group}")).as_deref(), Some(group));
            assert_eq!(carried(&format!("y &= {group} = c")).as_deref(), Some("c"));
        }
        assert_eq!(
            carried("A &= \\begin{pmatrix} 1 & x = 2 \\\\ 3 & 4 \\end{pmatrix}").as_deref(),
            Some("\\begin{pmatrix} 1 & x = 2 \\\\ 3 & 4 \\end{pmatrix}")
        );
        assert_eq!(carried("y &= x \\tag{a=b}").as_deref(), Some("x"));
        assert_eq!(
            carried("y &= x \\label{eq=1}\\tag*{1}").as_deref(),
            Some("x")
        );
        assert_eq!(carried("y &= a \\& b").as_deref(), Some("a \\& b"));
    }

    #[test]
    fn a_label_stays_on_the_row_it_was_written_on() {
        assert_eq!(
            enter_in_aligned("y &= x \\tag{1}ˇ").as_deref(),
            Some("y &= x \\tag{1} \\\\\n&= «x»")
        );
    }

    #[test]
    fn rows_with_nothing_to_carry_get_the_ordinary_newline() {
        assert_eq!(enter_in_aligned("y = xˇ"), None);
        assert_eq!(enter_in_aligned("y &=ˇ"), None);
        assert_eq!(enter_in_aligned("&\\quad + cˇ"), None);
        assert_eq!(enter_in_aligned("ˇ"), None);
        assert_eq!(enter_in_aligned("y \\& = xˇ"), None);
        assert_eq!(enter_in_aligned("y &= \\frac{a}{ˇ"), None);
        assert_eq!(enter_in_aligned("y &= x % the & stepˇ"), None);
    }

    #[test]
    fn a_matrix_over_several_lines_is_not_a_row() {
        assert_eq!(
            enter_in_aligned("A &= \\begin{pmatrix}\n1 & x = 2ˇ\n\\end{pmatrix}"),
            None
        );
        assert_eq!(
            enter_in_aligned("A &= \\begin{pmatrix}\n1 & x = 2 \\end{pmatrix}ˇ"),
            None
        );
    }

    #[test]
    fn a_cursor_or_selection_inside_a_row_gets_the_ordinary_newline() {
        assert_eq!(enter_in_aligned("y &= xˇ + 1"), None);
        assert_eq!(enter_in_aligned("ˇy &= x + 1"), None);
        assert_eq!(enter_in_aligned("y &= «x + 1»"), None);
    }

    #[test]
    fn a_derivation_on_one_line_gets_the_ordinary_newline() {
        assert_eq!(enter("$$\\begin{aligned} y &= xˇ \\end{aligned}$$"), None);
        assert_eq!(enter("$$\\begin{aligned} y &= x \\end{aligned}$$ˇ"), None);
    }

    #[test]
    fn a_first_row_beside_its_begin_is_carried() {
        assert_eq!(
            enter("$$\\begin{aligned} y &= xˇ\n\\end{aligned}$$").as_deref(),
            Some("$$\\begin{aligned} y &= x \\\\\n&= «x»\n\\end{aligned}$$")
        );
    }

    #[gpui::test]
    async fn enter_on_an_untouched_carried_row_leaves_an_empty_line(cx: &mut gpui::TestAppContext) {
        let mut cx = markdown_editor(cx).await;
        for (before, after) in [
            (
                "$$\\begin{aligned} y &= xˇ\n\\end{aligned}$$",
                "$$\\begin{aligned} y &= x\n\n\\end{aligned}$$",
            ),
            (
                "\\begin{aligned}\ny &= x \\\\[4pt]ˇ\n\\end{aligned}",
                "\\begin{aligned}\ny &= x \\\\[4pt]\n\n\\end{aligned}",
            ),
            (
                "\\begin{aligned}\ny &= x \\\\ˇ\nz &= 1",
                "\\begin{aligned}\ny &= x \\\\\n\nz &= 1",
            ),
            (
                "> \\begin{aligned}\n>   y &= xˇ\n> \\end{aligned}",
                "> \\begin{aligned}\n>   y &= x\n>   \n> \\end{aligned}",
            ),
        ] {
            cx.set_state(before);
            write("\n\n", &mut cx);
            assert_eq!(cx.buffer_text(), after);
        }
    }

    #[test]
    fn enter_on_an_edited_carried_row_is_not_a_second_enter() {
        assert_eq!(enter_in_aligned("y &= x \\\\\n&= «z»"), None);
        assert_eq!(enter_in_aligned("y &= x + 1 \\\\\n&= «x» + 1"), None);
        assert_eq!(
            enter_in_aligned("y &= x \\\\\n&= zˇ").as_deref(),
            Some("y &= x \\\\\n&= z \\\\\n&= «z»")
        );
    }

    #[gpui::test]
    async fn one_undo_removes_a_carried_row(cx: &mut gpui::TestAppContext) {
        let mut cx = markdown_editor(cx).await;
        cx.set_state("> $$\n> \\begin{aligned}\n> y &= ˇ\n> \\end{aligned}\n> $$\n");
        // Tests never group edits by time, and a person typing fast always does.
        cx.update_multibuffer(|buffer, cx| {
            buffer.set_group_interval(std::time::Duration::from_secs(60), cx)
        });
        cx.update_editor(|editor, window, cx| editor.handle_input("x", window, cx));
        cx.executor().run_until_parked();

        cx.dispatch_action(Newline);
        cx.assert_editor_state(
            "> $$\n> \\begin{aligned}\n> y &= x \\\\\n> &= «xˇ»\n> \\end{aligned}\n> $$\n",
        );
        cx.dispatch_action(Newline);
        cx.assert_editor_state("> $$\n> \\begin{aligned}\n> y &= x\n> ˇ\n> \\end{aligned}\n> $$\n");
        cx.dispatch_action(Undo);
        cx.assert_editor_state(
            "> $$\n> \\begin{aligned}\n> y &= x \\\\\n> &= «xˇ»\n> \\end{aligned}\n> $$\n",
        );
        cx.dispatch_action(Undo);
        cx.assert_editor_state("> $$\n> \\begin{aligned}\n> y &= xˇ\n> \\end{aligned}\n> $$\n");
    }

    #[gpui::test]
    async fn a_bracket_typed_over_the_carried_text_replaces_it(cx: &mut gpui::TestAppContext) {
        let mut cx = markdown_editor(cx).await;
        for next_row in [
            "(a+b)c", "[a]", "{a}", "<a>", "\"a\"", "'a'", "`a`", "*a*", "~a",
        ] {
            cx.set_state("\\begin{aligned}\ny &= x + 1ˇ\n\\end{aligned}\n");
            cx.executor().run_until_parked();
            cx.dispatch_action(Newline);
            for character in next_row.chars() {
                cx.update_editor(|editor, window, cx| {
                    editor.handle_input(&character.to_string(), window, cx)
                });
            }
            cx.assert_editor_state(&format!(
                "\\begin{{aligned}}\ny &= x + 1 \\\\\n&= {next_row}ˇ\n\\end{{aligned}}\n"
            ));
        }

        // Text the person selected is still surrounded, the carried text too.
        cx.set_state("\\begin{aligned}\ny &= x + 1ˇ\n\\end{aligned}\n");
        cx.executor().run_until_parked();
        cx.dispatch_action(Newline);
        cx.dispatch_action(MoveRight);
        cx.update_editor(|editor, window, cx| {
            for _ in "x + 1".chars() {
                editor.select_left(&SelectLeft, window, cx);
            }
            editor.handle_input("(", window, cx);
        });
        cx.assert_editor_state(
            "\\begin{aligned}\ny &= x + 1 \\\\\n&= («ˇx + 1»)\n\\end{aligned}\n",
        );
    }

    #[gpui::test]
    async fn enter_in_a_code_block_does_not_carry(cx: &mut gpui::TestAppContext) {
        let mut cx = markdown_editor(cx).await;
        cx.set_state("```latex\n\\begin{aligned}\ny &= xˇ\n\\end{aligned}\n```\n");
        cx.executor().run_until_parked();
        cx.dispatch_action(Newline);
        cx.assert_editor_state("```latex\n\\begin{aligned}\ny &= x\nˇ\n\\end{aligned}\n```\n");

        // A `\begin` before the code block says nothing about the code.
        cx.set_state("An open \\begin{aligned}\n\n```c\nok = flags & mask == wantˇ");
        cx.executor().run_until_parked();
        cx.dispatch_action(Newline);
        cx.assert_editor_state("An open \\begin{aligned}\n\n```c\nok = flags & mask == want\nˇ");

        // Indented rows after a blank line look like code to markdown alone.
        cx.set_state("$$\n\\begin{aligned}\n\n    y &= xˇ\n\\end{aligned}\n$$\n");
        cx.executor().run_until_parked();
        cx.dispatch_action(Newline);
        cx.assert_editor_state(
            "$$\n\\begin{aligned}\n\n    y &= x \\\\\n    &= «xˇ»\n\\end{aligned}\n$$\n",
        );
    }

    #[gpui::test]
    async fn several_cursors_get_the_ordinary_newline(cx: &mut gpui::TestAppContext) {
        let mut cx = markdown_editor(cx).await;
        cx.set_state("\\begin{aligned}\ny &= xˇ\nz &= wˇ\n\\end{aligned}\n");
        cx.executor().run_until_parked();
        cx.dispatch_action(Newline);
        cx.assert_editor_state("\\begin{aligned}\ny &= x\nˇ\nz &= w\nˇ\n\\end{aligned}\n");
    }

    /// The rows of an `aligned` after `keys` were typed at the end of `rows`.
    fn rows_after(rows: &str, keys: &str, cx: &mut EditorTestContext) -> String {
        cx.set_state(&format!(
            "$$\n\\begin{{aligned}}\n{rows}\n\\end{{aligned}}\n$$\n"
        ));
        cx.executor().run_until_parked();
        write(keys, cx);
        rows_now(cx)
    }

    fn rows_now(cx: &mut EditorTestContext) -> String {
        let text = cx.buffer_text();
        text.strip_prefix("$$\n\\begin{aligned}\n")
            .and_then(|text| text.strip_suffix("\n\\end{aligned}\n$$\n"))
            .unwrap_or_else(|| panic!("only the rows change: {text}"))
            .to_string()
    }

    #[gpui::test]
    async fn a_formula_typed_with_all_its_signs_is_what_was_typed(cx: &mut gpui::TestAppContext) {
        let mut cx = markdown_editor(cx).await;
        for (name, rows) in [
            ("aligned", "a &= 1 \\\\\nb &= 2"),
            ("aligned", "a &= 1 \\\\\nb &= 2 \\\\\nc &= 3"),
            ("aligned", "a &= 1 \\\\[4pt]\n&= 2 \\\\\nx + y &\\approx 3"),
            ("aligned", "a &= 1 \\\\\nb & = 2"),
            ("aligned", "  a &= 1 \\\\\nb &= 2 \\\\"),
            ("align*", "a &= 1 \\\\\nb &= 2"),
            ("split", "a &= 1 \\\\\nb &= 2"),
            ("cases", "1 & x = 0 \\\\\n2 & x = 1"),
            ("matrix", "1 & 2 \\\\\n3 & 4"),
            ("pmatrix", "a &= 1 \\\\\nb &= 2"),
            ("array}{cc", "1 & x = 2 \\\\\n3 & 4"),
            ("gather", "a = 1 \\\\\nb = 2"),
            ("gathered", "a = 1 \\\\\nb = 2"),
            (
                "aligned",
                "a &= \\begin{cases} 1 & x = 0 \\\\\n2 & x = 1 \\end{cases} \\\\\nb &= 2",
            ),
        ] {
            let end = name.split('}').next().expect("it has a name");
            for (open, close) in [("$$\n", "\n$$\n"), ("$$", "$$\n")] {
                if open == "$$" && name != "aligned" {
                    continue;
                }
                let formula = format!("{open}\\begin{{{name}}}\n{rows}\n\\end{{{end}}}{close}");
                cx.set_state("ˇ");
                write(&formula, &mut cx);
                // The second row is as deep as the one above it, as anywhere in a note.
                let without_depth = |text: &str| text.replace("\n  ", "\n");
                pretty_assertions::assert_eq!(
                    without_depth(&cx.buffer_text()),
                    without_depth(&formula)
                );
            }
        }
    }

    #[gpui::test]
    async fn the_last_row_keeps_no_line_break(cx: &mut gpui::TestAppContext) {
        let mut cx = markdown_editor(cx).await;
        cx.set_state("ˇ");
        write(
            "$$\n\\begin{aligned}\na &= 1\nb &= 2\n\\end{aligned}\n$$\n",
            &mut cx,
        );
        pretty_assertions::assert_eq!(
            cx.buffer_text(),
            "$$\n\\begin{aligned}\na &= 1 \\\\\nb &= 2\n\\end{aligned}\n$$\n"
        );

        cx.set_state("> $$\n> \\begin{aligned}\n>   a &= 1ˇ\n");
        write("\n2\n\\end{aligned}\n$$", &mut cx);
        pretty_assertions::assert_eq!(
            cx.buffer_text(),
            "> $$\n> \\begin{aligned}\n>   a &= 1 \\\\\n>   &= 2\n>   \\end{aligned}\n> $$\n"
        );
    }

    #[gpui::test]
    async fn a_typed_end_takes_the_place_of_the_one_below(cx: &mut gpui::TestAppContext) {
        let mut cx = markdown_editor(cx).await;
        assert_eq!(rows_after("a &= 1ˇ", "\n\\end{aligned}", &mut cx), "a &= 1");
        cx.set_state("\\begin{aligned}\na &= 1ˇ\n\\end{cases}\n");
        write("\n\\end{aligned}", &mut cx);
        assert_eq!(
            cx.buffer_text(),
            "\\begin{aligned}\na &= 1\n\\end{aligned}\n\\end{cases}\n"
        );
    }

    #[gpui::test]
    async fn a_typed_relation_takes_the_place_of_the_one_that_is_there(
        cx: &mut gpui::TestAppContext,
    ) {
        let mut cx = markdown_editor(cx).await;
        for (typed, row) in [
            ("2", "&= 2"),
            ("= 2", "&= 2"),
            ("&= 2", "&= 2"),
            ("& = 2", "& = 2"),
            ("\\approx 3.2", "&\\approx 3.2"),
            ("\\le{3}", "&\\le{3}"),
            ("&\\leq 3", "&\\leq 3"),
            ("\\left( 3 \\right)", "&= \\left( 3 \\right)"),
            ("\\eta", "&= \\eta"),
            ("\\{ 2 \\& 3 \\}", "&= \\{ 2 \\& 3 \\}"),
            ("2 = 3", "&= 2 = 3"),
            // Another pair of columns begins behind what is written.
            ("2 && \\text{here}", "&= 2 && \\text{here}"),
            ("2 & \\text{here}", "&= 2 & \\text{here}"),
            ("2 &\\qquad b", "&= 2 &\\qquad b"),
            ("2 &\\theta", "2 &\\theta"),
            (
                "\\begin{matrix} 1 & 2 \\end{matrix}",
                "&= \\begin{matrix} 1 & 2 \\end{matrix}",
            ),
        ] {
            assert_eq!(
                rows_after("a &= 1ˇ", &format!("\n{typed}"), &mut cx),
                format!("a &= 1 \\\\\n{row}"),
                "{typed}"
            );
        }
    }

    #[gpui::test]
    async fn pasted_rows_bring_their_own_signs(cx: &mut gpui::TestAppContext) {
        let mut cx = markdown_editor(cx).await;
        for (pasted, rows) in [
            ("2", "a &= 1 \\\\\n&= 2"),
            ("b &= 2", "a &= 1 \\\\\nb &= 2"),
            ("&= 2", "a &= 1 \\\\\n&= 2"),
            ("= 2", "a &= 1 \\\\\n&= 2"),
            ("b &= 2 \\\\\nc &= 3", "a &= 1 \\\\\nb &= 2 \\\\\nc &= 3"),
            ("2 \\\\\nc &= 3", "a &= 1 \\\\\n&= 2 \\\\\nc &= 3"),
            ("\\end{aligned}", "a &= 1"),
        ] {
            rows_after("a &= 1ˇ", "\n", &mut cx);
            let carried = cx.buffer_text();
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(pasted.to_string()));
            cx.dispatch_action(Paste);
            cx.executor().run_until_parked();
            assert_eq!(rows_now(&mut cx), rows, "{pasted}");
            cx.dispatch_action(Undo);
            cx.executor().run_until_parked();
            assert_eq!(cx.buffer_text(), carried, "{pasted}");
        }
    }

    #[gpui::test]
    async fn an_untouched_row_goes_away_with_the_cursor(cx: &mut gpui::TestAppContext) {
        let mut cx = markdown_editor(cx).await;
        for (rows, left) in [
            ("a &= 1ˇ", "a &= 1"),
            ("a &= 1 \\\\ˇ", "a &= 1 \\\\"),
            ("a &= 1ˇ\nb &= 2", "a &= 1\nb &= 2"),
            ("a &= 1 \\\\ˇ\nb &= 2", "a &= 1 \\\\\nb &= 2"),
        ] {
            assert_ne!(rows_after(rows, "\n", &mut cx), left);
            cx.dispatch_action(MoveUp);
            cx.executor().run_until_parked();
            assert_eq!(rows_now(&mut cx), left);

            rows_after(rows, "\n", &mut cx);
            cx.dispatch_action(MoveDown);
            cx.executor().run_until_parked();
            assert_eq!(rows_now(&mut cx), left);

            // Emptied, it holds nothing that anybody wrote either.
            rows_after(rows, "\n", &mut cx);
            cx.dispatch_action(Backspace);
            cx.dispatch_action(MoveDown);
            cx.executor().run_until_parked();
            assert_eq!(rows_now(&mut cx), left);

            rows_after(rows, "\n", &mut cx);
            cx.dispatch_action(Backspace);
            cx.dispatch_action(Backspace);
            cx.executor().run_until_parked();
            assert_eq!(rows_now(&mut cx), left);
        }

        // Written, it stays.
        rows_after("a &= 1ˇ", "\n2", &mut cx);
        cx.dispatch_action(MoveUp);
        cx.executor().run_until_parked();
        assert_eq!(rows_now(&mut cx), "a &= 1 \\\\\n&= 2");
    }

    #[gpui::test]
    async fn one_undo_takes_back_one_step(cx: &mut gpui::TestAppContext) {
        let mut cx = markdown_editor(cx).await;
        // Somebody who types fast.
        cx.update_multibuffer(|buffer, cx| {
            buffer.set_group_interval(std::time::Duration::from_secs(60), cx)
        });
        for typed in ["2", "b &= 2", "\\end{aligned}"] {
            assert_eq!(rows_after("a &= ˇ", "1", &mut cx), "a &= 1");
            write("\n", &mut cx);
            let carried = cx.buffer_text();
            assert_eq!(rows_now(&mut cx), "a &= 1 \\\\\n&= 1");
            write(typed, &mut cx);
            assert_ne!(cx.buffer_text(), carried);
            cx.dispatch_action(Undo);
            cx.executor().run_until_parked();
            assert_eq!(cx.buffer_text(), carried, "{typed}");
            // And the same is typed again as if nothing had been.
            write(typed, &mut cx);
            let again = cx.buffer_text();
            cx.dispatch_action(Undo);
            cx.dispatch_action(Undo);
            cx.executor().run_until_parked();
            assert_eq!(rows_now(&mut cx), "a &= 1", "{typed}: {again}");
        }
    }

    #[gpui::test]
    async fn leaving_a_row_that_was_typed_as_offered_keeps_it(cx: &mut gpui::TestAppContext) {
        let mut cx = markdown_editor(cx).await;
        for typed in ["1", "&= 1", "a & b"] {
            let written = rows_after("a &= 1ˇ", &format!("\n{typed}"), &mut cx);
            cx.dispatch_action(MoveUp);
            cx.executor().run_until_parked();
            assert_eq!(rows_now(&mut cx), written, "{typed}");
        }
    }

    #[gpui::test]
    async fn enter_replaces_only_the_selection_in_a_row_that_looks_carried(
        cx: &mut gpui::TestAppContext,
    ) {
        let mut cx = markdown_editor(cx).await;
        cx.set_state("\\begin{aligned}\na &= 1 \\\\\n&= «1ˇ»\n\\end{aligned}");
        write("\n", &mut cx);
        assert!(
            cx.buffer_text().contains("a &= 1 \\\\\n&= \n"),
            "{}",
            cx.buffer_text()
        );
    }

    #[gpui::test]
    async fn a_different_end_keeps_the_end_already_in_the_note(cx: &mut gpui::TestAppContext) {
        let mut cx = markdown_editor(cx).await;
        for typed in ["\\end", "\\endless", "\\end{cases}"] {
            rows_after("a &= 1ˇ", &format!("\n{typed}"), &mut cx);
            assert!(cx.buffer_text().ends_with("\n\\end{aligned}\n$$\n"));
        }
    }

    #[gpui::test]
    async fn a_matching_end_does_not_consume_blank_lines_or_quotes(cx: &mut gpui::TestAppContext) {
        let mut cx = markdown_editor(cx).await;
        cx.set_state("\\begin{aligned}\na &= 1ˇ\n\n> \\end{aligned}\n");
        write("\n\\end{aligned}", &mut cx);
        assert!(
            cx.buffer_text().ends_with("\n\n> \\end{aligned}\n"),
            "{}",
            cx.buffer_text()
        );
    }

    #[gpui::test]
    async fn a_second_enter_keeps_a_break_already_in_the_note(cx: &mut gpui::TestAppContext) {
        let mut cx = markdown_editor(cx).await;
        assert_eq!(rows_after("a &= 1 \\\\ˇ", "\n\n", &mut cx), "a &= 1 \\\\\n");
    }

    #[gpui::test]
    async fn a_commented_begin_is_not_a_derivation(cx: &mut gpui::TestAppContext) {
        let mut cx = markdown_editor(cx).await;
        cx.set_state("$$\n% \\begin{aligned}\na &= 1ˇ\n$$");
        write("\n", &mut cx);
        assert_eq!(cx.buffer_text(), "$$\n% \\begin{aligned}\na &= 1\n\n$$");
    }

    #[gpui::test]
    async fn undo_of_enter_cannot_take_the_signs_of_the_original_row(
        cx: &mut gpui::TestAppContext,
    ) {
        let mut cx = markdown_editor(cx).await;
        rows_after("a &= 1ˇ", "\n", &mut cx);
        cx.dispatch_action(Undo);
        cx.executor().run_until_parked();
        write("&= 3", &mut cx);
        assert_eq!(rows_now(&mut cx), "a &= 1&= 3");
    }

    #[gpui::test]
    async fn a_saved_row_replaced_from_outside_stays_on_the_page(cx: &mut gpui::TestAppContext) {
        let mut cx = markdown_editor(cx).await;
        rows_after("a &= 1ˇ", "\n", &mut cx);
        let before = cx.buffer_text();
        cx.update_buffer(|buffer, cx| {
            let at = before.rfind("&= 1").unwrap();
            buffer.edit([(at..at + 4, "&= 1")], None, cx);
            // A save says at what time it wrote. Without it the page would look into its file.
            let written_at = buffer.file().and_then(|file| file.disk_state().mtime());
            buffer.did_save(buffer.version(), written_at, cx);
        });
        cx.executor().run_until_parked();
        cx.dispatch_action(MoveUp);
        cx.executor().run_until_parked();
        assert_eq!(cx.buffer_text().as_bytes(), before.as_bytes());
    }

    #[gpui::test]
    async fn composing_a_relation_over_a_carried_row_keeps_one_relation(
        cx: &mut gpui::TestAppContext,
    ) {
        use gpui::EntityInputHandler as _;
        let mut cx = markdown_editor(cx).await;
        for (temporary, committed, expected) in [("´", "é", "&= é"), ("x", "&= 4", "&= 4")] {
            let offered = rows_after("a &= 1ˇ", "\n", &mut cx);
            cx.update_editor(|editor, window, cx| {
                editor.replace_and_mark_text_in_range(None, temporary, None, window, cx);
            });
            cx.executor().run_until_parked();
            cx.update_editor(|editor, window, cx| {
                editor.replace_text_in_range(None, committed, window, cx);
            });
            cx.executor().run_until_parked();
            let written = rows_now(&mut cx);
            assert_eq!(written, format!("a &= 1 \\\\\n{expected}"));
            cx.dispatch_action(Undo);
            cx.executor().run_until_parked();
            assert_eq!(rows_now(&mut cx), offered);
            cx.dispatch_action(editor::actions::Redo);
            cx.executor().run_until_parked();
            assert_eq!(rows_now(&mut cx), written);
        }
    }

    #[gpui::test]
    async fn source_rows_in_lists_and_callouts_keep_their_prefixes(cx: &mut gpui::TestAppContext) {
        let mut cx = markdown_editor(cx).await;
        for (opening, prefix) in [("> [!note]", "> "), ("- part", "  "), ("> - part", ">   ")] {
            for environment in ["aligned", "align", "align*", "split"] {
                let before = format!(
                    "{opening}\n{prefix}$$\n{prefix}\\begin{{{environment}}}\n{prefix}a &= 1 \\tag{{i}}ˇ\n{prefix}\\end{{{environment}}}\n{prefix}$$"
                );
                for typed in [true, false] {
                    cx.set_state(&before);
                    cx.executor().run_until_parked();
                    let row = r"b &= \text{x & y}";
                    write("\n", &mut cx);
                    if typed {
                        write(row, &mut cx);
                    } else {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(row.into()));
                        cx.dispatch_action(Paste);
                        cx.executor().run_until_parked();
                    }
                    let expected = before.replace('ˇ', &format!(" \\\\\n{prefix}{row}"));
                    assert_eq!(cx.buffer_text(), expected, "typed={typed}");
                }
            }
        }
    }

    #[gpui::test]
    async fn leaving_after_adding_to_the_end_of_an_offer_keeps_the_whole_row(
        cx: &mut gpui::TestAppContext,
    ) {
        let mut cx = markdown_editor(cx).await;
        for external in [false, true] {
            let original = rows_after("a &= 1ˇ", "\n", &mut cx);
            if external {
                let at = cx.buffer_text().rfind('1').unwrap() + 1;
                cx.update_buffer(|buffer, cx| {
                    buffer.edit([(at..at, " + 2")], None, cx);
                });
            } else {
                cx.dispatch_action(editor::actions::MoveRight);
                cx.executor().run_until_parked();
                write(" + 2", &mut cx);
            }
            cx.executor().run_until_parked();
            let written = format!("{original} + 2");
            assert_eq!(rows_now(&mut cx), written);
            cx.dispatch_action(MoveUp);
            cx.executor().run_until_parked();
            assert_eq!(rows_now(&mut cx), written, "external={external}");
        }
    }
}
