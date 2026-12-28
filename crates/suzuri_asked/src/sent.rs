//! What of a note goes to the agent with a question: the part it is asked in, the
//! statement of the problem, the parts around it, and then the nearest others for as
//! long as there is room.
//!
//! Properties, comments, pictures, paths and what is covered stay here. Which words those are
//! says [`suzuri_study::outgoing`], for a talk too.

use std::{collections::VecDeque, ops::Range};

use suzuri_study::{
    one_line,
    outgoing::{self, Change, fragment, written},
    parts::plain,
};

use crate::{
    agent::{About, AgentQuestion, CLOSED},
    read::{Reading, line_around},
};

/// All of the note that is sent, in bytes, with its headings and names.
pub(crate) const MOST: usize = 12 * 1024;
const MOST_HEADINGS: usize = 1024;
const MOST_NAMES: usize = 2 * 1024;
const MOST_ROW: usize = 600;
/// More than for text, since half a matrix would be read as another one.
pub(crate) const MOST_FORMULA: usize = 4 * 1024;
/// Less than this of a part says nothing.
const LEAST: usize = 200;
const GAP: &str = "\n\n[…]\n\n";
/// Where a line or a part was cut off.
const CUT: &str = "[…]";

/// The question about a sign, or about the row itself where `sign` is `None`. `at` is in the row.
/// `folded` are the lines of the note that stand in a box closed on the page.
pub(crate) fn question(
    reading: &Reading,
    sign: Option<String>,
    at: usize,
    covered: &[Range<usize>],
    folded: &[Range<usize>],
) -> AgentQuestion {
    let changes = outgoing::changes(&reading.text, &reading.study.formulas, covered);
    AgentQuestion {
        about: match sign {
            Some(tex) => About::Sign {
                tex: cut(&outgoing::sign(&tex), MOST_FORMULA),
            },
            None => About::Row,
        },
        row: row(reading, &changes, at),
        context: context(reading, &changes, at, covered, folded),
    }
}

/// The row of a formula in dollars, or the line of text.
fn row(reading: &Reading, changes: &[Change], at: usize) -> String {
    let text = &reading.text;
    let formula = reading
        .row_at(at)
        .filter(|row| reading.study.formulas[row.formula].display);
    let line = formula.map_or_else(|| line_around(text, at), |row| row.range.clone());
    let most = if formula.is_some() {
        MOST_FORMULA
    } else {
        MOST_ROW
    };
    let piece = piece_around(reading, &line, at, most);
    let mut words = one_line(&written(text, changes, piece.clone()));
    if piece.start > line.start {
        words = format!("{CUT} {words}");
    }
    if piece.end < line.end {
        words = format!("{words} {CUT}");
    }
    if formula.is_some() {
        format!("$${words}$$")
    } else {
        words
    }
}

/// Of a long line the words around the sign, with whole formulas between them.
fn piece_around(reading: &Reading, line: &Range<usize>, at: usize, most: usize) -> Range<usize> {
    if line.len() <= most {
        return line.clone();
    }
    let text = &reading.text;
    let at = text.floor_char_boundary(at);
    let mut start = line.start;
    if at > line.start + most / 2 {
        start = text.floor_char_boundary(at - most / 2);
        start += text[start..at].find(' ').unwrap_or(0);
    }
    let mut end = line.end;
    if at + most / 2 < line.end {
        end = text.floor_char_boundary(at + most / 2);
        end = text[at..end].rfind(' ').map_or(end, |space| at + space);
    }
    let formulas = reading.study.formulas.iter();
    for formula in formulas.filter(|formula| !formula.display) {
        let whole = formula.range.start.saturating_sub(1)..formula.range.end + 1;
        if whole.len() > MOST_FORMULA {
            continue;
        }
        if whole.contains(&start) {
            start = whole.start;
        }
        if whole.start < end && end < whole.end {
            end = whole.end;
        }
    }
    start.max(line.start)..end.min(line.end)
}

