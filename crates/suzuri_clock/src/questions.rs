//! Finds the questions of a note, and tells what of the note is a question and what is its answer.
//!
//! Headings and callouts are found by the question strip, whose reading of a note this goes on
//! with: questions that a bold opening or a number names, the parts of a question, and where the
//! answer starts. Where a note does not say which is which, a line counts as answer, because an
//! answer that shows spoils an exam and a line that is missing does not.

mod answers;
mod names;
mod scan;

use std::ops::Range;

use collections::HashSet;
use markdown_live_preview::{
    callout_bodies, in_both,
    question_text::{self, asks, is_question_heading, names_solution, unquoted},
};

use crate::sentences::{Below, Reader, heads_givens};
use names::{first_number, numbered_level, question_number};
use scan::blocks;

pub(crate) use names::{fold, points};
pub(crate) use scan::{Block, BlockKind};
pub use scan::{Line, lines};

/// Headings under which a numbered list is a list of questions.
const LIST_TITLES: &[&str] = &[
    "questions",
    "exercises",
    "exercices",
    "problems",
    "problemes",
    "exam",
    "examen",
    "quiz",
    "partiel",
];

#[derive(Clone, Debug, PartialEq)]
pub struct ExamQuestion {
    /// As the note numbers it, or how many questions come before it and one.
    pub number: String,
    /// The name of the part it is of a question.
    pub part: Option<String>,
    /// Where the line starts that names it.
    pub named_at: usize,
    /// What shows of the note while it is asked: what is given for it, and then what it asks.
    /// More can be given below that, for all parts of a question.
    pub shown: Vec<Range<usize>>,
    /// Empty when the note has none.
    pub answer: Vec<Range<usize>>,
    /// The note does not say which part of the solution answers it, and `answer` is all of it.
    pub is_whole_solution: bool,
    points: Option<f32>,
    /// How much work it is beside the others, in points or in steps.
    pub weight: f32,
}

impl ExamQuestion {
    /// The end of what shows, which nothing but the answer follows. A question that goes on below
    /// a part of its answer ends above that.
    pub fn asked_until(&self) -> usize {
        let first_answer = self.answer.first().map_or(usize::MAX, |range| range.start);
        let mut shown = self.shown.iter();
        let above = shown.rfind(|range| range.end <= first_answer);
        above.or(self.shown.last()).map_or(0, |range| range.end)
    }

    pub fn starts_at(&self) -> usize {
        self.shown.first().map_or(0, |range| range.start)
    }

    /// Whether other questions stand between it and its answer, or something given for all of them.
    pub fn is_among_others(&self) -> bool {
        self.shown
            .last()
            .is_some_and(|last| self.named_at < last.start)
    }

    pub fn name(&self) -> String {
        match &self.part {
            Some(part) => format!("{} {part}", self.number),
            None => self.number.clone(),
        }
    }
}

/// A question with the work on it, before its answer is told from it.
struct Found {
    title: String,
    /// The end of the line that names it.
    title_until: usize,
    /// The same, or the end of the whole callout.
    named_until: usize,
    /// From the line that names it to where the work on it ends.
    range: Range<usize>,
    /// What is given for it further up.
    given: Vec<Range<usize>>,
    /// The level of the heading around it when that has a number of its own. Others of this level
    /// are sections of the note, and answer none of its parts by their numbers.
    numbered_level: usize,
    /// The level of its heading, or of the one around it.
    level: usize,
    /// Where the list ends that it is one question of.
    list_until: Option<usize>,
}

/// What a note tells of the answer to a question.
type Told = Option<Vec<Range<usize>>>;

struct Note<'a> {
    text: &'a str,
    lines: Vec<Line<'a>>,
}

