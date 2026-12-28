//! One row of a derivation drawn by itself, with the place of a cursor in it.
//!
//! A row that is being written changes at every key, the others do not. Typeset
//! as the only row of an environment of the same kind, it comes out sign for
//! sign as in the whole, and it knows where its first `&` is, which is what puts
//! it under the equals signs of the others.

use std::{borrow::Cow, ops::Range};

use ratex_types::{DisplayItem, display_item::DisplayList};

use crate::{
    EDGE_EM, GLYPH_WEIGHT_EM, Ink, MathStyle, MathTheme,
    colors::ink_of,
    cover_rows::{Token, Tokens, rows_of_whole},
    sign_places::{SignPlace, draw_signs, extent},
    svg_of,
};

/// How far behind a sign the cursor stands, in shares of the size of the sign.
const BEHIND_SIGN: f64 = 0.05;
/// The same behind a `+` or `=`, which has room on both sides.
const BEHIND_OPERATOR: f64 = 0.11;
/// How far before the first sign of a group it stands.
const BEFORE_SIGN: f64 = 0.08;
/// How far the cursor reaches above and below the baseline.
const CARET_ABOVE: f64 = 0.8;
const CARET_BELOW: f64 = 0.26;

/// The engine draws the bar of a fraction this thick, and this far above the
/// baseline.
const BAR_THICKNESS: f64 = 0.04;
const BAR_ABOVE_BASELINE: f64 = 0.25;

/// Commands with which a formula, or a row of it, is more than its signs.
const NOT_IN_A_ROW: &[&str] = &[
    "def",
    "gdef",
    "edef",
    "xdef",
    "let",
    "newcommand",
    "renewcommand",
    "providecommand",
    "tag",
    "label",
    "nonumber",
    "notag",
    "hline",
    "hdashline",
    "intertext",
    "shortintertext",
    "cr",
    "newline",
    "over",
    "atop",
    "choose",
    "above",
];

/// How the rows of a formula stand to each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RowKind {
    /// At their first `&`.
    Aligned,
    /// Each in the middle.
    Gathered,
    /// The formula has one row and no environment around it.
    Single,
}

/// A formula whose rows can be opened one at a time.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenRows<'a> {
    environment: Option<&'a str>,
    pub kind: RowKind,
    pub rows: Vec<WrittenRow>,
}

/// Where a row is written.
#[derive(Clone, Debug, PartialEq)]
pub struct WrittenRow {
    /// The separator between the two cells of an aligned row.
    alignment: Option<usize>,
    /// All between the row breaks around it, with the space there.
    pub cell: Range<usize>,
    /// What is written in it. Empty, at the end of the cell's first line, for a
    /// row in which nothing is.
    pub text: Range<usize>,
    /// The `\\` after it, with the `[4pt]` that may follow. Empty for the last.
    pub line_break: Range<usize>,
}

/// The rows of a formula, or `None` when it is not one that can be opened row by
/// row: the text must be one environment of such rows and nothing else, or a
/// single row. Whether every sign of a row is known, only [`draw_row`] tells.
pub fn rows_to_open(source: &str) -> Option<OpenRows<'_>> {
    let Some((environment, rows)) = rows_of_whole(source) else {
        let is_one_row = Tokens::new(source).all(|(_, token)| match token {
            Token::Begin(_) | Token::End | Token::NextRow | Token::NextCell | Token::Comment => {
                false
            }
            Token::Command(name) => !NOT_IN_A_ROW.contains(&name),
            Token::Open | Token::Close | Token::Other => true,
        });
        return (is_one_row && !source.trim().is_empty()).then(|| OpenRows {
            environment: None,
            kind: RowKind::Single,
            rows: vec![written_row(source, 0..source.len(), source.len(), None)],
        });
    };
    let kind = match environment {
        "aligned" | "align" | "align*" => RowKind::Aligned,
        "gathered" => RowKind::Gathered,
        _ => return None,
    };
    let most_cells = match kind {
        RowKind::Aligned => 2,
        RowKind::Gathered | RowKind::Single => 1,
    };
    let mut written = Vec::with_capacity(rows.len());
    let mut rows = rows.into_iter().peekable();
    while let Some(cells) = rows.next() {
        let cell = cells.first()?.start..cells.last()?.end;
        let is_plain = Tokens::new(&source[cell.clone()]).all(|(_, token)| match token {
            Token::Begin(_) | Token::End | Token::Comment => false,
            Token::Command(name) => !NOT_IN_A_ROW.contains(&name),
            _ => true,
        });
        if cells.len() > most_cells || !is_plain {
            return None;
        }
        let next = rows
            .peek()
            .and_then(|next| next.first())
            .map_or(cell.end, |next| next.start);
        let alignment = (cells.len() == 2).then(|| cells[0].end);
        written.push(written_row(source, cell, next, alignment));
    }
    Some(OpenRows {
        environment: Some(environment),
        kind,
        rows: written,
    })
}

fn written_row(
    source: &str,
    cell: Range<usize>,
    next: usize,
    alignment: Option<usize>,
) -> WrittenRow {
    let written = &source[cell.clone()];
    let start = cell.start + written.len() - written.trim_start().len();
    let text = if start == cell.end {
        // On the line of its own that an empty row has, if it has one.
        let place = cell.start + written.rfind('\n').unwrap_or(0);
        place..place
    } else {
        start..start + written.trim().len()
    };
    WrittenRow {
        alignment,
        text,
        line_break: cell.end..next,
        cell,
    }
}

/// Enter in an open row. The edit is relative to the source between the
/// delimiters. The signs and the selection after them are in `insert`.
pub enum RowEdit<'a> {
    Newline,
    Carry {
        replace: Range<usize>,
        insert: String,
        signs: Range<usize>,
        end: usize,
        environment: &'a str,
    },
}

