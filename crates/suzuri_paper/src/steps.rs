//! Finds the exercise that a place of a note is in, and the steps it is solved in.
//!
//! A step is one that the note names, as "Step 2" in a heading or a bold opening. Where a note
//! names none, the answer to each question counts as one.

use std::ops::Range;

use markdown_live_preview::question_text::{is_question_heading, names_solution};
use suzuri_clock::questions::{self, Line, lines};

#[derive(Clone, Debug, PartialEq)]
pub struct Exercise {
    /// All of it: what is asked, what is given, and the work on it.
    pub range: Range<usize>,
    /// The title of the note, when the exercise is only a part of it.
    pub note_title: Option<String>,
    pub steps: Vec<Step>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    /// "step 2" as the note counts it, or nothing for the answer to a question.
    pub number: Option<u32>,
    /// Where the line starts that names it.
    pub named_at: usize,
    /// What is empty on a sheet that asks for it.
    pub working: Range<usize>,
    /// How deep in quotes the working stands on a sheet.
    pub depth: usize,
    /// Whether it stands in a quote, which a callout is too. Such a step is drawn with the rest of
    /// the callout, so that no cover can be laid on it alone. A callout that only stands in a step
    /// is covered with it.
    pub is_in_quote: bool,
    /// How far its text is moved in under the item of a list.
    pub indent: usize,
}

/// The exercise around `offset`, or the first one below it. All of the note when no heading in it
/// names one.
pub fn exercise_at(text: &str, offset: usize) -> Exercise {
    let lines = lines(text);
    let body_start = frontmatter_end(text);
    let headings: Vec<(&Line, usize, &str)> = lines
        .iter()
        .filter(|line| line.start >= body_start)
        .filter_map(|line| line.heading().map(|(level, title)| (line, level, title)))
        .collect();
    let mut exercises: Vec<Range<usize>> = Vec::new();
    for (index, (line, level, title)) in headings.iter().enumerate() {
        let is_part_of_last = exercises.last().is_some_and(|last| line.start < last.end);
        if is_part_of_last || !is_question_heading(title) {
            continue;
        }
        let end = headings
            .iter()
            .skip(index + 1)
            .find(|(_, next_level, title)| next_level <= level && !names_solution(title))
            .map_or(text.len(), |(next, _, _)| next.start);
        exercises.push(line.start..end);
    }
    let whole = body_start..text.len();
    let range = if exercises.len() > 1 {
        let here = exercises.iter().find(|exercise| offset < exercise.end);
        here.or(exercises.last()).cloned().unwrap_or(whole)
    } else {
        whole
    };
    let note_title = headings
        .iter()
        .find(|(line, level, _)| *level == 1 && line.start < range.start)
        .map(|(_, _, title)| title.trim().to_string());
    let mut steps = named_steps(&lines, &range);
    if steps.is_empty() {
        steps = answers(text, &lines, &range);
    }
    Exercise {
        range,
        note_title,
        steps,
    }
}

pub fn frontmatter_end(text: &str) -> usize {
    let mut lines = text.split_inclusive('\n');
    let Some(first) = lines.next().filter(|line| line.trim_end() == "---") else {
        return 0;
    };
    let mut end = first.len();
    for line in lines {
        end += line.len();
        if line.trim_end() == "---" {
            return end;
        }
    }
    0
}

struct Opening<'a> {
    index: usize,
    number: u32,
    /// The level of the heading it is.
    level: Option<usize>,
    /// What follows its name in the same line.
    rest: &'a str,
    indent: usize,
}

fn opening<'a>(index: usize, line: &Line<'a>) -> Option<Opening<'a>> {
    if line.is_inside {
        return None;
    }
    let content = line.content;
    let hashes = content.bytes().take_while(|byte| *byte == b'#').count();
    if (1..=6).contains(&hashes) && content.get(hashes..)?.starts_with(' ') {
        return Some(Opening {
            index,
            number: step_number(content.get(hashes..)?)?,
            level: Some(hashes),
            rest: "",
            indent: 0,
        });
    }
    let text = content.trim_start();
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let item = text
        .strip_prefix(['-', '+', '*'])
        .or_else(|| text.get(digits..)?.strip_prefix(['.', ')']))
        .filter(|rest| rest.starts_with(' '))
        .map(str::trim_start);
    let text = item.unwrap_or(text);
    let (name, rest) = text.strip_prefix("**")?.split_once("**")?;
    Some(Opening {
        index,
        number: step_number(name)?,
        level: None,
        rest,
        indent: item.map_or(0, |item| content.len() - item.len()),
    })
}

