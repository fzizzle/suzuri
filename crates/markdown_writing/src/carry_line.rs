//! Enter at the end of a row in an aligned derivation starts the next row
//! from the last right-hand side, which is what the next step is written from.

use std::ops::Range;

use editor::Editor;
use gpui::{Context, Window};
use language::Point;
use multi_buffer::{MultiBufferOffset, MultiBufferRow};

use crate::{Change, apply_changes, enclosing_block};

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
const LINE_BREAK: &str = " \\\\";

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
    let begin_in_code = enclosing_derivation(&text, selection.start.0)
        .and_then(|derivation| block_at(derivation.begin))
        .is_some_and(|block| matches!(block, "fenced_code_block" | "indented_code_block"));
    if row_in_code || begin_in_code {
        return false;
    }

    // Enter soon after typing would join the typing's undo step, and undoing
    // the carried row would take the row it came from along.
    editor.finalize_last_transaction(cx);
    apply_changes(editor, vec![change], window, cx);
    // A next row often starts with a bracket, which would otherwise be put
    // around the carried text instead of replacing it.
    editor.suspend_auto_surround();
    true
}

/// What Enter does in a derivation: at the end of a row it starts the next one
/// with the same right-hand side, selected so that typing replaces it, and
/// with that text still selected it takes the carried row away again. `None`
/// when Enter should do what it does everywhere else.
pub(crate) fn carry_line(text: &str, selection: Range<usize>) -> Option<Change> {
    let derivation = enclosing_derivation(text, selection.start)?;
    if selection.is_empty() {
        start_next_row(text, derivation.rows, selection.start)
    } else {
        remove_carried_row(text, derivation.rows, selection)
    }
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

fn remove_carried_row(text: &str, rows: usize, selection: Range<usize>) -> Option<Change> {
    let line = line_at(text, selection.start);
    let prefix = line_prefix(&text[line.clone()]);
    let carried = text[line.start + prefix.len()..line.end].strip_prefix(ALIGNMENT)?;
    if selection != (line.end - carried.len()..line.end) {
        return None;
    }

    let previous = line_at(text, line.start.checked_sub(1)?);
    let previous_prefix = line_prefix(&text[previous.clone()]);
    let previous_source = rows.max(previous.start + previous_prefix.len())..previous.end;
    let previous_row = last_row(text.get(previous_source)?)?;
    if previous_row.line_break.is_none() || previous_row.right_hand_side != carried {
        return None;
    }

    // Before `\end` the line break has no row left to separate.
    let is_last_row = text[line.end..]
        .trim_start_matches(|character| character == '\n' || is_prefix_character(character))
        .starts_with("\\end{");
    let start = match text[previous.clone()].strip_suffix(LINE_BREAK) {
        Some(row) if is_last_row => previous.start + row.len(),
        _ => previous.end,
    };
    let text = format!("\n{prefix}");
    Some(Change {
        range: start..line.end,
        selection: text.len()..text.len(),
        text,
    })
}

struct Derivation {
    /// The offset of its `\begin`.
    begin: usize,
    /// Where its first row starts, after the `\begin{…}`.
    rows: usize,
}

/// The derivation `offset` is directly inside, and not in a matrix, say,
/// within one of its rows.
fn enclosing_derivation(text: &str, offset: usize) -> Option<Derivation> {
    let mut closed = 0;
    let mut end = offset;
    loop {
        let position = text[..end].rfind(['\\', '$'])?;
        let found = &text[position..offset];
        if (found.starts_with("\\begin{") || found.starts_with("\\end{"))
            && is_in_code_span(text, position)
        {
            // Only mentioned, as in "rows go in `\begin{aligned}`".
        } else if let Some(rest) = found.strip_prefix("\\begin{") {
            if closed == 0 {
                let (name, _) = rest.split_once('}')?;
                return ENVIRONMENTS.contains(&name).then_some(Derivation {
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

fn line_at(text: &str, offset: usize) -> Range<usize> {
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

fn is_prefix_character(character: char) -> bool {
    matches!(character, ' ' | '\t' | '>')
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

/// A command such as `\frac` or `\\`, or a single character.
fn next_token(source: &str) -> Option<&str> {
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
    use crate::tests::{parse, run};
    use editor::{
        actions::{MoveRight, Newline, SelectLeft, Undo},
        test::editor_test_context::EditorTestContext,
    };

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
        assert_eq!(
            enter("$$\\begin{aligned} y &= x \\\\\n&= «x»\n\\end{aligned}$$").as_deref(),
            Some("$$\\begin{aligned} y &= x\nˇ\n\\end{aligned}$$")
        );
    }

    #[test]
    fn enter_on_an_untouched_carried_row_leaves_an_empty_line() {
        assert_eq!(
            enter_in_aligned("y &= x \\\\\n&= «x»").as_deref(),
            Some("y &= x\nˇ")
        );
        assert_eq!(
            enter_in_aligned("y &= x \\\\[4pt]\n&= «x»").as_deref(),
            Some("y &= x \\\\[4pt]\nˇ")
        );
        assert_eq!(
            enter_in_aligned("y &= x \\\\\n&= «x»\nz &= 1").as_deref(),
            Some("y &= x \\\\\nˇ\nz &= 1")
        );
        assert_eq!(
            enter("> \\begin{aligned}\n>   y &= x \\\\\n>   &= «x»\n> \\end{aligned}").as_deref(),
            Some("> \\begin{aligned}\n>   y &= x\n>   ˇ\n> \\end{aligned}")
        );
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

    async fn markdown_editor(cx: &mut gpui::TestAppContext) -> EditorTestContext {
        cx.update(|cx| {
            let store = settings::SettingsStore::test(cx);
            cx.set_global(store);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
            crate::init(cx);
        });
        let mut cx = EditorTestContext::new(cx).await;
        cx.update_buffer(|buffer, cx| buffer.set_language(Some(language::markdown_lang()), cx));
        cx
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
}