/// A row kept on screen while a command is being typed can span several
/// actual rows. Only the current source can say which one to carry.
pub fn next_open_row<'a>(source: &'a str, cursor: usize, prefix: &str) -> Option<RowEdit<'a>> {
    let (before, after) = source.split_at_checked(cursor)?;
    if before.ends_with('\\') && after.starts_with('\\') {
        return None;
    }
    let Some(OpenRows {
        kind,
        rows,
        environment,
    }) = rows_to_open(source)
    else {
        return Tokens::new(source)
            .any(|(_, token)| matches!(token, Token::Begin(_) | Token::End | Token::Comment))
            .then_some(RowEdit::Newline);
    };
    // Just behind the break at the end of a line still means this row.
    let at_line_end = after
        .lines()
        .next()
        .is_none_or(|line| line.trim().is_empty());
    let (index, row) = rows.iter().enumerate().find(|(_, row)| {
        (row.cell.start..=row.cell.end).contains(&cursor)
            || at_line_end
                && !row.line_break.is_empty()
                && before
                    .get(row.line_break.end..)
                    .is_some_and(|rest| rest.trim_matches([' ', '\t']).is_empty())
    })?;
    let text = &source[row.text.clone()];
    if text.is_empty() {
        return None;
    }
    // Carrying a multiline quote would erase the marks blanked out in the source.
    if text.contains('\n') && !prefix.trim().is_empty() {
        return Some(RowEdit::Newline);
    }
    let mut drawing = draw_row(text, kind, None, None, &MathTheme::default())?;
    let at = cursor.saturating_sub(row.text.start).min(text.len());
    if drawing.outside_of_words(at) != at {
        return None;
    }
    if !drawing.group_delimiters() {
        return Some(RowEdit::Newline);
    }
    if !drawing.is_certain || drawing.group_at(at).is_some() {
        return None;
    }
    let relation = drawing.relation().map(|(sign, _)| sign);
    let alignment = row.alignment.map(|offset| offset - row.text.start);
    let aligned = kind != RowKind::Gathered;
    let (signs, rest) = match relation.as_ref() {
        Some(sign) if alignment.is_none_or(|at| at <= sign.start) => {
            let start = alignment.unwrap_or(sign.start);
            let extra = if aligned && alignment.is_none() {
                "&"
            } else {
                ""
            };
            let rest = text[sign.end..].trim_start();
            (
                format!("{extra}{}", &text[start..text.len() - rest.len()]),
                rest,
            )
        }
        _ => {
            let rest = alignment.map_or(text, |at| text[at + 1..].trim_start());
            (if aligned { "&= " } else { "= " }.to_string(), rest)
        }
    };
    let mut insert = String::new();
    let replace = if kind == RowKind::Single {
        let mut first = text.to_string();
        if let Some(sign) = relation {
            first.insert(sign.start, '&');
        }
        insert = format!("\\begin{{aligned}}\n{prefix}{first} \\\\");
        row.text.clone()
    } else if row.line_break.is_empty() {
        insert.push_str(r" \\");
        row.text.end..row.text.end
    } else {
        row.line_break.end..row.line_break.end
    };
    insert.push('\n');
    insert.push_str(prefix);
    let start = insert.len();
    insert.push_str(&signs);
    let signs = start..insert.len();
    insert.push_str(rest);
    let end = insert.len();
    if kind == RowKind::Single {
        insert.push_str(&format!("\n{prefix}\\end{{aligned}}"));
    } else if rows
        .get(index + 1)
        .is_some_and(|next| !next.text.is_empty())
    {
        insert.push_str(r" \\");
    }
    // A drawing can fill in missing arguments. The actual edit must parse
    // without any of that help.
    let mut proposed = source.to_string();
    let body = if prefix.trim().is_empty() {
        Cow::Borrowed(insert.as_str())
    } else {
        Cow::Owned(insert.replace(&format!("\n{prefix}"), "\n"))
    };
    proposed.replace_range(replace.clone(), &body);
    let read = crate::literal_text::read(&proposed).ok()?;
    if !read.unknown.is_empty() {
        return None;
    }
    Some(RowEdit::Carry {
        replace,
        insert,
        signs,
        end,
        environment: environment.unwrap_or("aligned"),
    })
}

/// Where a cursor is drawn: how far from the left of the picture, and from where
/// to where, measured down from the baseline of the row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Caret {
    pub x_em: f32,
    pub top_em: f32,
    pub bottom_em: f32,
}

/// A row drawn by itself. Lengths are in em, to the side from the left of its
/// picture, and down from its baseline.
#[derive(Clone, Debug)]
pub struct DrawnRow {
    /// The room it takes among the other rows.
    pub top_em: f32,
    pub bottom_em: f32,
    /// What is drawn in that room.
    pub ink_top_em: f32,
    pub ink_bottom_em: f32,
    pub left_em: f32,
    pub right_em: f32,
    /// Its first `&`, or its right end if it has none.
    pub axis_em: f32,
    /// The picture, margin included.
    pub width_em: f32,
    pub picture_top_em: f32,
    pub picture_bottom_em: f32,
    /// Whether it is known of all that is drawn what in the text draws it. If
    /// not, a cursor could stand beside a sign that it is not at.
    pub is_certain: bool,
    /// The place in the text that was filled with a letter, which is not drawn,
    /// to know where the cursor stands in an empty group.
    pub filled: Option<usize>,
    text: String,
    groups: Vec<Group>,
    signs: Vec<SignPlace>,
    /// Size and baseline of the letter in `filled`, and its left edge.
    filling: Option<(f64, Level)>,
    list: DisplayList,
    theme: MathTheme,
}

