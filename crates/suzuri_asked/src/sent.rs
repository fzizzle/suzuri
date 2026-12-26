//! What of a note goes to the agent with a question: the part it is asked in, the
//! statement of the problem, the parts around it, and then the nearest others for as
//! long as there is room.
//!
//! Properties, comments, pictures, code, paths and what is covered stay here.

use std::{collections::VecDeque, ops::Range};

use suzuri_study::one_line;

use crate::{
    agent::{About, AgentQuestion},
    read::{Reading, line_around},
};

/// All of the note that is sent, in bytes, with its headings and names.
pub(crate) const MOST: usize = 12 * 1024;
const MOST_HEADINGS: usize = 1024;
const MOST_NAMES: usize = 2 * 1024;
const MOST_ROW: usize = 600;
/// Less than this of a part says nothing.
const LEAST: usize = 200;
const GAP: &str = "\n\n[…]\n\n";

/// The question about a sign, or about the row itself where `sign` is `None`. `at` is in the row.
pub(crate) fn question(
    reading: &Reading,
    sign: Option<String>,
    at: usize,
    covered: &[Range<usize>],
) -> AgentQuestion {
    let changes = changes(reading, covered);
    AgentQuestion {
        about: match sign {
            Some(tex) => About::Sign { tex },
            None => About::Row,
        },
        row: row(reading, &changes, at),
        context: context(reading, &changes, at, covered),
    }
}

/// A piece of the note, and what is sent in its place.
type Change = (Range<usize>, String);

/// The row of a formula in dollars, or the line of text.
fn row(reading: &Reading, changes: &[Change], at: usize) -> String {
    let text = &reading.text;
    if let Some(row) = reading.row_at(at)
        && reading.study.formulas[row.formula].display
    {
        return format!(
            "$${}$$",
            one_line(&written(text, changes, row.range.clone()))
        );
    }
    let line = line_around(text, at);
    let around = if line.len() <= MOST_ROW {
        line
    } else {
        // Of a long paragraph the words around the sign.
        let start = text.floor_char_boundary(at.saturating_sub(MOST_ROW / 2));
        let end = text.floor_char_boundary(at + MOST_ROW / 2);
        start.max(line.start)..end.min(line.end)
    };
    one_line(&written(text, changes, around))
}

fn context(reading: &Reading, changes: &[Change], at: usize, covered: &[Range<usize>]) -> String {
    let text = &reading.text;
    let sections = reading.sections();
    let own = sections.partition_point(|section| section.start <= at);
    let own = own.saturating_sub(1);

    let mut top = String::new();
    let headings = reading.titles_above(at).join(" > ");
    if !headings.is_empty() {
        top += &format!("Under: {}\n\n", cut(&headings, MOST_HEADINGS));
    }
    let names = reading.names_list(covered);
    if !names.is_empty() {
        top += &format!("Names:\n{}\n\n", cut(&names, MOST_NAMES));
    }

    let mut order = vec![own];
    order.extend((0..sections.len()).filter(|section| reading.states_problem_for(*section, at)));
    order.extend(reading.sections_around(at));
    let mut others = (0..sections.len()).collect::<Vec<_>>();
    others.sort_by_key(|section| section.abs_diff(own));
    order.extend(others);

    let mut room = MOST - top.len();
    let mut taken: Vec<(usize, String)> = Vec::new();
    for section in order {
        if taken.iter().any(|(known, _)| *known == section) {
            continue;
        }
        let Some(range) = sections.get(section).cloned() else {
            continue;
        };
        let mut part = written(text, changes, range.clone());
        let left = room.saturating_sub(GAP.len());
        if section == own {
            // The rest is for the statement of the problem.
            let left = if sections.len() > 1 {
                left * 3 / 4
            } else {
                left
            };
            if part.len() > left {
                let line = line_around(text, at).start.max(range.start);
                part = around(
                    &written(text, changes, range.start..line),
                    &written(text, changes, line..range.end),
                    left,
                );
            }
        } else if part.len() > left {
            if left < LEAST {
                break;
            }
            part = cut(&part, left).to_string();
        }
        room = room.saturating_sub(part.len() + GAP.len());
        taken.push((section, part));
    }
    taken.sort_by_key(|(section, _)| *section);
    let mut last = None;
    for (section, part) in taken {
        if part.is_empty() {
            continue;
        }
        match last {
            Some(last) if last + 1 < section => top += GAP,
            Some(_) => top += "\n\n",
            None => {}
        }
        top += &part;
        last = Some(section);
    }
    top
}

/// The start of a text, up to the end of a line where that is possible.
fn cut(text: &str, most: usize) -> &str {
    if text.len() <= most {
        return text;
    }
    let start = &text[..text.floor_char_boundary(most)];
    let end = start.rfind('\n').or_else(|| start.rfind(' '));
    &start[..end.unwrap_or(start.len())]
}

/// The lines nearest to the first one of `below`.
fn around(above: &str, below: &str, most: usize) -> String {
    let mut above = above.lines().rev().peekable();
    let mut below = below.lines().peekable();
    let first = cut(below.next().unwrap_or(""), most);
    let mut left = most - first.len();
    let mut lines = VecDeque::from([first]);
    loop {
        let before = lines.len();
        if let Some(line) = below.next_if(|line| line.len() < left) {
            left -= line.len() + 1;
            lines.push_back(line);
        }
        if let Some(line) = above.next_if(|line| line.len() < left) {
            left -= line.len() + 1;
            lines.push_front(line);
        }
        if lines.len() == before {
            break;
        }
    }
    Vec::from(lines).join("\n")
}