pub fn find(text: &str) -> Vec<ExamQuestion> {
    let note = Note {
        text,
        lines: lines(text),
    };
    let mut found = note.named_by_heading_or_callout();
    note.add_named_in_text(&mut found);
    found.sort_by_key(|question| question.range.start);

    let numbers: Vec<Option<String>> = found
        .iter()
        .map(|question| question_number(&question.title))
        .collect();
    let is_numbered = numbers.iter().all(Option::is_some)
        && numbers.iter().collect::<HashSet<_>>().len() == numbers.len();
    let mut questions: Vec<Vec<ExamQuestion>> = found
        .iter()
        .zip(numbers)
        .enumerate()
        .map(|(index, (question, number))| {
            let number = number
                .filter(|_| is_numbered)
                .unwrap_or_else(|| (index + 1).to_string());
            let mut parts = note.read(question, number);
            note.find_points(question, &mut parts);
            parts
        })
        .collect();
    note.find_answers_at_the_end(&found, &mut questions);

    // A hint or an answer that is folded goes with its title. That the box of a question itself is
    // folded says nothing of what is in it.
    let title_of = |body: &Range<usize>| {
        let title = note.lines_in(&(0..body.start)).last();
        title.map_or(0, |line| line.start)
    };
    let mut bodies = callout_bodies(text);
    for bodies in [&mut bodies.folded, &mut bodies.answers] {
        bodies.retain(|body| found.iter().all(|it| it.range.start != title_of(body)));
    }
    let mut kept = in_both(&bodies.folded, &bodies.answers);
    for body in &mut kept {
        body.start = title_of(body);
    }
    for question in questions.iter_mut().flatten() {
        let shown = question.shown.iter();
        question.shown = shown.flat_map(|part| note.without(part, &kept)).collect();
    }

    let is_alone = questions.len() == 1;
    let mut questions: Vec<ExamQuestion> = questions.into_iter().flatten().collect();
    for question in &mut questions {
        let is_number = |part: &mut String| part.starts_with(|first: char| first.is_ascii_digit());
        if let Some(part) = question.part.take_if(is_number) {
            question.number = if is_alone {
                part
            } else {
                format!("{}.{part}", question.number)
            };
        }
    }
    let has_points = questions.iter().all(|question| question.points.is_some());
    let whole: Vec<Vec<Range<usize>>> = questions
        .iter()
        .filter(|question| question.is_whole_solution)
        .map(|question| question.answer.clone())
        .collect();
    for question in &mut questions {
        question.weight = question.points.filter(|_| has_points).unwrap_or_else(|| {
            // They share the work of a solution that they all show.
            let sharing = whole.iter().filter(|it| **it == question.answer).count();
            note.steps(&question.answer) as f32 / sharing.max(1) as f32
        });
    }
    questions
}