/// Draws the row `text`. What is not finished at the `cursor`, or open at the
/// end, is left out or closed. `None` when it cannot be drawn even so.
///
/// `line_break` is the `\\` with its `[4pt]` after the row; the last row has none.
pub fn draw_row(
    text: &str,
    kind: RowKind,
    line_break: Option<&str>,
    cursor: Option<usize>,
    theme: &MathTheme,
) -> Option<DrawnRow> {
    let filled = cursor.and_then(|cursor| place_to_fill(text, cursor));
    let (head, tail) = match kind {
        RowKind::Aligned => (r"\begin{aligned}", r"\end{aligned}"),
        RowKind::Gathered => (r"\begin{gathered}", r"\end{gathered}"),
        RowKind::Single => ("", ""),
    };
    // A second row that is there and empty, for what stands between two rows.
    let line_break = line_break
        .filter(|_| kind != RowKind::Single)
        .map_or_else(String::new, |line_break| format!("{line_break}{{}}"));
    drawable(text, cursor).find_map(|(body, closing)| {
        // Space ends a command at the end of the row.
        let body = match filled {
            Some(place) => Cow::Owned(format!("{}x{}", body.get(..place)?, body.get(place..)?)),
            None => body,
        };
        let source = format!("{head}{body} {closing}{line_break}{tail}");
        let drawn = draw_signs(&source, MathStyle::Display)?;
        if drawn.has_unknown {
            return None;
        }
        let place = match kind {
            RowKind::Single => None,
            _ => Some(*drawn.rows.first()?),
        };
        let baseline = place.map_or(drawn.list.height, |row| f64::from(row.baseline_em));

        let mut filling = None;
        let mut signs = Vec::with_capacity(drawn.signs.len());
        for mut sign in drawn.signs {
            let start = sign.source.start.checked_sub(head.len())?;
            let end = sign.source.end.checked_sub(head.len())?;
            sign.top -= baseline;
            sign.bottom -= baseline;
            let shift = |at: usize| match filled {
                Some(place) if at > place => at - 1,
                _ => at,
            };
            if filled.is_some_and(|place| start == place && end == place + 1) {
                let level = level_of(&sign, &drawn.list, baseline, text)?;
                filling = Some((sign.left, level, sign.items));
                continue;
            }
            sign.source = shift(start).min(text.len())..shift(end).min(text.len());
            // What closes the row for now is not in the text.
            if !sign.source.is_empty() {
                signs.push(sign);
            }
        }
        if filled.is_some() && filling.is_none() {
            return None;
        }

        let left_out = filling
            .as_ref()
            .map_or(&[][..], |(_, _, items)| items.as_slice());
        let (mut ink, mut first) = (None::<[f64; 4]>, None::<f64>);
        for (index, item) in drawn.list.items.iter().enumerate() {
            if left_out.contains(&index) {
                continue;
            }
            let left = place_of(item).0;
            first = Some(first.map_or(left, |first| first.min(left)));
            if let Some((left, right, top, bottom)) = extent(item, false) {
                let [ink_left, ink_right, ink_top, ink_bottom] =
                    ink.unwrap_or([left, right, top, bottom]);
                ink = Some([
                    ink_left.min(left),
                    ink_right.max(right),
                    ink_top.min(top),
                    ink_bottom.max(bottom),
                ]);
            }
        }
        let axis = place.map_or(0., |row| f64::from(row.axis_em));
        let [_, ink_right, ink_top, ink_bottom] = ink.unwrap_or([axis, axis, baseline, baseline]);
        let (top, bottom) = place.map_or((0., drawn.list.height + drawn.list.depth), |row| {
            (f64::from(row.top_em), f64::from(row.bottom_em))
        });

        // The picture is only this row's, without the empty one below it.
        let height = baseline - top.min(ink_top);
        let list = DisplayList {
            items: drawn
                .list
                .items
                .iter()
                .enumerate()
                .map(|(index, item)| {
                    let mut item = item.clone();
                    if left_out.contains(&index) {
                        hide(&mut item);
                    }
                    move_down(&mut item, height - baseline);
                    item
                })
                .collect(),
            width: drawn.list.width.max(ink_right),
            height,
            depth: (ink_bottom - baseline).max(0.),
        };

        let edge = EDGE_EM;
        let em = |value: f64| value as f32;
        for sign in &mut signs {
            sign.left += edge;
            sign.right += edge;
        }
        Some(DrawnRow {
            top_em: em(top - baseline),
            bottom_em: em(bottom - baseline),
            ink_top_em: em(ink_top - baseline),
            ink_bottom_em: em(ink_bottom - baseline),
            left_em: em(first.unwrap_or(axis) + edge),
            right_em: em(ink_right + edge),
            axis_em: em(axis + edge),
            width_em: em(list.width + 2. * edge),
            picture_top_em: em(-list.height - edge),
            picture_bottom_em: em(list.depth + edge),
            is_certain: drawn.is_all_known,
            filled,
            text: text.to_string(),
            groups: groups(text),
            signs,
            filling: filling.map(|(left, level, _)| (left + edge, level)),
            list,
            theme: *theme,
        })
    })
}

