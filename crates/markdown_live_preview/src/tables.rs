//! The text of a table: its lines, cells and columns.

use crate::display_lines::is_list_marks;
use editor::Editor;
use gpui::App;
use multi_buffer::{
    Anchor, MultiBufferOffset, MultiBufferRow, MultiBufferSnapshot, ToOffset as _, ToPoint as _,
};
use std::ops::Range;
use text::Point;

#[derive(Clone, PartialEq)]
pub(super) struct TableStructure {
    pub(super) header: Vec<Range<Anchor>>,
    pub(super) alignments: Vec<CellAlignment>,
    pub(super) rows: Vec<Vec<Range<Anchor>>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum CellAlignment {
    None,
    Left,
    Center,
    Right,
}

impl CellAlignment {
    pub(super) fn side(self) -> gpui::TextAlign {
        match self {
            Self::Center => gpui::TextAlign::Center,
            Self::Right => gpui::TextAlign::Right,
            Self::Left | Self::None => gpui::TextAlign::Left,
        }
    }
}

impl TableStructure {
    /// All cell ranges in reading order, for Tab navigation.
    pub(super) fn cells_in_order(&self) -> Vec<Range<Anchor>> {
        self.header
            .iter()
            .chain(self.rows.iter().flatten())
            .cloned()
            .collect()
    }
}

/// An insertion point between rows or columns: `Row(i)`/`Column(i)` means
/// "insert before index i", with i == count meaning after the last.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum TableBoundary {
    Row(usize),
    Column(usize),
}

/// A whole row or column selected via its hover handle, Obsidian-style.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum TableUnit {
    /// Data row index (the header is not selectable).
    Row(usize),
    Column(usize),
}

/// A cell as (grid row, column), where grid row 0 is the header and grid row
/// `i + 1` is data row `i`.
pub(super) type TableCellPosition = (usize, usize);

impl TableStructure {
    pub(super) fn cell_at(&self, (grid_row, column): TableCellPosition) -> Option<&Range<Anchor>> {
        match grid_row.checked_sub(1) {
            None => self.header.get(column),
            Some(row) => self.rows.get(row)?.get(column),
        }
    }
}

/// A row can be written without its first bar. Where its first cell has nothing in it, the next
/// one would then be read as the first.
pub(super) fn bar_before_empty_cell(
    snapshot: &MultiBufferSnapshot,
    start: MultiBufferOffset,
    text: &str,
) -> &'static str {
    let row = start.to_point(snapshot).row;
    let line_start = Point::new(row, 0).to_offset(snapshot);
    let is_first = text.trim().is_empty()
        && !snapshot
            .text_for_range(line_start..start)
            .any(|part| part.contains('|'));
    if is_first { "|" } else { "" }
}

pub(super) fn unescaped_table_pipes(text: &str) -> Vec<usize> {
    let mut boundaries = Vec::new();
    let mut escaped = false;
    for (offset, byte) in text.bytes().enumerate() {
        if escaped {
            escaped = false;
        } else if byte == b'\\' {
            escaped = true;
        } else if byte == b'|' {
            boundaries.push(offset);
        }
    }
    boundaries
}

/// A formula of a row that has a bar in it.
struct FormulaOverBars {
    range: Range<usize>,
    /// Two prices with the edge of a cell between them can be written like a formula too:
    /// `| $5 | 10$ |`.
    may_be_prices: bool,
}

/// The formulas of a row, read sign by sign: the parser of Markdown takes the text for a line of
/// words, where the dollar of one cell can pair with that of the next and hide a formula.
fn formulas_over_bars(row: &str) -> Vec<FormulaOverBars> {
    let mut found = Vec::new();
    if !row.contains('$') && !row.contains(r"\(") {
        return found;
    }
    let has_bar = |range: Range<usize>| !unescaped_table_pipes(&row[range]).is_empty();
    let mut brackets = inline_bracket_math(row).into_iter().peekable();
    let mut at = 0;
    while let Some(rest) = row.get(at..).filter(|rest| !rest.is_empty()) {
        while brackets.next_if(|(range, _)| range.start < at).is_some() {}
        if let Some((range, source)) = brackets.next_if(|(range, _)| range.start == at) {
            at = range.end;
            if has_bar(source) {
                found.push(FormulaOverBars {
                    range,
                    may_be_prices: false,
                });
            }
            continue;
        }
        let run_of = |sign: char| rest.len() - rest.trim_start_matches(sign).len();
        let sign = rest.chars().next().unwrap_or_default();
        match sign {
            '\\' => at += 1 + rest[1..].chars().next().map_or(0, char::len_utf8),
            '`' => {
                let ticks = run_of('`');
                // The edge of a cell also ends its code.
                at = end_of_code(row, at + ticks, ticks)
                    .filter(|end| !has_bar(at..*end))
                    .unwrap_or(at + ticks);
            }
            '$' => {
                let dollars = run_of('$').min(2);
                let source = at + dollars;
                let Some(end) = end_of_formula(row, source, dollars) else {
                    at = source;
                    continue;
                };
                let range = at..end + dollars;
                at = range.end;
                if has_bar(source..end) {
                    let may_be_prices = dollars == 1 && may_be_prices(&row[source..end]);
                    if may_be_prices {
                        // The second dollar can begin a formula: `|$5|$x$|`.
                        at = source;
                    }
                    found.push(FormulaOverBars {
                        range,
                        may_be_prices,
                    });
                }
            }
            _ => at += sign.len_utf8(),
        }
    }
    found
}