impl Note<'_> {
    fn lines_in(&self, range: &Range<usize>) -> &[Line<'_>] {
        let first = self.lines.partition_point(|line| line.start < range.start);
        let last = self.lines.partition_point(|line| line.start < range.end);
        self.lines.get(first..last).unwrap_or_default()
    }

    fn text_in(&self, range: &Range<usize>) -> &str {
        self.text.get(range.clone()).unwrap_or_default()
    }

    fn headings_in(
        &self,
        range: &Range<usize>,
    ) -> impl Iterator<Item = (&Line<'_>, usize, &str)> + use<'_> {
        self.lines_in(range)
            .iter()
            .filter_map(|line| line.heading().map(|(level, title)| (line, level, title)))
    }

    /// Where the first answer that is marked as one starts.
    fn marked_answer(&self, range: &Range<usize>) -> Option<usize> {
        self.lines_in(range).iter().find_map(Line::answer_start)
    }

    /// The range without the blank lines and rules around it.
    fn trimmed(&self, range: Range<usize>) -> Option<Range<usize>> {
        let is_rule = |text: &str| text.len() >= 3 && text.chars().all(|mark| mark == '-');
        // It can start and end in the middle of a line.
        let first = self.lines.partition_point(|line| line.end <= range.start);
        let lines = self.lines.get(first..).unwrap_or_default().iter();
        let mut parts = lines
            .take_while(|line| line.start < range.end)
            .filter_map(|line| {
                let start = line.start.max(range.start);
                let end = line.end.min(range.end);
                let text = self.text.get(start..end)?;
                let is_whole = start == line.start;
                let words = if is_whole {
                    unquoted(text, usize::MAX).1
                } else {
                    text
                }
                .trim();
                let start = if is_whole {
                    start
                } else {
                    start + text.len() - text.trim_start().len()
                };
                let is_empty = words.is_empty() || is_rule(words);
                (!is_empty).then(|| start..end - (text.len() - text.trim_end().len()))
            });
        let first = parts.next()?;
        let end = parts.last().map_or(first.end, |last| last.end);
        Some(first.start..end)
    }

    /// What of a range still asks, from the first line on, which names the question.
    fn shown_in(
        &self,
        range: &Range<usize>,
        named_until: usize,
        below: Below,
    ) -> Vec<Range<usize>> {
        let title = self.text_in(&(range.start..named_until));
        let blocks = blocks(self.lines_in(&(named_until..range.end)));
        let read = Reader::read(self.text, title, &blocks, below);
        let title = (range.start < named_until).then_some(range.start..named_until);
        let mut shown: Vec<Range<usize>> = Vec::new();
        for part in title.into_iter().chain(read) {
            let Some(part) = self.trimmed(part) else {
                continue;
            };
            let between = shown.last().map(|last| last.end..part.start);
            match (shown.last_mut(), between) {
                (Some(last), Some(between)) if self.trimmed(between.clone()).is_none() => {
                    last.end = last.end.max(part.end);
                }
                (Some(last), Some(between)) => {
                    // The blank stays between two sentences on one line.
                    let is_one_line = !self.text_in(&between).contains('\n');
                    if is_one_line && self.text_in(&between).starts_with(' ') {
                        last.end += 1;
                    }
                    shown.push(part);
                }
                _ => shown.push(part),
            }
        }
        shown
    }

    /// What `shown` leaves out of the range.
    fn left_out(&self, range: &Range<usize>, shown: &[Range<usize>]) -> Vec<Range<usize>> {
        let mut from = range.start;
        let mut left_out = Vec::new();
        for part in shown {
            left_out.extend(self.trimmed(from..part.start.max(from)));
            from = from.max(part.end);
        }
        left_out.extend(self.trimmed(from..range.end.max(from)));
        left_out
    }

    /// The text under the headings above `level` around `offset` that name a question themselves.
    fn given_above(&self, offset: usize, mut level: usize) -> Vec<Range<usize>> {
        let mut given = Vec::new();
        let mut below = offset;
        let above: Vec<_> = self.headings_in(&(0..offset)).collect();
        for (line, above_level, title) in above.into_iter().rev() {
            if above_level < level {
                level = above_level;
                if is_question_heading(title) {
                    let end = self
                        .marked_answer(&(line.end..below))
                        .unwrap_or(below)
                        .min(below);
                    given.extend(self.trimmed(line.start..end));
                }
            }
            below = line.start;
        }
        given.reverse();
        given
    }

    fn named_by_heading_or_callout(&self) -> Vec<Found> {
        let mut found: Vec<Found> = Vec::new();
        for question in question_text::questions(self.text) {
            let same = found
                .last_mut()
                .filter(|last| last.range.start == question.source.start);
            if let Some(same) = same {
                same.range.end = same.range.end.max(question.scope_end);
                continue;
            }
            let source = question.source.start..question.scope_end.max(question.source.end);
            let Some(line) = self.lines_in(&source).first() else {
                continue;
            };
            let level = line.heading().map(|(level, _)| level);
            let around = self.headings_in(&(0..line.end)).last();
            let end = level.map_or(source.end, |level| self.end_of_work(&source, level));
            found.push(Found {
                title: line.content.to_string(),
                title_until: line.answer_in_title().unwrap_or(line.end),
                named_until: if level.is_some() {
                    line.end
                } else {
                    question.source.end
                },
                range: source.start..end,
                given: self.given_above(source.start, level.unwrap_or(usize::MAX)),
                numbered_level: numbered_level(around.map(|(_, level, title)| (level, title))),
                level: around.map_or(0, |(_, level, _)| level),
                list_until: None,
            });
        }
        found
    }

    /// Headings beside that of a question can hold the work on it, but not once there is work
    /// below its own.
    fn end_of_work(&self, range: &Range<usize>, level: usize) -> usize {
        let mut has_work_below = false;
        for (line, next_level, title) in self.headings_in(range).skip(1) {
            if next_level > level {
                has_work_below = true;
            } else if has_work_below && !names_solution(title) {
                return line.start;
            }
        }
        range.end
    }

    /// Adds the questions that a bold opening or a number in a list names.
    fn add_named_in_text(&self, found: &mut Vec<Found>) {
        let taken: Vec<Range<usize>> = found
            .iter()
            .map(|question| question.range.clone())
            .collect();
        let mut section_start = 0;
        let mut section_title = "";
        let mut section_level = 0;
        let mut solution_level = None;
        let ends = self
            .headings_in(&(0..self.text.len()))
            .map(|(line, level, title)| (line.start, level, title))
            .chain([(self.text.len(), 0, "")]);
        for (section_end, next_level, next_title) in ends {
            let section = section_start..section_end;
            let is_free = !taken
                .iter()
                .any(|taken| taken.start < section.end && section.start < taken.end);
            // A heading such as Q2 under Solutions names an answer, even
            // when the first sentence tells the student to find something.
            if is_free && solution_level.is_none() {
                if let Some((line, level, title)) = self.headings_in(&section).next()
                    && let Some(until) = line.answer_in_title()
                {
                    found.push(Found {
                        title: title.to_string(),
                        title_until: until,
                        named_until: line.end,
                        range: section.clone(),
                        given: self.given_above(line.start, level),
                        numbered_level: numbered_level(Some((level, title))),
                        level,
                        list_until: None,
                    });
                } else if !names_solution(section_title) {
                    found.extend(self.named_in_section(&section, section_title));
                }
            }
            solution_level = solution_level
                .or_else(|| names_solution(section_title).then_some(section_level))
                .filter(|level| next_level > *level);
            section_start = section_end;
            section_level = next_level;
            section_title = next_title;
        }
    }

    fn named_in_section(&self, section: &Range<usize>, title: &str) -> Vec<Found> {
        let lines = self.lines_in(section);
        if let Some((line, level, title)) = self.headings_in(section).next()
            && title
                .strip_prefix(['Q', 'q'])
                .is_some_and(|rest| rest.starts_with(|first: char| first.is_ascii_digit()))
            && asks(self.text_in(&(line.end..self.marked_answer(section).unwrap_or(section.end))))
        {
            return vec![Found {
                title: title.to_string(),
                title_until: line.end,
                named_until: line.end,
                range: line.start..self.end_of_answers(section),
                given: self.given_above(line.start, level),
                numbered_level: numbered_level(Some((level, title))),
                level,
                list_until: None,
            }];
        }
        let mut openings: Vec<&Line> = lines
            .iter()
            .filter(|line| line.bold_question().is_some())
            .collect();
        let is_list = openings.is_empty();
        if is_list {
            openings = lines
                .iter()
                .filter(|line| line.depth == 0 && line.indent() == 0 && line.label().is_some())
                .filter(|line| {
                    line.content
                        .starts_with(|first: char| first.is_ascii_digit())
                })
                .collect();
        }
        let Some(first) = openings.first() else {
            return Vec::new();
        };
        let mut given = self.given_above(first.start, usize::MAX);
        let level = self.headings_in(section).next().map(|(_, level, _)| level);
        // A test can also be a measurement, as in "From raw test points to a curve".
        let title_words = fold(title);
        let is_titled = title_words
            .split(|character: char| !character.is_alphanumeric())
            .any(|word| LIST_TITLES.contains(&word))
            || matches!(title_words.trim(), "test" | "practice test" | "mock test")
            || title_words
                .strip_prefix("test ")
                .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
        if given.is_empty() && is_titled {
            let has_words = lines.iter().any(|line| {
                line.start < first.start && line.start > section.start && !line.is_blank()
            });
            let until = self
                .marked_answer(&(section.start..first.start))
                .unwrap_or(first.start);
            if has_words {
                given.extend(self.trimmed(section.start..until));
            }
        }
        let ends = openings
            .iter()
            .skip(1)
            .map(|line| line.start)
            .chain([self.end_of_answers(section)]);
        let found: Vec<Found> = openings
            .iter()
            .zip(ends)
            .map(|(line, end)| Found {
                title: line
                    .bold_question()
                    .unwrap_or(line.content)
                    .chars()
                    .take(24)
                    .collect(),
                title_until: line.start,
                named_until: line.start,
                range: line.start..end,
                given: given.clone(),
                numbered_level: numbered_level(level.map(|level| (level, title))),
                level: level.unwrap_or_default(),
                list_until: (openings.len() > 1).then_some(section.end),
            })
            .collect();
        let is_asked = |question: &Found| {
            let until = self
                .marked_answer(&question.range)
                .unwrap_or(question.range.end);
            let text = self.text_in(&(question.range.start..until));
            asks(text)
                || (!is_list
                    && text
                        .strip_prefix("**")
                        .and_then(|bold| bold.split_once("**"))
                        .is_some_and(|(_, rest)| asks(rest.trim_start())))
        };
        // Beside a list of questions there are lists of steps, which also say "find" and "apply".
        let says_question = |question: &Found| {
            let first_block = blocks(self.lines_in(&question.range)).into_iter().next();
            first_block.is_some_and(|block| {
                let text = self.text_in(&block.range).trim_end();
                text.ends_with('?') || points(text).is_some()
            })
        };
        if is_list && !is_titled && !(found.len() > 1 && found.iter().all(says_question)) {
            return Vec::new();
        }
        found.into_iter().filter(is_asked).collect()
    }

    /// The end of a section, or of the headings right after it that answer what it asks.
    fn end_of_answers(&self, section: &Range<usize>) -> usize {
        let level = self
            .headings_in(section)
            .next()
            .map_or(0, |(_, level, _)| level);
        self.headings_in(&(section.end..self.text.len()))
            .find(|(_, next_level, _)| *next_level <= level || level == 0)
            .map_or(self.text.len(), |(line, _, _)| line.start)
    }

    /// Tells what `found` asks from its answer, once for each part that has an answer of its own.
    fn read(&self, found: &Found, number: String) -> Vec<ExamQuestion> {
        let body = found.named_until..found.range.end;
        let first_heading = self
            .headings_in(&body)
            .find(|(line, _, title)| line.start > found.range.start && !heads_givens(title))
            .map_or(body.end, |(line, _, _)| line.start);
        let question =
            |named_at, shown: Vec<Range<usize>>, answer: Vec<Range<usize>>, part| ExamQuestion {
                number: number.clone(),
                part,
                named_at,
                shown: found.given.iter().cloned().chain(shown).collect(),
                answer,
                is_whole_solution: false,
                points: None,
                weight: 1.,
            };
        let marked = self
            .marked_answer(&(found.range.start..body.end))
            .filter(|start| *start > found.range.start);
        // A solution inside a later section says nothing about whether
        // the work before that heading is part of the question.
        let below = match marked {
            Some(start) if start <= first_heading => Below::Marked,
            _ => Below::Unmarked,
        };

        // Parts that are each answered right where they are asked.
        let items = self.items_asked(&(body.start..first_heading));
        if let Some((_, first)) = items.first().filter(|_| items.len() > 1) {
            let above = found.range.start..first.start;
            // Below a question that asks by itself, numbers count the steps of the work.
            let are_parts = marked.is_none()
                && (first_number(&items[0].0).is_none() || !asks(self.text_in(&above)));
            let read: Vec<(Vec<Range<usize>>, Vec<Range<usize>>, bool)> = items
                .iter()
                .map(|(_, item)| {
                    let mark = self.marked_answer(item);
                    let (until, below) = match mark {
                        Some(mark) => (mark, Below::Marked),
                        None => (item.end, below),
                    };
                    let shown = self.shown_in(&(item.start..until), item.start, below);
                    let answer = self.left_out(item, &shown);
                    let asks = || shown.iter().any(|range| asks(self.text_in(range)));
                    let is_answered = mark.is_some() || (are_parts && !answer.is_empty() && asks());
                    (shown, answer, is_answered)
                })
                .collect();
            if read
                .iter()
                .filter(|(_, _, is_answered)| *is_answered)
                .count()
                > 1
            {
                let above = self.shown_in(&above, found.title_until, Below::Marked);
                return items
                    .into_iter()
                    .zip(read)
                    .map(|((name, item), (shown, answer, _))| {
                        let shown = above.iter().cloned().chain(shown).collect();
                        question(item.start, shown, answer, Some(name))
                    })
                    .collect();
            }
        }

        let until = marked.map_or(first_heading, |marked| marked.min(first_heading));
        let shown = self.shown_in(&(found.range.start..until), found.title_until, below);
        let asked_until = shown.last().map_or(found.range.start, |range| range.end);
        let left_out = self.left_out(&(found.range.start..body.end), &shown);
        let answer = self.trimmed(asked_until..body.end);
        let items = self.items_asked(&(body.start..asked_until.max(body.start)));
        if items.len() > 1 {
            let names: Vec<&str> = items.iter().map(|(name, _)| name.as_str()).collect();
            let told = match &answer {
                Some(answer) => self.answers_named(&names, found, answer, true),
                None => vec![None; items.len()],
            };
            let is_each_asked = items.iter().all(|(_, item)| asks(self.text_in(item)));
            let is_unanswered = left_out.is_empty() && is_each_asked;
            let is_told = told.iter().any(Option::is_some);
            if is_unanswered || is_told || (is_each_asked && answer.is_some()) {
                return items
                    .iter()
                    .zip(told)
                    .map(|((name, item), told)| {
                        let others = items.iter().filter(|(other, _)| other != name);
                        let others: Vec<_> = others.map(|(_, other)| other.clone()).collect();
                        let shown = shown.iter().flat_map(|part| self.without(part, &others));
                        let inside = left_out.iter().filter(|range| item.contains(&range.start));
                        let is_whole_solution = told.is_none() && !left_out.is_empty();
                        let answer = match told {
                            Some(told) => inside.cloned().chain(told).collect(),
                            None => left_out.clone(),
                        };
                        ExamQuestion {
                            is_whole_solution,
                            ..question(item.start, shown.collect(), answer, Some(name.clone()))
                        }
                    })
                    .collect();
            }
        }
        vec![question(found.range.start, shown, left_out, None)]
    }

    /// The range without the others, which are in order.
    fn without(&self, range: &Range<usize>, others: &[Range<usize>]) -> Vec<Range<usize>> {
        let mut from = range.start;
        let mut parts = Vec::new();
        for other in others {
            let end = other.start.clamp(from, range.end.max(from));
            parts.extend(self.trimmed(from..end));
            from = from.max(other.end);
        }
        parts.extend(self.trimmed(from..range.end.max(from)));
        parts
    }

    /// The parts of a question that a list or bold openings name, if there are any. What is given
    /// for it can be a list with the same names, in a box or below the questions.
    fn items_asked(&self, range: &Range<usize>) -> Vec<(String, Range<usize>)> {
        let lists = self.lists(range);
        let count = |list: &Vec<(String, Range<usize>)>| {
            let asked = list.iter().filter(|(_, item)| asks(self.text_in(item)));
            asked.count()
        };
        let only = |lists: Vec<&Vec<(String, Range<usize>)>>| match lists.as_slice() {
            [list] => Some(list.to_vec()),
            _ => None,
        };
        let all_ask = lists.iter().filter(|list| count(list) == list.len());
        let some_ask = lists.iter().filter(|list| count(list) > 0);
        only(all_ask.collect())
            .or_else(|| only(some_ask.collect()))
            .or_else(|| only(lists.iter().collect()))
            .unwrap_or_default()
    }

    /// The lists of these lines, or their bold openings, each with the names of its items.
    fn lists(&self, range: &Range<usize>) -> Vec<Vec<(String, Range<usize>)>> {
        let lines = self.lines_in(range);
        let bold: Vec<(&Line, String)> = lines
            .iter()
            .filter_map(|line| Some((line, question_number(line.bold_question()?)?)))
            .collect();
        let mut lists: Vec<Vec<(&Line, String)>> = vec![bold];
        if lists.iter().flatten().count() < 2 {
            // By the box that they are in, where there is one.
            let mut boxes: Vec<(Option<usize>, Vec<(&Line, String)>)> = Vec::new();
            let mut around: Option<(usize, usize)> = None;
            for line in lines {
                around = around.filter(|(depth, _)| line.depth >= *depth);
                if line.depth > 0 && line.content.trim_start().starts_with("[!") {
                    around = Some((line.depth, line.start));
                }
                let Some(name) = line.label() else { continue };
                let place = around.map(|(_, start)| start);
                match boxes.iter_mut().find(|(other, _)| *other == place) {
                    Some((_, items)) => items.push((line, name)),
                    None => boxes.push((place, vec![(line, name)])),
                }
            }
            lists = Vec::new();
            for (_, mut items) in boxes {
                let least = items.iter().map(|(line, _)| line.indent()).min();
                items.retain(|(line, _)| Some(line.indent()) == least);
                let is_letter = |name: &str| name.starts_with(|first: char| first.is_alphabetic());
                let letters = items.first().map(|(_, name)| is_letter(name));
                items.retain(|(_, name)| Some(is_letter(name)) == letters);
                // A name that comes again begins another list.
                let mut list: Vec<(&Line, String)> = Vec::new();
                for item in items {
                    if list.iter().any(|(_, name)| *name == item.1) {
                        lists.push(std::mem::take(&mut list));
                    }
                    list.push(item);
                }
                lists.push(list);
            }
        } else if let Some(bold) = lists.first() {
            let names: HashSet<&String> = bold.iter().map(|(_, name)| name).collect();
            if names.len() < bold.len() {
                return Vec::new();
            }
        }
        let starts: Vec<usize> = lists
            .iter()
            .filter_map(|list| list.first())
            .map(|(line, _)| line.start)
            .collect();
        lists
            .into_iter()
            .map(|list| {
                let last = list.last().map(|(line, _)| {
                    let next_list = starts.iter().copied().find(|start| *start > line.start);
                    self.end_of_item(line, next_list.unwrap_or(range.end))
                });
                let ends: Vec<usize> = list
                    .iter()
                    .skip(1)
                    .map(|(line, _)| line.start)
                    .chain(last)
                    .collect();
                list.into_iter()
                    .zip(ends)
                    .map(|((line, name), end)| (name, line.start..end))
                    .collect()
            })
            .collect()
    }

    /// Text after a blank line that does not stand in under the item is not a part of it, unless
    /// it answers it.
    fn end_of_item(&self, item: &Line, end: usize) -> usize {
        let mut after_blank = false;
        for line in self.lines_in(&(item.end..end)) {
            if after_blank && !line.is_blank() && line.indent() <= item.indent() {
                let is_answered = self.marked_answer(&(item.start..end)).is_some();
                return if is_answered { end } else { line.start };
            }
            after_blank = line.is_blank();
        }
        end
    }
}