impl DrawnRow {
    /// Whether this is the drawing of `text` with the cursor there.
    pub fn is_of(&self, text: &str, cursor: Option<usize>) -> bool {
        self.text == text && self.filled == cursor.and_then(|cursor| place_to_fill(text, cursor))
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// The picture without the sign that is lit, and one of that sign alone. Both
    /// have the size of the whole.
    pub fn ink(&self, lit: Option<Range<usize>>) -> (Ink, Option<String>) {
        let lit = lit.and_then(|lit| self.signs.iter().find(|sign| sign.source == lit));
        let part = |is_wanted: &dyn Fn(usize) -> bool| DisplayList {
            items: self
                .list
                .items
                .iter()
                .enumerate()
                .filter(|(index, item)| is_wanted(*index) && !is_hidden(item))
                .map(|(_, item)| item.clone())
                .collect(),
            ..self.list
        };
        let ink = |list: DisplayList| ink_of(&list, &self.theme, GLYPH_WEIGHT_EM);
        match lit {
            Some(sign) => (
                ink(part(&|index| !sign.items.contains(&index))),
                Some(svg_of(
                    &part(&|index| sign.items.contains(&index)),
                    &self.theme,
                    GLYPH_WEIGHT_EM,
                )),
            ),
            None => (ink(part(&|_| true)), None),
        }
    }

    /// The smallest sign that ends at `offset`, which is the one that is lit when
    /// the cursor is there.
    pub fn sign_before(&self, offset: usize) -> Option<Range<usize>> {
        self.signs
            .iter()
            .map(|sign| &sign.source)
            .filter(|source| source.end == offset)
            .min_by_key(|source| source.len())
            .cloned()
    }

    /// The sign that ends there, or else the one that `offset` is in or before.
    pub fn sign_at(&self, offset: usize) -> Option<Range<usize>> {
        self.sign_before(offset).or_else(|| {
            self.signs
                .iter()
                .map(|sign| &sign.source)
                .filter(|source| source.start <= offset && offset < source.end)
                .min_by_key(|source| source.len())
                .cloned()
        })
    }

    /// Where in the text a press leads. At a sign that stands between two others
    /// that is always behind it, since it is the sign one wants to change.
    pub fn offset_at(&self, x_em: f32, y_em: f32) -> Option<usize> {
        let (x, y) = (f64::from(x_em), f64::from(y_em));
        let nearest = self.signs.iter().min_by(|one, other| {
            let rank = |sign: &SignPlace| {
                let area = (sign.right - sign.left) * (sign.bottom - sign.top);
                (sign.distance(x, y), area)
            };
            let (one, other) = (rank(one), rank(other));
            one.0
                .total_cmp(&other.0)
                .then_with(|| one.1.total_cmp(&other.1))
        })?;
        let offset = if nearest.is_operator || x > (nearest.left + nearest.right) / 2. {
            nearest.source.end
        } else {
            nearest.source.start
        };
        Some(self.behind_previous(offset))
    }

    /// The same place, but behind the sign before it if only space is between.
    fn behind_previous(&self, offset: usize) -> usize {
        self.stops()
            .into_iter()
            .rfind(|stop| *stop <= offset)
            .filter(|stop| self.text[*stop..offset].trim().is_empty())
            .unwrap_or(offset)
    }

    /// The places the cursor goes to one after the other.
    pub fn stops(&self) -> Vec<usize> {
        let mut stops = vec![0];
        for group in &self.groups {
            let is_empty = self.text[group.inner.clone()].trim().is_empty();
            let has_signs = self
                .signs
                .iter()
                .any(|sign| group.inner.contains(&sign.source.start));
            if group.is_braced && (has_signs || is_empty && group.is_argument) {
                stops.push(group.inner.start);
                let rest = self.text[group.outer.end..].trim_start();
                if !rest.starts_with(['{', '^', '_']) {
                    stops.push(group.outer.end);
                }
            }
        }
        stops.extend(self.signs.iter().map(|sign| sign.source.end));
        stops.push(self.text.trim_end().len());
        stops.sort_unstable();
        // Two places with only space between them are the same.
        let mut different: Vec<usize> = Vec::with_capacity(stops.len());
        for stop in stops {
            let is_same = different
                .last()
                .is_some_and(|last| self.text[*last..stop].trim().is_empty());
            if !is_same {
                different.push(stop);
            }
        }
        different
    }

    /// Where the cursor is drawn when it is at `offset`. `None` when it is not
    /// known for certain.
    pub fn caret(&self, offset: usize) -> Option<Caret> {
        if !self.is_certain {
            return None;
        }
        if self.filled.is_some() && self.filled == place_to_fill(&self.text, offset) {
            let (left, level) = self.filling?;
            return Some(caret_at(left, level));
        }
        let offset = self.outside_of_words(offset);
        let group = self.group_at(offset);
        let is_in_group = |sign: &&SignPlace| {
            group.is_none_or(|group| {
                group.inner.start <= sign.source.start && sign.source.start < group.inner.end
            })
        };
        let before = self
            .signs
            .iter()
            .filter(is_in_group)
            .filter(|sign| sign.source.end <= offset)
            .max_by(|one, other| one.right.total_cmp(&other.right));
        let after = self
            .signs
            .iter()
            .filter(is_in_group)
            .filter(|sign| sign.source.start >= offset)
            .min_by(|one, other| one.left.total_cmp(&other.left));
        let level = self.level_at(offset, group);
        let x = match (before, after) {
            (Some(before), after) => {
                let gap = if before.is_operator && before.source.end == offset {
                    BEHIND_OPERATOR
                } else {
                    BEHIND_SIGN
                };
                let x = before.right + gap * level.scale;
                // Behind a space that was written, such as `\,`, it stands at the next sign.
                match after {
                    Some(after)
                        if after.source.start == offset
                            && !self.text[before.source.end..offset]
                                .trim_matches(|character: char| {
                                    character.is_whitespace() || character == '&'
                                })
                                .is_empty() =>
                    {
                        x.max(after.left - BEFORE_SIGN * level.scale)
                    }
                    _ => x,
                }
            }
            (None, Some(after)) => after.left - BEFORE_SIGN * level.scale,
            (None, None) => return None,
        };
        Some(caret_at(x, level))
    }

    /// The `+` and `-` that part the row into its terms.
    pub fn term_signs(&self) -> Vec<Range<usize>> {
        self.signs
            .iter()
            .filter(|sign| {
                matches!(&self.text[sign.source.clone()], "+" | "-" | r"\pm" | r"\mp")
                    && self.group_at(sign.source.start).is_none()
            })
            .map(|sign| sign.source.clone())
            .collect()
    }

    /// Where the cursor goes from `offset` in the row `from` beside this one, when
    /// it stands at `x_em` of this one: to the same term if both have as many, and
    /// else to what is nearest.
    pub fn place_beside(&self, from: &Self, offset: usize, x_em: f32) -> usize {
        let (terms, others) = (self.term_signs(), from.term_signs());
        let before = others.iter().filter(|sign| sign.end <= offset).count();
        let mut term = 0..self.text.len();
        if !terms.is_empty() && terms.len() == others.len() {
            if let Some(index) = others.iter().position(|sign| sign.end == offset)
                && let Some(sign) = terms.get(index)
            {
                return sign.end;
            }
            if let Some(sign) = before.checked_sub(1).and_then(|index| terms.get(index)) {
                term.start = sign.end;
            }
            if let Some(sign) = terms.get(before) {
                term.end = sign.start;
            }
        }
        self.stops()
            .into_iter()
            .filter(|stop| term.start <= *stop && *stop <= term.end)
            .filter_map(|stop| {
                let caret = self.caret(stop)?;
                let is_around =
                    |group: &&Group| group.inner.start <= stop && stop <= group.inner.end;
                let depth = self.groups.iter().filter(is_around).count();
                // Of two places that are as near, the outer one.
                Some((stop, (caret.x_em - x_em).abs() + 0.12 * depth as f32))
            })
            .min_by(|(_, one), (_, other)| one.total_cmp(other))
            .map_or(self.text.len(), |(stop, _)| stop)
    }

    /// Around the signs that are written in `range`: left, top, right, bottom.
    pub fn area_of(&self, range: Range<usize>) -> Option<[f32; 4]> {
        self.signs
            .iter()
            .filter(|sign| range.start <= sign.source.start && sign.source.end <= range.end)
            .map(|sign| [sign.left, sign.top, sign.right, sign.bottom].map(|length| length as f32))
            .reduce(|one, other| {
                [
                    one[0].min(other[0]),
                    one[1].min(other[1]),
                    one[2].max(other[2]),
                    one[3].max(other[3]),
                ]
            })
    }

    /// The left edge of the first equals sign or other relation that is in no
    /// group.
    pub fn relation(&self) -> Option<(Range<usize>, f32)> {
        self.signs
            .iter()
            .filter(|sign| {
                sign.is_operator
                    && self.group_at(sign.source.start).is_none()
                    && is_relation(&self.text[sign.source.clone()])
            })
            .min_by_key(|sign| sign.source.start)
            .map(|sign| (sign.source.clone(), sign.left as f32))
    }

    /// TeX groups arguments but leaves ordinary brackets as individual signs.
    /// For Enter the cursor and the relation must both be outside those pairs.
    fn group_delimiters(&mut self) -> bool {
        let mut open = Vec::new();
        let mut words = words(&self.text);
        while let Some(word) = words.next() {
            if self.group_at(word.start).is_some() {
                continue;
            }
            let sign = &self.text[word.clone()];
            let end = match sign {
                r"\left" | r"\right" => words.next().map_or(word.end, |word| word.end),
                _ => word.end,
            };
            match sign {
                "(" => open.push((")", word.start)),
                "[" => open.push(("]", word.start)),
                r"\{" => open.push((r"\}", word.start)),
                r"\left" => open.push((r"\right", word.start)),
                ")" | "]" | r"\}" | r"\right" => {
                    let Some((expected, start)) = open.pop() else {
                        return false;
                    };
                    if sign != expected {
                        return false;
                    }
                    self.groups.push(Group {
                        inner: start + 1..end,
                        outer: start..end,
                        is_braced: false,
                        is_argument: false,
                    });
                }
                _ => {}
            }
        }
        open.is_empty()
    }

    /// In the middle of a command the cursor is drawn behind what is before it.
    fn outside_of_words(&self, offset: usize) -> usize {
        words(&self.text)
            .find(|word| word.start < offset && offset < word.end)
            .map_or(offset, |word| word.start)
    }

    /// The innermost group around `offset`. Behind a script without braces one is
    /// out of it.
    fn group_at(&self, offset: usize) -> Option<&Group> {
        self.groups
            .iter()
            .filter(|group| {
                group.inner.start <= offset
                    && (offset < group.inner.end || group.is_braced && offset == group.inner.end)
            })
            .min_by_key(|group| group.inner.len())
    }

    /// The baseline and the size of what is written at `offset`.
    fn level_at(&self, offset: usize, group: Option<&Group>) -> Level {
        let row = Level {
            baseline: 0.,
            scale: 1.,
        };
        let Some(group) = group else {
            return row;
        };
        let is_direct = |sign: &&SignPlace| {
            self.group_at(sign.source.start)
                .is_some_and(|other| other.inner == group.inner)
        };
        let levels = self
            .signs
            .iter()
            .filter(is_direct)
            .filter_map(|sign| {
                let level = level_of(sign, &self.list, self.list.height, &self.text)?;
                Some((sign.source.start < offset, sign.source.start, level))
            })
            .collect::<Vec<_>>();
        let largest = levels
            .iter()
            .map(|(_, _, level)| level.scale)
            .fold(0., f64::max);
        // A prime, or a letter in a row above another, is smaller than the line it is in.
        let full_size = levels
            .iter()
            .filter(|(_, _, level)| level.scale >= largest * 0.99);
        full_size
            .clone()
            .filter(|(is_before, ..)| *is_before)
            .max_by_key(|(_, start, _)| *start)
            .or_else(|| full_size.min_by_key(|(_, start, _)| *start))
            .map(|(_, _, level)| *level)
            .or_else(|| {
                // Only what has no baseline of its own, such as a large sum.
                let signs = self
                    .signs
                    .iter()
                    .filter(|sign| group.inner.contains(&sign.source.start));
                let (top, bottom) = signs.fold(None, |extent: Option<(f64, f64)>, sign| {
                    let (top, bottom) = extent.unwrap_or((sign.top, sign.bottom));
                    Some((top.min(sign.top), bottom.max(sign.bottom)))
                })?;
                Some(Level {
                    baseline: (top + bottom) / 2. + BAR_ABOVE_BASELINE,
                    scale: 1.,
                })
            })
            .unwrap_or(row)
    }
}

/// On which line something is written, down from the baseline of the row, and how
/// large.
#[derive(Clone, Copy, Debug)]
struct Level {
    baseline: f64,
    scale: f64,
}

fn caret_at(x: f64, level: Level) -> Caret {
    Caret {
        x_em: x as f32,
        top_em: (level.baseline - CARET_ABOVE * level.scale) as f32,
        bottom_em: (level.baseline + CARET_BELOW * level.scale) as f32,
    }
}

/// The line a sign stands on, if its drawing tells. Large signs and delimiters
/// are moved off it. `baseline` is where the row's is in the drawing.
fn level_of(sign: &SignPlace, list: &DisplayList, baseline: f64, text: &str) -> Option<Level> {
    match list.items.get(*sign.items.first()?)? {
        DisplayItem::GlyphPath { y, scale, font, .. } if !font.starts_with("Size") => Some(Level {
            baseline: y - baseline,
            scale: *scale,
        }),
        DisplayItem::Line { y, thickness, .. }
            if text
                .get(sign.source.clone())
                .is_some_and(|written| written.trim_start_matches('\\').contains("frac")) =>
        {
            let scale = thickness / BAR_THICKNESS;
            Some(Level {
                baseline: y - baseline + BAR_ABOVE_BASELINE * scale,
                scale,
            })
        }
        _ => None,
    }
}

fn is_relation(sign: &str) -> bool {
    !matches!(
        sign,
        "+" | "-"
            | "*"
            | "/"
            | r"\pm"
            | r"\mp"
            | r"\cdot"
            | r"\times"
            | r"\div"
            | r"\circ"
            | r"\ast"
            | r"\star"
            | r"\bullet"
            | r"\oplus"
            | r"\otimes"
            | r"\wedge"
            | r"\vee"
            | r"\cap"
            | r"\cup"
            | r"\setminus"
    )
}

/// What one writes in: the argument of a command or a script.
#[derive(Clone, Debug)]
struct Group {
    inner: Range<usize>,
    outer: Range<usize>,
    is_braced: bool,
    /// Whether a command or a script takes it.
    is_argument: bool,
}

/// Commands, and single characters that are not space.
fn words(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut position = 0;
    std::iter::from_fn(move || {
        position += text[position..].len() - text[position..].trim_start().len();
        let start = position;
        let mut characters = text[start..].chars();
        let first = characters.next()?;
        position += first.len_utf8();
        if first == '\\' {
            let letters = characters
                .clone()
                .take_while(char::is_ascii_alphabetic)
                .count();
            position += if letters > 0 {
                letters
            } else {
                characters.next().map_or(0, char::len_utf8)
            };
        }
        Some(start..position)
    })
}

fn groups(text: &str) -> Vec<Group> {
    let mut groups = Vec::new();
    let mut open: Vec<(usize, bool)> = Vec::new();
    let mut previous = "";
    for word in words(text) {
        let written = &text[word.clone()];
        let is_after_script = matches!(previous, "^" | "_");
        match written {
            "{" => {
                let is_argument = is_after_script
                    || previous == "}"
                    || previous
                        .strip_prefix('\\')
                        .is_some_and(|name| name.starts_with(|c: char| c.is_ascii_alphabetic()));
                open.push((word.start, is_argument));
            }
            "}" => {
                if let Some((start, is_argument)) = open.pop() {
                    groups.push(Group {
                        inner: start + 1..word.start,
                        outer: start..word.end,
                        is_braced: true,
                        is_argument,
                    });
                }
            }
            _ if is_after_script => groups.push(Group {
                inner: word.clone(),
                outer: word,
                is_braced: false,
                is_argument: true,
            }),
            _ => {}
        }
        previous = written;
    }
    groups
}

/// The place at the cursor where nothing is drawn, so that nothing tells where
/// the cursor stands: an empty group, a script that was only begun, an empty row.
fn place_to_fill(text: &str, cursor: usize) -> Option<usize> {
    let before = text.get(..cursor)?.trim_end();
    let after = text.get(cursor..)?.trim_start();
    if text.trim().is_empty() {
        return Some(cursor);
    }
    let is_escaped = |before: &str| {
        let slashes = before.len() - before.trim_end_matches('\\').len();
        slashes % 2 == 1
    };
    let script = before.strip_suffix(['^', '_']);
    if script.is_some_and(|before| !is_escaped(before))
        && !after.starts_with(|character: char| {
            character.is_alphanumeric() || matches!(character, '{' | '\\' | '(' | '[' | '*' | '\'')
        })
    {
        return Some(cursor);
    }
    let group = before
        .strip_suffix('{')
        .filter(|_| after.starts_with('}'))?;
    let group_start = group.len();
    let is_argument = groups(text)
        .iter()
        .any(|group| group.outer.start == group_start && group.is_argument);
    (is_argument && !is_escaped(group)).then_some(cursor)
}

/// The row as it is written, and then with what is not finished at the cursor
/// left out and what is open closed: each with what is to be put behind it. All
/// have the signs where the row has them.
fn drawable(
    text: &str,
    cursor: Option<usize>,
) -> impl Iterator<Item = (Cow<'_, str>, String)> + '_ {
    let unfinished = cursor.and_then(|cursor| {
        words(text).find(|word| {
            word.start < cursor && cursor <= word.end && text[word.clone()].starts_with('\\')
        })
    });
    let without_unfinished = unfinished.map(|word| {
        Cow::Owned(format!(
            "{}{}{}",
            &text[..word.start],
            " ".repeat(word.len()),
            &text[word.end..]
        ))
    });
    std::iter::once(Cow::Borrowed(text))
        .chain(without_unfinished)
        .flat_map(|text| {
            let (mut braces, mut brackets) = (0usize, 0usize);
            for word in words(&text) {
                match &text[word] {
                    "{" => braces += 1,
                    "}" => braces = braces.saturating_sub(1),
                    r"\left" => brackets += 1,
                    r"\right" => brackets = brackets.saturating_sub(1),
                    _ => {}
                }
            }
            let (braces, brackets) = ("}".repeat(braces), r"\right.".repeat(brackets));
            // `\frac` waits for two arguments, inside the open braces or behind them.
            [("", ""), ("", "{}"), ("{}", ""), ("{}{}", ""), ("", "{}{}")]
                .into_iter()
                .map(move |(inside, behind)| {
                    let closing = format!("{inside}{braces}{behind}{brackets}");
                    (text.clone(), closing)
                })
        })
}

fn place_of(item: &DisplayItem) -> (f64, f64) {
    match item {
        DisplayItem::GlyphPath { x, y, .. }
        | DisplayItem::Line { x, y, .. }
        | DisplayItem::Rect { x, y, .. }
        | DisplayItem::Path { x, y, .. } => (*x, *y),
    }
}

fn move_down(item: &mut DisplayItem, by: f64) {
    match item {
        DisplayItem::GlyphPath { y, .. }
        | DisplayItem::Line { y, .. }
        | DisplayItem::Rect { y, .. }
        | DisplayItem::Path { y, .. } => *y += by,
    }
}

/// Takes the item out of the drawing but not out of the list, whose numbers the
/// signs keep.
fn hide(item: &mut DisplayItem) {
    match item {
        DisplayItem::GlyphPath { color, .. }
        | DisplayItem::Line { color, .. }
        | DisplayItem::Rect { color, .. }
        | DisplayItem::Path { color, .. } => color.a = 0.,
    }
}

fn is_hidden(item: &DisplayItem) -> bool {
    let (DisplayItem::GlyphPath { color, .. }
    | DisplayItem::Line { color, .. }
    | DisplayItem::Rect { color, .. }
    | DisplayItem::Path { color, .. }) = item;
    color.a == 0.
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_to_svg;

    /// Rows of invented derivations with what notes are full of.
    const ROWS: [&str; 10] = [
        r"m \ddot{x} &= -k x + F_0 \cos(\omega t)",
        r"&= \frac{p V}{n R} - \frac{a_{1}}{2}",
        r"q &= h A \left(T_s - T_\infty\right)",
        r"&= \sqrt{g h} \, t^2 + v_0",
        r"\Delta s &= c_p \ln \frac{T_2}{T_1} - R \ln \frac{p_2}{p_1}",
        r"&= \int_0^{H} \rho g z \, dz",
        r"\sum_{i=1}^{n} w_i &\approx 1 + e^{-\beta t}",
        r"f'(z) &= 3 z^{2} - 4 z + 7",
        r"&= -\frac{1}{2} \left[ \frac{c}{d} + 6 \right]",
        r"Nu &= 0.023 \, Re^{0.8} Pr^{0.4}",
    ];

    fn draw(row: &str, cursor: Option<usize>) -> DrawnRow {
        draw_row(
            row,
            RowKind::Aligned,
            Some(r"\\"),
            cursor,
            &MathTheme::default(),
        )
        .unwrap_or_else(|| panic!("{row} should be drawn"))
    }

    fn block(rows: &[&str]) -> String {
        format!(
            "\\begin{{aligned}}\n  {}\n\\end{{aligned}}",
            rows.join(" \\\\\n  ")
        )
    }

    #[test]
    fn every_sign_is_known_and_a_press_on_it_finds_the_cursor_there() {
        for row in ROWS {
            let drawn = draw(row, None);
            assert!(drawn.is_certain, "{row}");
            for sign in &drawn.signs {
                let (x, y) = (
                    sign.left + (sign.right - sign.left) * 0.9,
                    (sign.top + sign.bottom) / 2.,
                );
                // What is drawn over it is pressed instead, as what is under a root.
                let is_on_top = drawn.signs.iter().all(|other| {
                    other.source == sign.source
                        || other.distance(x, y) > 0.
                        || (other.right - other.left) * (other.bottom - other.top)
                            > (sign.right - sign.left) * (sign.bottom - sign.top)
                });
                if !is_on_top {
                    continue;
                }
                let written = &row[sign.source.clone()];
                let offset = drawn
                    .offset_at(x as f32, y as f32)
                    .unwrap_or_else(|| panic!("{written} in {row}"));
                assert_eq!(offset, sign.source.end, "{written} in {row}");
                let caret = drawn
                    .caret(offset)
                    .unwrap_or_else(|| panic!("no cursor behind {written} in {row}"));
                assert!(
                    f64::from(caret.x_em) >= sign.right - 0.01 || written.starts_with(r"\sqrt"),
                    "{written} in {row}: {caret:?} {sign:?}"
                );
                assert!(
                    f64::from(caret.x_em) <= sign.right + 0.45,
                    "{written} in {row}: {caret:?} {sign:?}"
                );
            }
        }
    }

    #[test]
    fn every_place_the_cursor_goes_to_has_a_place_in_the_drawing() {
        for row in ROWS {
            let drawn = draw(row, None);
            let stops = drawn.stops();
            assert_eq!(stops.last(), Some(&row.len()), "{row}");
            for stop in stops {
                let caret = drawn.caret(stop);
                assert!(caret.is_some(), "{}ˇ{}", &row[..stop], &row[stop..]);
            }
        }
    }

    #[test]
    fn the_cursor_is_as_high_as_what_is_written_there() {
        let row = r"&= x^{2} + \frac{a}{b}";
        let drawn = draw(row, None);
        let at = |before: &str| {
            let offset = row.find(before).expect("it is in the row") + before.len();
            drawn.caret(offset).expect("a cursor")
        };
        let height = |caret: Caret| caret.bottom_em - caret.top_em;
        assert!(height(at("x^{2")) < height(at("x")) * 0.8);
        assert!(at("x^{2").bottom_em < at("x").bottom_em - 0.2);
        assert_eq!(at("x^{2}").bottom_em, at("x").bottom_em);
        assert!(at(r"\frac{a").bottom_em < 0., "above the bar");
        assert!(at(r"{b").top_em > -0.3, "below the bar");
        assert_eq!(at("{b}").bottom_em, at("x").bottom_em);
    }

    #[test]
    fn a_row_alone_stands_as_in_the_whole() {
        let source = block(&ROWS);
        let whole = render_to_svg(&source, MathStyle::Display, &MathTheme::default())
            .expect("it should render");
        let open = rows_to_open(&source).expect("its rows can be opened");
        assert_eq!(open.kind, RowKind::Aligned);
        assert_eq!(open.rows.len(), whole.rows.len());
        for (index, (written, place)) in open.rows.iter().zip(&whole.rows).enumerate() {
            let row = &source[written.text.clone()];
            assert_eq!(row, ROWS[index]);
            let line_break = &source[written.line_break.clone()];
            let drawn = draw_row(
                row,
                open.kind,
                (!line_break.is_empty()).then_some(line_break),
                None,
                &MathTheme::default(),
            )
            .expect("it should be drawn");
            for (what, alone, in_whole) in [
                ("top", drawn.top_em, place.top_em - place.baseline_em),
                (
                    "bottom",
                    drawn.bottom_em,
                    place.bottom_em - place.baseline_em,
                ),
                (
                    "ink",
                    drawn.ink_bottom_em,
                    place.ink_bottom_em - place.baseline_em,
                ),
                (
                    "left",
                    drawn.left_em - drawn.axis_em,
                    place.left_em - place.axis_em,
                ),
            ] {
                assert!(
                    (alone - in_whole).abs() < 0.005,
                    "{what} of {row}: {alone} alone and {in_whole} in the whole"
                );
            }
        }
    }

    #[test]
    fn a_half_written_row_is_drawn() {
        for (row, cursor) in [
            ("&= a + ", 7),
            (r"&= \fra", 7),
            (r"&= \frac{a}", 11),
            (r"&= \frac{a", 10),
            (r"&= \left( a", 11),
            (r"&= x^ + 1", 5),
            (r"&= \alp + 1", 7),
            ("", 0),
            ("&= ", 3),
        ] {
            let drawn = draw(row, Some(cursor));
            assert!(
                drawn.caret(cursor).is_some(),
                "{}ˇ{}",
                &row[..cursor],
                &row[cursor..]
            );
        }
    }

    #[test]
    fn the_cursor_stands_in_an_empty_group_and_nothing_is_drawn_there() {
        let row = r"&= \frac{}{b}";
        let cursor = r"&= \frac{".len();
        let drawn = draw(row, Some(cursor));
        assert_eq!(drawn.filled, Some(cursor));
        assert!(
            drawn
                .caret(cursor)
                .is_some_and(|caret| caret.bottom_em < 0.)
        );
        assert_eq!(
            drawn.ink(None).0.svg.matches("<path").count(),
            draw(row, None).ink(None).0.svg.matches("<path").count()
        );
        assert!(drawn.is_of(row, Some(cursor)));
        assert!(!drawn.is_of(row, None));
    }

    #[test]
    fn a_lit_sign_and_the_rest_are_the_whole() {
        let row = r"&= a - \frac{b}{c}";
        let drawn = draw(row, None);
        let lit = drawn.sign_before(6).expect("the minus ends there");
        assert_eq!(&row[lit.clone()], "-");
        let paths = |svg: &str| svg.matches("<path").count() + svg.matches("<rect").count();
        let whole = drawn.ink(None).0.svg;
        let (rest, lit) = drawn.ink(Some(lit));
        let lit = lit.expect("the minus");
        assert_eq!(paths(&lit), 1);
        assert_eq!(paths(&rest.svg) + 1, paths(&whole));
    }

    #[test]
    fn a_row_down_the_cursor_is_at_the_same_term() {
        let (one, other) = (
            r"&= 1 - 6 s^2 - 4 s^3 + 9",
            r"&= \left( 1 - 2 - 1 + \frac{9}{5} \right)",
        );
        let (above, below) = (draw(one, None), draw(other, None));
        let behind_minus = one.find("- 4").expect("it is there") + 1;
        let x = above.caret(behind_minus).expect("a cursor").x_em;
        let place = below.place_beside(&above, behind_minus, x);
        assert_eq!(&other[..place], r"&= \left( 1 - 2 -");
        assert_eq!(above.place_beside(&below, place, 0.), behind_minus);

        // With other terms it is what stands below.
        let short = draw(r"&= \frac{-5}{7}", None);
        let place = short.place_beside(&above, behind_minus, 1.6);
        assert!(place > 2, "{place}");
    }

    #[test]
    fn what_cannot_be_opened_row_by_row() {
        for source in [
            r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}",
            r"\begin{cases} a \\ b \end{cases}",
            r"\begin{aligned} a &= \begin{pmatrix} F \\ G \end{pmatrix} \\ &= c \end{aligned}",
            r"\begin{aligned} a &= b & c &= d \end{aligned}",
            r"y = \begin{aligned} a &= b \\ &= c \end{aligned}",
            "\\begin{aligned} a &= b % why \n \\\\ &= c \\end{aligned}",
            r"\begin{align} a &= b \tag{3} \\ &= c \end{align}",
            r"\def\half{\frac{1}{2}} \half x",
            r"a = b \\ c = d",
            "",
        ] {
            assert_eq!(rows_to_open(source), None, "{source}");
        }
        for source in [
            r"\begin{gathered} a \\ b \end{gathered}",
            r"\begin{align*} a &= b \\ &= c \end{align*}",
            r"E = m c^2",
        ] {
            assert!(rows_to_open(source).is_some(), "{source}");
        }
    }

    #[test]
    fn a_half_typed_command_does_not_draw() {
        let theme = MathTheme::default();
        assert!(draw_row(r"&= \fra", RowKind::Aligned, None, None, &theme).is_none());
        assert!(draw_row(r"&= \foo + 1", RowKind::Aligned, None, Some(11), &theme).is_none());
        assert!(draw_row(r"a + \foo", RowKind::Single, None, None, &theme).is_none());
        // With the cursor at the end of `\fra`, the unfinished word is left out rather than drawn
        // as code letters.
        let half = draw(r"&= \fra", Some(7));
        assert_eq!(half.ink(None).0, draw("&= ", Some(3)).ink(None).0);
    }

    #[test]
    fn an_empty_row_has_a_place_to_write_in() {
        let source = "\\begin{aligned}\n a &= b \\\\\n \n\\end{aligned}";
        let rows = rows_to_open(source).expect("two rows").rows;
        assert_eq!(rows.len(), 2);
        assert!(rows[1].text.is_empty());
        assert_eq!(&source[rows[1].text.end..], "\n\\end{aligned}");
        assert_eq!(&source[rows[0].line_break.clone()], r"\\");
    }
}