/// Where the code ends that so many backticks before `from` began.
fn end_of_code(text: &str, from: usize, ticks: usize) -> Option<usize> {
    let mut at = from;
    while let Some(next) = text[at..].find('`') {
        at += next;
        let run = text[at..].len() - text[at..].trim_start_matches('`').len();
        at += run;
        if run == ticks {
            return Some(at);
        }
    }
    None
}

/// Where the dollars are that close the formula which begins at `from`, by the rules for formulas
/// among words.
fn end_of_formula(text: &str, from: usize, dollars: usize) -> Option<usize> {
    let mut is_escaped = false;
    let end = text[from..].bytes().enumerate().find_map(|(at, byte)| {
        if is_escaped {
            is_escaped = false;
            return None;
        }
        is_escaped = byte == b'\\';
        (byte == b'$' && (dollars == 1 || text[from + at + 1..].starts_with('$')))
            .then_some(from + at)
    })?;
    let source = &text[from..end];
    let is_formula = if dollars == 1 {
        !source.is_empty() && !loose_dollars(text, source, end + 1)
    } else {
        source.contains(|sign: char| !sign.is_whitespace() && sign != '|')
    };
    is_formula.then_some(end)
}

/// Whether what is between two dollars reads like the end of one price, cells, and the beginning
/// of another: `5 | 10`, `5 each | about 7`, `5 | US`.
fn may_be_prices(source: &str) -> bool {
    let bars = unescaped_table_pipes(source);
    let (Some(first), Some(last)) = (bars.first(), bars.last()) else {
        return false;
    };
    let (first, last) = (source[..*first].trim(), source[last + 1..].trim());
    if [first, last]
        .iter()
        .any(|part| part.contains(['\\', '^', '_', '{', '}', '=', '<', '>']))
    {
        return false;
    }
    if first.is_empty() || last.is_empty() {
        // `|x|` has a second bar. A dollar alone in its cell leaves only one.
        return bars.len() == 1 || starts_with_amount(first);
    }
    let has_word = first
        .split(|character: char| !character.is_alphabetic())
        .any(|word| word.chars().count() >= 3);
    let ends_like_a_price = last.split_whitespace().last().is_some_and(|word| {
        let is_currency = word.len() >= 2 && word.bytes().all(|byte| byte.is_ascii_uppercase());
        let amount = word.trim_start_matches(|character: char| !character.is_alphanumeric());
        is_currency || is_amount(amount)
    });
    starts_with_amount(first) && (has_word || ends_like_a_price)
}

fn is_amount(word: &str) -> bool {
    word.starts_with(|character: char| character.is_ascii_digit())
        && word
            .chars()
            .all(|character| character.is_ascii_digit() || matches!(character, '.' | ',' | '\''))
}

/// Whether the text begins with a number that is a price, as in `5 each`, `1.2k` or `5/month`, and
/// not with one that belongs to a letter, as in `2x`.
fn starts_with_amount(text: &str) -> bool {
    let end = text
        .find(|character: char| {
            !character.is_ascii_digit() && !matches!(character, '.' | ',' | '\'')
        })
        .unwrap_or(text.len());
    let after = text[end..].trim_start_matches(['k', 'K', 'M']);
    text.starts_with(|character: char| character.is_ascii_digit())
        && !after.starts_with(char::is_alphabetic)
}