/// A part of the note as it is sent.
fn written(text: &str, changes: &[Change], range: Range<usize>) -> String {
    let mut sent = String::new();
    let mut at = range.start;
    for (piece, instead) in changes {
        if piece.end <= at {
            continue;
        }
        if piece.start >= range.end {
            break;
        }
        if piece.start >= at {
            sent += &text[at..piece.start];
            sent += instead;
        }
        at = piece.end;
    }
    if at < range.end {
        sent += &text[at..range.end];
    }
    let mut lines: Vec<&str> = Vec::new();
    for line in sent.lines().map(str::trim_end) {
        if !line.is_empty() || lines.last().is_some_and(|last| !last.is_empty()) {
            lines.push(line);
        }
    }
    while lines.last().is_some_and(|last| last.is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}

/// All that is not sent as it stands, in the order of the note.
fn changes(reading: &Reading, covered: &[Range<usize>]) -> Vec<Change> {
    let text = &reading.text;
    let covered = covered.iter().map(|range| (range.clone(), String::new()));
    let mut changes = covered.collect::<Vec<Change>>();
    let mut formulas = reading.study.formulas.iter().peekable();
    let mut at = 0;
    if let Some(end) = end_of_properties(text) {
        changes.push((0..end, String::new()));
        at = end;
    }
    while let Some(character) = text[at..].chars().next() {
        while formulas
            .next_if(|formula| formula.range.start <= at)
            .is_some()
        {}
        if let Some(formula) = formulas.peek() {
            let dollars = if formula.display { 2 } else { 1 };
            if formula.range.start == at + dollars {
                at = formula.range.end + dollars;
                continue;
            }
        }
        let rest = &text[at..];
        let starts_line = at == 0 || text.as_bytes()[at - 1] == b'\n';
        if let Some(length) = length_of_code(rest).filter(|_| starts_line) {
            changes.push((at..at + length, String::new()));
            at += length;
            continue;
        }
        let (length, instead) = match character {
            // What is escaped begins nothing.
            '\\' => {
                let next = rest[1..].chars().next();
                at += 1 + next.map_or(0, char::len_utf8);
                continue;
            }
            '`' => {
                let run = rest.len() - rest.trim_start_matches('`').len();
                let end = rest[run..].find(&rest[..run]).map_or(0, |end| run + end);
                at += run + end;
                continue;
            }
            '%' if rest.starts_with("%%") => (length_to(rest, 2, "%%"), String::new()),
            '<' if rest.starts_with("<!--") => (length_to(rest, 4, "-->"), String::new()),
            '<' if rest.starts_with("<img") => (length_to(rest, 4, ">"), String::new()),
            '!' | '[' => match link(rest) {
                Some(link) => link,
                None => {
                    at += 1;
                    continue;
                }
            },
            _ => {
                at += character.len_utf8();
                continue;
            }
        };
        changes.push((at..at + length, instead));
        at += length;
    }
    changes.sort_by_key(|(range, _)| range.start);
    changes
}

/// Up to the end of what closes it. What nothing closes goes to the end of the note.
fn length_to(rest: &str, from: usize, close: &str) -> usize {
    rest[from..]
        .find(close)
        .map_or(rest.len(), |end| from + end + close.len())
}

fn end_of_properties(text: &str) -> Option<usize> {
    let body = text.strip_prefix("---\n")?;
    let mut at = text.len() - body.len();
    for line in body.split_inclusive('\n') {
        at += line.len();
        if line.trim_end() == "---" {
            return Some(at);
        }
    }
    None
}

/// A block of code that begins with this line, up to the line that closes it.
fn length_of_code(rest: &str) -> Option<usize> {
    let written = |line: &str| line.trim_start_matches([' ', '\t', '>']).to_string();
    let mut lines = rest.split_inclusive('\n');
    let first = lines.next()?;
    let opened = written(first);
    let fence = ["```", "~~~"].into_iter().find(|f| opened.starts_with(f))?;
    let mut length = first.len();
    for line in lines {
        length += line.len();
        if written(line).starts_with(fence) {
            break;
        }
    }
    Some(length)
}

/// How long a link or a picture is, and the words it is read as.
fn link(rest: &str) -> Option<(usize, String)> {
    let line = &rest[..rest.find('\n').unwrap_or(rest.len())];
    let is_picture = line.starts_with('!');
    let inside = line.strip_prefix('!').unwrap_or(line);
    let marks = line.len() - inside.len();
    if let Some(inside) = inside.strip_prefix("[[") {
        let end = inside.find("]]")?;
        let target = &inside[..end];
        let words = match target.rsplit_once('|') {
            Some((_, words)) => words.to_string(),
            // Not the folders before the name.
            None => {
                let name = target.rsplit('/').next().unwrap_or(target);
                name.trim_start_matches('#').replace('#', ", ")
            }
        };
        let words = if is_picture { String::new() } else { words };
        return Some((marks + 2 + end + 2, words));
    }
    let inside = inside.strip_prefix('[')?;
    let end = inside.find(']')?;
    let address = inside[end + 1..].strip_prefix('(')?;
    let length = marks + 1 + end + 2 + address.find(')')? + 1;
    let words = if is_picture { "" } else { &inside[..end] };
    Some((length, words.to_string()))
}