/// The lists of what is given that hold any of `shown`. With the answer they show whole.
pub(crate) fn given_lists(text: &str, shown: &[Range<usize>]) -> Vec<Range<usize>> {
    let lines = lines(text);
    let lists = lines
        .chunk_by(|_, next| next.heading().is_none())
        .filter_map(|section| {
            let heading = section.first()?.heading();
            heading.filter(|(_, title)| heads_givens(title))?;
            // A paragraph after the items ends the list: what follows may be the work.
            let is_of_list = |block: &Block| {
                let is_drawn = matches!(block.kind, BlockKind::Formula | BlockKind::Picture);
                block.is_item || block.indent > 0 || is_drawn
            };
            let items = blocks(section).into_iter();
            let items = items.skip_while(|block| !block.is_item);
            let mut items = items.take_while(is_of_list);
            let first = items.next()?.range;
            Some(first.start..items.last().map_or(first.end, |block| block.range.end))
        });
    let is_showing = |list: &Range<usize>| {
        shown
            .iter()
            .any(|part| part.start < list.end && list.start < part.end)
    };
    lists.filter(is_showing).collect()
}

/// Everything of `text` but `shown`. What is hidden between two parts that show
/// ends with its line break, so that each part starts a line, and the blank lines before it stay,
/// for the room between them.
pub(crate) fn all_but(text: &str, shown: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut shown = shown.to_vec();
    shown.sort_by_key(|part| part.start);
    let mut hidden = Vec::new();
    let mut from = 0;
    for part in shown {
        let (mut start, mut end) = (from, part.start);
        if from > 0 {
            let between = text.get(from..part.start).unwrap_or_default();
            start += between
                .find(|character: char| !character.is_whitespace())
                .map_or(between.len(), |word| {
                    // From the start of the line, whose indentation is hidden with it.
                    between
                        .get(..word)
                        .and_then(|blank| blank.rfind('\n'))
                        .map_or(0, |line_break| line_break + 1)
                });
            // The line break in front of the part stays, so that it does not join the one above.
            let line_break = between
                .rfind('\n')
                .filter(|at| *at >= between.trim_end().len());
            end = line_break.map_or(end, |at| from + at);
        }
        if start < end {
            hidden.push(start..end);
        }
        from = from.max(part.end);
    }
    if from < text.len() {
        hidden.push(from..text.len());
    }
    hidden
}