/// Leaves the bars that are edges of cells.
pub(super) fn exclude_math_pipes(text: &str, pipes: &mut Vec<usize>) {
    if pipes.is_empty() {
        return;
    }
    let formulas = formulas_over_bars(text);
    pipes.retain(|pipe| {
        !formulas
            .iter()
            .any(|formula| !formula.may_be_prices && formula.range.contains(pipe))
    });
}

fn table_cell_ranges(text: &str, boundaries: &[usize]) -> Vec<Range<usize>> {
    let mut segments = Vec::new();
    let mut segment_start = 0;
    for &boundary in boundaries {
        segments.push(segment_start..boundary);
        segment_start = boundary + 1;
    }
    segments.push(segment_start..text.len());
    let is_blank = |range: &Range<usize>| {
        text.get(range.clone())
            .is_none_or(|segment| segment.trim().is_empty())
    };
    if segments.len() > 1 && is_blank(&segments[0]) {
        segments.remove(0);
    }
    if segments.len() > 1 && segments.last().is_some_and(is_blank) {
        segments.pop();
    }
    segments
}

pub(super) fn table_alignments(line: &str) -> Option<Vec<CellAlignment>> {
    let trimmed = line.trim();
    if !trimmed.contains('|') {
        return None;
    }
    let trimmed = trimmed.strip_prefix('|').unwrap_or(trimmed);
    let trimmed = trimmed.strip_suffix('|').unwrap_or(trimmed);
    trimmed
        .split('|')
        .map(|cell| {
            let cell = cell.trim();
            let dashes = cell.strip_prefix(':').unwrap_or(cell);
            let dashes = dashes.strip_suffix(':').unwrap_or(dashes);
            if dashes.is_empty() || !dashes.bytes().all(|byte| byte == b'-') {
                return None;
            }
            Some(match (cell.starts_with(':'), cell.ends_with(':')) {
                (true, true) => CellAlignment::Center,
                (true, false) => CellAlignment::Left,
                (false, true) => CellAlignment::Right,
                (false, false) => CellAlignment::None,
            })
        })
        .collect()
}

/// The cells of a row of a table with so many columns, and whether bars in formulas were counted
/// with their cells to have no more than that.
pub(super) fn split_table_row_text(text: &str, columns: usize) -> (Vec<Range<usize>>, bool) {
    // The bar of a formula is never the edge of a cell: a row can have fewer cells than the table,
    // and more, and rewriting it must not tear the formula.
    let mut pipes = unescaped_table_pipes(text);
    let written = pipes.len();
    let formulas = formulas_over_bars(text);
    let in_formula = |pipe: &usize, may_be_prices: bool| {
        formulas
            .iter()
            .any(|formula| formula.may_be_prices == may_be_prices && formula.range.contains(pipe))
    };
    pipes.retain(|pipe| !in_formula(pipe, false));
    let mut cells = table_cell_ranges(text, &pipes);
    // Only where the row has too many cells is `$5 | 10$` more likely a formula than two prices.
    if cells.len() > columns {
        let mut fewer = pipes.clone();
        fewer.retain(|pipe| !in_formula(pipe, true));
        let joined = table_cell_ranges(text, &fewer);
        if fewer.len() < pipes.len() && joined.len() <= columns {
            cells = joined;
            pipes = fewer;
        }
    }
    let is_joined = pipes.len() < written && cells.len() <= columns;
    (cells, is_joined)
}

pub(super) fn table_line(snapshot: &MultiBufferSnapshot, row: u32) -> (String, MultiBufferOffset) {
    let start = Point::new(row, 0).to_offset(snapshot);
    let end = Point::new(row, snapshot.line_len(MultiBufferRow(row))).to_offset(snapshot);
    (snapshot.text_for_range(start..end).collect(), start)
}

/// Where the first cell of a row begins, after the space before it or the mark of a list.
pub(super) fn row_edge(line: &str) -> usize {
    let bar = line.find('|').unwrap_or(0);
    if is_list_marks(&line[..bar]) {
        return bar;
    }
    line.len() - line.trim_start().len()
}

/// A bar in a heading, a quote or a new list item does not give the table
/// another row. Otherwise growing the table can write over the next block.
pub(super) fn continues_table(line: &str) -> bool {
    let line = line.trim_start();
    if !line.contains('|')
        || line.starts_with('>')
        || line.starts_with("~~~")
        || line.starts_with("```")
    {
        return false;
    }
    let Some((mark, _)) = line.split_once([' ', '\t']) else {
        return true;
    };
    // With no outer bars the delimiter can itself start with a single dash.
    if mark == "-" && table_alignments(line).is_some() {
        return true;
    }
    !(mark.len() <= 6 && mark.bytes().all(|byte| byte == b'#')
        || matches!(mark, "*" | "+" | "-")
        || mark.strip_suffix(['.', ')']).is_some_and(|number| {
            (1..=9).contains(&number.len()) && number.bytes().all(|byte| byte.is_ascii_digit())
        }))
}