fn context(
    reading: &Reading,
    changes: &[Change],
    at: usize,
    covered: &[Range<usize>],
    folded: &[Range<usize>],
) -> String {
    let text = &reading.text;
    let marked = with_closed_marks(text, changes, folded);
    let sections = reading.sections();
    let own = sections.partition_point(|section| section.start <= at);
    let own = own.saturating_sub(1);

    let mut top = String::new();
    let headings = reading.headings_above(at).into_iter();
    let headings = headings
        .map(|heading| plain(one_line(&written(text, &marked, heading)).trim_end_matches('#')))
        .map(|heading| heading.trim().to_string())
        .filter(|heading| !heading.is_empty())
        .collect::<Vec<_>>()
        .join(" > ");
    if !headings.is_empty() {
        top += &format!("Under: {}\n\n", cut(&headings, MOST_HEADINGS));
    }
    // Omissions can overlap. At each start remember the furthest end so a
    // short link under a long sheet cannot make the rest of the sheet visible.
    // A closed line is sent, but its signs are hidden from the names.
    let mut omitted = changes
        .iter()
        .map(|(range, _)| range.clone())
        .chain(folded.iter().cloned())
        .collect::<Vec<_>>();
    omitted.sort_by_key(|range| range.start);
    let mut end = 0;
    let hidden = omitted
        .into_iter()
        .map(|range| {
            end = end.max(range.end);
            range.start..end
        })
        .collect::<Vec<_>>();
    let names = reading.names_list(at, covered, |sign| {
        let before = hidden.partition_point(|range| range.start < sign.end);
        before == 0 || hidden[before - 1].end <= sign.start
    });
    let names = fragment(&names, true);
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
        let mut part = written(text, &marked, range.clone());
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
                    &written(text, &marked, range.start..line),
                    &written(text, &marked, line..range.end),
                    left,
                );
            }
        } else if part.len() > left {
            if left < LEAST {
                break;
            }
            part = cut(&part, left);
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

/// The changes with a mark in front of the first thing that is sent of each line of a box closed on
/// the page. A line of which nothing is sent gets none.
fn with_closed_marks(text: &str, changes: &[Change], folded: &[Range<usize>]) -> Vec<Change> {
    let mut marked = changes.to_vec();
    for range in folded {
        let mut start = range.start;
        while start < range.end {
            let end = text[start..].find('\n').map_or(text.len(), |n| start + n);
            let mut at = start;
            while at < end {
                let covering = changes
                    .iter()
                    .position(|(r, _)| r.start <= at && at < r.end);
                if let Some(index) = covering {
                    let (r, instead) = &changes[index];
                    // A link is sent as its caption, and the mark goes before that.
                    if r.start == at && !instead.is_empty() {
                        marked[index].1 = format!("{CLOSED} {instead}");
                        break;
                    }
                    at = r.end;
                    continue;
                }
                let Some(ch) = text[at..].chars().next() else {
                    break;
                };
                if !ch.is_whitespace() {
                    marked.push((at..at + ch.len_utf8(), format!("{CLOSED} {ch}")));
                    break;
                }
                at += ch.len_utf8();
            }
            start = end + 1;
        }
    }
    marked.sort_by_key(|(range, _)| range.start);
    marked
}

/// The start of a text, up to the end of a line where that is possible, and a mark that there
/// was more.
fn cut(text: &str, most: usize) -> String {
    if text.len() <= most {
        return text.to_string();
    }
    let start = &text[..text.floor_char_boundary(most.saturating_sub(CUT.len() + 1))];
    if let Some(end) = start.rfind('\n') {
        return format!("{}\n{CUT}", &start[..end]);
    }
    let end = start.rfind(' ').unwrap_or(start.len());
    format!("{} {CUT}", &start[..end])
}

/// The lines nearest to the first one of `below`.
fn around(above: &str, below: &str, most: usize) -> String {
    let mut above = above.lines().rev().peekable();
    let mut below = below.lines().peekable();
    // With room for a mark at both ends.
    let most = most.saturating_sub(2 * (CUT.len() + 1));
    let first = cut(below.next().unwrap_or(""), most);
    let mut left = most.saturating_sub(first.len());
    let mut lines = VecDeque::from([first.as_str()]);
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
    if above.peek().is_some() {
        lines.push_front(CUT);
    }
    if below.peek().is_some() {
        lines.push_back(CUT);
    }
    Vec::from(lines).join("\n")
}
