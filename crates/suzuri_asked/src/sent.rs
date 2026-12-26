//! What of a note goes to the agent with a question: the part it is asked in, the
//! statement of the problem, the parts around it, and then the nearest others for as
//! long as there is room.
//!
//! Properties, comments, pictures, code, paths and what is covered stay here.

use std::{collections::VecDeque, ops::Range};

use suzuri_study::{
    one_line,
    outgoing::{self, Change, fragment, written},
    parts::plain,
};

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
    let changes = outgoing::changes(&reading.text, &reading.study.formulas, covered);
    AgentQuestion {
        about: match sign {
            Some(tex) => About::Sign {
                tex: cut(&outgoing::sign(&tex), MOST_ROW).to_string(),
            },
            None => About::Row,
        },
        row: row(reading, &changes, at),
        context: context(reading, &changes, at, covered),
    }
}

/// The row of a formula in dollars, or the line of text.
fn row(reading: &Reading, changes: &[Change], at: usize) -> String {
    let text = &reading.text;
    let formula = reading
        .row_at(at)
        .filter(|row| reading.study.formulas[row.formula].display);
    let line = formula.map_or_else(|| line_around(text, at), |row| row.range.clone());
    let around = if line.len() <= MOST_ROW {
        line
    } else {
        // Of a long paragraph the words around the sign.
        let start = text.floor_char_boundary(at.saturating_sub(MOST_ROW / 2));
        let end = text.floor_char_boundary(at + MOST_ROW / 2);
        start.max(line.start)..end.min(line.end)
    };
    let words = one_line(&written(text, changes, around));
    let words = cut(&words, MOST_ROW);
    if formula.is_some() {
        format!("$${words}$$")
    } else {
        words.to_string()
    }
}

fn context(reading: &Reading, changes: &[Change], at: usize, covered: &[Range<usize>]) -> String {
    let text = &reading.text;
    let sections = reading.sections();
    let own = sections.partition_point(|section| section.start <= at);
    let own = own.saturating_sub(1);

    let mut top = String::new();
    let headings = reading.headings_above(at).into_iter();
    let headings = headings
        .map(|heading| plain(one_line(&written(text, changes, heading)).trim_end_matches('#')))
        .map(|heading| heading.trim().to_string())
        .filter(|heading| !heading.is_empty())
        .collect::<Vec<_>>()
        .join(" > ");
    if !headings.is_empty() {
        top += &format!("Under: {}\n\n", cut(&headings, MOST_HEADINGS));
    }
    // Omissions can overlap. At each start remember the furthest end so a
    // short link under a long sheet cannot make the rest of the sheet visible.
    let mut end = 0;
    let hidden = changes
        .iter()
        .map(|(range, _)| {
            end = end.max(range.end);
            range.start..end
        })
        .collect::<Vec<_>>();
    let names = reading.names_list(covered, |sign| {
        let before = hidden.partition_point(|range| range.start < sign.end);
        before == 0 || hidden[before - 1].end <= sign.start
    });
    let names = fragment(&names);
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