/// Parses the pipe table containing `near` straight from buffer text. Widget
/// click handlers must use this instead of the syntax tree: reparses are
/// asynchronous, so right after an edit the tree describes text that no
/// longer exists.
pub(super) fn parse_table_at(
    snapshot: &MultiBufferSnapshot,
    near: MultiBufferOffset,
) -> Option<(Range<MultiBufferOffset>, TableStructure)> {
    let near = near.min(snapshot.len());
    let click_row = near.to_point(snapshot).row;
    let max_row = snapshot.max_point().row;
    let is_table_line = |row: u32| -> bool {
        let (text, _) = table_line(snapshot, row);
        !text.trim().is_empty() && text.contains('|')
    };

    if !is_table_line(click_row) {
        return None;
    }
    let mut first_row = click_row;
    while first_row > 0
        && continues_table(&table_line(snapshot, first_row).0)
        && is_table_line(first_row - 1)
    {
        first_row -= 1;
    }
    let mut last_row = click_row;
    while last_row < max_row && continues_table(&table_line(snapshot, last_row + 1).0) {
        last_row += 1;
    }
    // The block may over-extend into adjacent prose that happens to contain a
    // pipe; anchor on the delimiter row and take the line above as header.
    let (delimiter_row, alignments) = (first_row + 1..=last_row)
        .find_map(|row| Some((row, table_alignments(&table_line(snapshot, row).0)?)))?;
    parse_table_rows(
        snapshot,
        delimiter_row - 1,
        alignments,
        delimiter_row + 1..=last_row,
        false,
    )
}

pub(super) fn parse_table_rows(
    snapshot: &MultiBufferSnapshot,
    header_row: u32,
    alignments: Vec<CellAlignment>,
    body_rows: impl Iterator<Item = u32>,
    require_math_header: bool,
) -> Option<(Range<MultiBufferOffset>, TableStructure)> {
    let split_row = |row| {
        let (text, start) = table_line(snapshot, row);
        // A table can begin in the line of a list's mark.
        let edge = if row == header_row {
            row_edge(&text)
        } else {
            0
        };
        let (text, start) = (&text[edge..], start + edge);
        let (cells, recovered) = split_table_row_text(text, alignments.len());
        let cells: Vec<_> = cells
            .into_iter()
            .map(|range| {
                // Outward bias lets a cell's anchors survive its own rewrite.
                snapshot.anchor_before(MultiBufferOffset(start.0 + range.start))
                    ..snapshot.anchor_after(MultiBufferOffset(start.0 + range.end))
            })
            .collect();
        (cells, recovered)
    };
    let (header, recovered) = split_row(header_row);
    if require_math_header && !recovered {
        return None;
    }
    let mut rows = Vec::new();
    let mut last_row = header_row + 1;
    for row in body_rows {
        rows.push(split_row(row).0);
        last_row = row;
    }

    let mut header = header;
    let columns = header
        .len()
        .max(rows.iter().map(|row| row.len()).max().unwrap_or(0));
    let sentinel = || Anchor::Min..Anchor::Min;
    header.resize_with(columns, sentinel);
    for row in &mut rows {
        row.resize_with(columns, sentinel);
    }

    let table_start = Point::new(header_row, 0).to_offset(snapshot);
    let table_end =
        Point::new(last_row, snapshot.line_len(MultiBufferRow(last_row))).to_offset(snapshot);
    Some((
        table_start..table_end,
        TableStructure {
            header,
            alignments,
            rows,
        },
    ))
}

/// Finds the table currently at `table_range` by parsing live buffer text.
pub(super) fn fresh_table_at(
    editor: &Editor,
    table_range: &Range<Anchor>,
    cx: &App,
) -> Option<(Range<MultiBufferOffset>, TableStructure)> {
    table_in(&editor.buffer().read(cx).snapshot(cx), table_range)
}

pub(super) fn table_in(
    snapshot: &MultiBufferSnapshot,
    table_range: &Range<Anchor>,
) -> Option<(Range<MultiBufferOffset>, TableStructure)> {
    parse_table_at(snapshot, table_range.start.to_offset(snapshot))
        .or_else(|| parse_table_at(snapshot, table_range.end.to_offset(snapshot)))
}