fn step_number(name: &str) -> Option<u32> {
    let name = name.trim_start_matches([' ', '*', '_']);
    let end = name.find(|character: char| !character.is_alphabetic())?;
    let (word, rest) = name.split_at(end);
    if !["step", "étape", "etape"].contains(&word.to_lowercase().as_str()) {
        return None;
    }
    let rest = rest.trim_start();
    let end = rest
        .find(|character: char| !character.is_ascii_digit())
        .unwrap_or(rest.len());
    rest.get(..end)?.parse().ok()
}

fn named_steps(lines: &[Line], range: &Range<usize>) -> Vec<Step> {
    let openings: Vec<Opening> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| range.contains(&line.start))
        .filter_map(|(index, line)| opening(index, line))
        .collect();
    openings
        .iter()
        .enumerate()
        .filter_map(|(place, opening)| {
            let line = lines.get(opening.index)?;
            let next = openings.get(place + 1).map(|next| next.index);
            let below = lines.get(opening.index + 1..).unwrap_or_default();
            let work: Vec<&Line> = below
                .iter()
                .zip(opening.index + 1..)
                .take_while(|(below, index)| {
                    let ends = below.heading().is_some_and(|(level, title)| {
                        opening.level.is_none_or(|own| level <= own) && !names_solution(title)
                    });
                    Some(*index) != next
                        && below.start < range.end
                        && !ends
                        && below.depth >= line.depth
                })
                .map(|(line, _)| line)
                .collect();
            let mut start = line.end - opening.rest.len();
            // Words that lead on to the working ask for it, and stay: "Divide by k:".
            if opening.level.is_none() {
                let paragraph_ends = work
                    .iter()
                    .position(|line| line.is_blank() || line.is_inside)
                    .unwrap_or(work.len());
                let last = match paragraph_ends {
                    0 => Some((line.end, opening.rest)),
                    count => work.get(count - 1).map(|line| (line.end, line.content)),
                };
                let has_work_below = work.iter().skip(paragraph_ends).any(|it| !it.is_blank());
                if let Some((end, _)) =
                    last.filter(|(_, text)| has_work_below && text.trim_end().ends_with(':'))
                {
                    start = end;
                }
            }
            let end = work
                .iter()
                .rfind(|line| !line.is_blank() && !is_rule(line.content))
                .map_or(line.end, |line| line.end)
                .max(start);
            Some(Step {
                number: Some(opening.number),
                named_at: line.start,
                working: start..end,
                depth: line.depth,
                is_in_quote: line.depth > 0,
                indent: opening.indent,
            })
        })
        .collect()
}

fn is_rule(content: &str) -> bool {
    let content = content.trim();
    content.len() >= 3 && content.bytes().all(|byte| byte == b'-')
}

/// The answers of the questions in `range`, each without the heading above it.
fn answers(text: &str, lines: &[Line], range: &Range<usize>) -> Vec<Step> {
    let mut steps: Vec<Step> = Vec::new();
    for question in questions::find(text) {
        for answer in question.answer {
            let is_new = steps
                .last()
                .is_none_or(|last| last.working.end <= answer.start);
            if !is_new || answer.start < range.start || answer.end > range.end {
                continue;
            }
            let first = lines
                .iter()
                .find(|line| line.start <= answer.start && answer.start <= line.end);
            let is_heading = first.is_some_and(|line| line.heading().is_some());
            let start = first
                .filter(|_| is_heading)
                .map_or(answer.start, |line| line.end);
            steps.push(Step {
                number: None,
                named_at: first.map_or(answer.start, |line| line.start),
                working: start..answer.end.max(start),
                depth: 0,
                is_in_quote: first.is_some_and(|line| line.depth > 0),
                indent: 0,
            });
        }
    }
    steps
}