/// The editable table widget: rendered grid, click-to-edit cells, and
/// add-row/add-column affordances.
#[allow(clippy::too_many_arguments)]
pub(super) fn cell_math_ranges(text: &str) -> Vec<(Range<usize>, Range<usize>)> {
    let mut formulas = Vec::new();
    let mut code = Vec::new();
    let parser = pulldown_cmark::Parser::new_ext(text, pulldown_cmark::Options::ENABLE_MATH);
    for (event, range) in parser.into_offset_iter() {
        // A cell is one line, so `$$...$$` renders inline there, as it does
        // mid-line in the editor; only single-`$` math needs tight delimiters.
        let source = match event {
            pulldown_cmark::Event::Code(_) => {
                code.push(range);
                continue;
            }
            pulldown_cmark::Event::InlineMath(source) => {
                if loose_dollars(text, &source, range.end) {
                    continue;
                }
                source
            }
            pulldown_cmark::Event::DisplayMath(source) => source,
            _ => continue,
        };
        if source.trim().is_empty() {
            continue;
        }
        let delimiter = text.get(range.clone()).map_or(1, |construct| {
            construct.len() - construct.trim_start_matches('$').len()
        });
        let (Some(source_start), Some(source_end)) = (
            range.start.checked_add(delimiter),
            range.end.checked_sub(delimiter),
        ) else {
            continue;
        };
        if source_start < source_end {
            formulas.push((range, source_start..source_end));
        }
    }
    let taken: Vec<Range<usize>> = code
        .into_iter()
        .chain(formulas.iter().map(|(construct, _)| construct.clone()))
        .collect();
    for (construct, source) in inline_bracket_math(text) {
        if !taken
            .iter()
            .any(|span| span.start < construct.end && construct.start < span.end)
        {
            formulas.push((construct, source));
        }
    }
    formulas.sort_by_key(|(construct, _)| construct.start);
    formulas
}

/// The `\(...\)` formulas of one line of text, as (construct, source) byte
/// ranges. A delimiter's backslash must not itself be escaped, so `\\(` is a
/// backslash and a parenthesis.
fn inline_bracket_math(text: &str) -> Vec<(Range<usize>, Range<usize>)> {
    let is_delimiter = |index: usize, delimiter: &str| {
        text.get(index..)
            .is_some_and(|rest| rest.starts_with(delimiter))
            && text[..index]
                .bytes()
                .rev()
                .take_while(|&byte| byte == b'\\')
                .count()
                % 2
                == 0
    };
    let mut formulas = Vec::new();
    let mut search_from = 0;
    while let Some(offset) = text.get(search_from..).and_then(|rest| rest.find(r"\(")) {
        let open = search_from + offset;
        search_from = open + 2;
        if !is_delimiter(open, r"\(") {
            continue;
        }
        let mut close_search = open + 2;
        let close = loop {
            let Some(offset) = text.get(close_search..).and_then(|rest| rest.find(r"\)")) else {
                break None;
            };
            let candidate = close_search + offset;
            if is_delimiter(candidate, r"\)") {
                break Some(candidate);
            }
            close_search = candidate + 2;
        };
        let Some(close) = close else {
            break;
        };
        // As in the editor, a later opener means this one was a stray escape.
        let open = text[open + 2..close]
            .match_indices(r"\(")
            .map(|(offset, _)| open + 2 + offset)
            .filter(|&candidate| is_delimiter(candidate, r"\("))
            .last()
            .unwrap_or(open);
        if text[open + 2..close].trim().is_empty() {
            continue;
        }
        formulas.push((open..close + 2, open + 2..close));
        search_from = close + 2;
    }
    formulas
}

/// Pandoc's rule for single-`$` math: a closing `$` followed by a digit is a
/// price, not a delimiter, so "$0.20 / $0.80 ≈ **$1.00**" stays prose even
/// though `$0.80 ≈ **$` has no space inside either delimiter.
pub(super) fn loose_dollars(text: &str, source: &str, end: usize) -> bool {
    source.starts_with(char::is_whitespace)
        || source.ends_with(char::is_whitespace)
        || closes_before_digit(text, end)
}

fn closes_before_digit(text: &str, close_end: usize) -> bool {
    text.get(close_end..)
        .and_then(|rest| rest.chars().next())
        .is_some_and(|character| character.is_ascii_digit())
}
