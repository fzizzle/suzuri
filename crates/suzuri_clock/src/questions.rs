//! Finds the questions of a note, and tells what of the note is a question and what is its answer.
//!
//! Headings and callouts are found by the question strip, whose reading of a note this goes on
//! with: questions that a bold opening or a number names, the parts of a question, and where the
//! answer starts. Where a note does not say which is which, a line counts as answer, because an
//! answer that shows spoils an exam and a line that is missing does not.

use std::ops::Range;

use collections::HashSet;
use markdown_live_preview::question_text::{
    self, asks, fence_marker, heading, is_question_heading, names_solution, part_name, unquoted,
};

use crate::sentences::{Below, Reader, heads_givens, opens_answer, sentences};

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
    "test",
    "partiel",
];
const MOST_STEPS: usize = 12;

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

/// A line of a note.
pub struct Line<'a> {
    pub start: usize,
    /// Without the line break.
    pub end: usize,
    /// How deep in quotes it is.
    pub depth: usize,
    /// Without its quote marks.
    pub content: &'a str,
    /// Whether it is inside code or a displayed formula, or opens or closes one.
    pub is_inside: bool,
}

impl Line<'_> {
    pub fn is_blank(&self) -> bool {
        self.content.trim().is_empty()
    }

    pub fn heading(&self) -> Option<(usize, &str)> {
        (self.depth == 0 && !self.is_inside)
            .then(|| heading(self.content))
            .flatten()
    }

    fn indent(&self) -> usize {
        self.content.len() - self.content.trim_start().len()
    }

    /// The name of the list item that starts here, as `a` or `3`.
    fn label(&self) -> Option<String> {
        let text = self.content.trim_start();
        let text = text
            .strip_prefix(['-', '+'])
            .unwrap_or(text)
            .trim_start_matches([' ', '*', '_', '(']);
        let end = text.find([')', '.'])?;
        let (name, rest) = text.split_at(end);
        let is_number = (1..=2).contains(&end) && name.bytes().all(|byte| byte.is_ascii_digit());
        let is_letter = end == 1 && name.bytes().all(|byte| byte.is_ascii_alphabetic());
        let rest = rest.get(1..)?;
        let is_apart = rest.is_empty() || rest.starts_with([' ', '*', '_']);
        (!self.is_inside && is_apart && (is_number || is_letter)).then(|| name.to_ascii_lowercase())
    }

    /// The text of the bold span it opens with.
    fn bold_opening(&self) -> Option<&str> {
        if self.is_inside {
            return None;
        }
        let (bold, _) = self.content.strip_prefix("**")?.split_once("**")?;
        Some(bold)
    }

    fn bold_question(&self) -> Option<&str> {
        let bold = self.bold_opening().filter(|_| self.depth == 0)?;
        let is_short_name = bold
            .strip_prefix('Q')
            .is_some_and(|rest| rest.starts_with(|next: char| next.is_ascii_digit()));
        (is_short_name || is_question_heading(bold)).then_some(bold)
    }

    /// Where an answer starts in this line, when the line says so.
    fn answer_start(&self) -> Option<usize> {
        if self.is_inside {
            return None;
        }
        let content_start = self.end - self.content.len();
        let text = self.content.trim_start();
        if let Some((_, title)) = heading(self.content) {
            return names_solution(title).then_some(self.start);
        }
        if let Some((kind, title)) = text.strip_prefix("[!").and_then(|it| it.split_once(']')) {
            let kind = kind.trim().to_ascii_lowercase();
            let is_folded = title.starts_with('-') && !["question", "hint"].contains(&&*kind);
            let is_answer = is_folded
                || ["solution", "answer", "success", "check", "done"].contains(&&*kind)
                || names_solution(title);
            return is_answer.then_some(self.start);
        }
        if text.starts_with("<details") || opens_answer(text) {
            return Some(self.start);
        }
        // Behind the question, as in "What is the load? Answer: 4 N".
        let mut sentences = sentences(self.content).into_iter().skip(1);
        let answer = sentences.find(|range| {
            let sentence = self.content.get(range.clone()).unwrap_or_default();
            opens_answer(sentence)
        })?;
        Some(content_start + answer.start)
    }
}

pub fn lines(text: &str) -> Vec<Line<'_>> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut fence: Option<&str> = None;
    let mut is_formula = false;
    for line in text.split_inclusive('\n') {
        let end = start + line.trim_end_matches(['\n', '\r']).len();
        let (depth, content) = unquoted(line.trim_end_matches(['\n', '\r']), usize::MAX);
        let trimmed = content.trim();
        let mut is_inside = fence.is_some() || is_formula;
        if let Some(open) = fence {
            if fence_marker(content).is_some_and(|close| close.starts_with(open)) {
                fence = None;
            }
        } else if is_formula {
            is_formula = !trimmed.ends_with("$$");
        } else if let Some(open) = fence_marker(content) {
            fence = Some(open);
            is_inside = true;
        } else if let Some(formula) = trimmed.strip_prefix("$$") {
            is_formula = !formula.contains("$$");
            is_inside = true;
        }
        lines.push(Line {
            start,
            end,
            depth,
            content,
            is_inside,
        });
        start += line.len();
    }
    lines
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
}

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
        .map(|question| first_number(&question.title))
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
    for question in &mut questions {
        question.weight = question
            .points
            .filter(|_| has_points)
            .unwrap_or_else(|| note.steps(&question.answer) as f32);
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
                    last.end = part.end;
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
            let end = level.map_or(source.end, |level| self.end_of_work(&source, level));
            found.push(Found {
                title: line.content.to_string(),
                title_until: line.end,
                named_until: if level.is_some() {
                    line.end
                } else {
                    question.source.end
                },
                range: source.start..end,
                given: self.given_above(source.start, level.unwrap_or(usize::MAX)),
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
        let ends = self
            .headings_in(&(0..self.text.len()))
            .map(|(line, _, title)| (line.start, title))
            .chain([(self.text.len(), "")]);
        for (section_end, next_title) in ends {
            let section = section_start..section_end;
            let is_free = !taken
                .iter()
                .any(|taken| taken.start < section.end && section.start < taken.end);
            if is_free && !names_solution(section_title) {
                found.extend(self.named_in_section(&section, section_title));
            }
            section_start = section_end;
            section_title = next_title;
        }
    }

    fn named_in_section(&self, section: &Range<usize>, title: &str) -> Vec<Found> {
        let lines = self.lines_in(section);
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
        let is_titled = fold(title)
            .split(|character: char| !character.is_alphanumeric())
            .any(|word| LIST_TITLES.contains(&word));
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
            })
            .collect();
        let is_asked = |question: &Found| {
            let until = self
                .marked_answer(&question.range)
                .unwrap_or(question.range.end);
            asks(self.text_in(&(question.range.start..until)))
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
        let items = self.items(&(body.start..first_heading));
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
        let items = self.items(&(body.start..asked_until.max(body.start)));
        if items.len() > 1 {
            let answers: Vec<Option<Range<usize>>> = items
                .iter()
                .map(|(name, _)| self.answer_named(name, answer.as_ref()?))
                .collect();
            let is_unanswered =
                left_out.is_empty() && items.iter().all(|(_, item)| asks(self.text_in(item)));
            if is_unanswered || answers.iter().flatten().count() > 1 {
                return items
                    .iter()
                    .zip(answers)
                    .map(|((name, item), answer)| {
                        let others = items.iter().filter(|(other, _)| other != name);
                        let others: Vec<_> = others.map(|(_, other)| other.clone()).collect();
                        let shown = shown.iter().flat_map(|part| self.without(part, &others));
                        let inside = left_out.iter().filter(|range| item.contains(&range.start));
                        question(
                            item.start,
                            shown.collect(),
                            inside.cloned().chain(answer).collect(),
                            Some(name.clone()),
                        )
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

    /// The parts of a question that a list or bold openings name, if there are any.
    fn items(&self, range: &Range<usize>) -> Vec<(String, Range<usize>)> {
        let lines = self.lines_in(range);
        let bold: Vec<(&Line, String)> = lines
            .iter()
            .filter_map(|line| Some((line, first_number(line.bold_question()?)?)))
            .collect();
        let mut items = bold;
        if items.len() < 2 {
            items = lines
                .iter()
                .filter_map(|line| Some((line, line.label()?)))
                .collect();
            let least = items.iter().map(|(line, _)| line.indent()).min();
            items.retain(|(line, _)| Some(line.indent()) == least);
            let is_letter = |name: &str| name.starts_with(|first: char| first.is_alphabetic());
            let letters = items.first().map(|(_, name)| is_letter(name));
            items.retain(|(_, name)| Some(is_letter(name)) == letters);
        }
        let mut names = HashSet::default();
        if !items.iter().all(|(_, name)| names.insert(name.clone())) {
            return Vec::new();
        }
        let ends: Vec<usize> = items
            .iter()
            .skip(1)
            .map(|(line, _)| line.start)
            .chain(
                items
                    .last()
                    .map(|(line, _)| self.end_of_item(line, range.end)),
            )
            .collect();
        items
            .into_iter()
            .zip(ends)
            .map(|((line, name), end)| (name, line.start..end))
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

    /// The part of an answer that is under a heading or a label with this name.
    fn answer_named(&self, name: &str, answer: &Range<usize>) -> Option<Range<usize>> {
        let headings: Vec<_> = self.headings_in(answer).collect();
        let under_heading =
            headings
                .iter()
                .enumerate()
                .find_map(|(index, (line, level, title))| {
                    let is_named = part_name(title)
                        .is_some_and(|path| path.last().is_some_and(|last| last == name))
                        || first_number(title).as_deref() == Some(name);
                    let end = headings
                        .iter()
                        .skip(index + 1)
                        .find(|(_, next_level, _)| next_level <= level)
                        .map_or(answer.end, |(next, _, _)| next.start);
                    is_named.then_some(line.start..end)
                });
        let range = under_heading.or_else(|| {
            let mut items = self.items(answer).into_iter();
            items.find(|(item, _)| item == name).map(|(_, range)| range)
        })?;
        self.trimmed(range)
    }

    /// Finds the answers that a section after all of the questions gives by their numbers.
    fn find_answers_at_the_end(&self, found: &[Found], questions: &mut [Vec<ExamQuestion>]) {
        let Some(last) = found.last() else { return };
        let Some(section) = self
            .headings_in(&(last.range.start..self.text.len()))
            .find(|(_, _, title)| names_solution(title))
            .map(|(line, _, _)| line.start..self.text.len())
        else {
            return;
        };
        let is_answered = |question: &ExamQuestion| !question.answer.is_empty();
        let is_named = |question: &ExamQuestion| {
            question.part.is_none() && self.answer_named(&question.number, &section).is_some()
        };
        if questions.iter().flatten().any(is_answered) && !questions.iter().flatten().all(is_named)
        {
            return;
        }
        for question in questions
            .iter_mut()
            .flatten()
            .filter(|it| it.part.is_none())
        {
            let named = self.answer_named(&question.number, &section);
            let is_new =
                |range: &Range<usize>| !question.answer.iter().any(|known| range.start < known.end);
            question.answer.extend(named.filter(is_new));
        }
    }

    /// Parts without points of their own share those of the question.
    fn find_points(&self, found: &Found, parts: &mut [ExamQuestion]) {
        let first = parts
            .first()
            .map_or(found.range.start, |part| part.named_at);
        let share = points(self.text_in(&(found.range.start..first)))
            .map(|points| points / parts.len() as f32);
        for part in parts {
            let asked = part
                .shown
                .iter()
                .find(|range| range.contains(&part.named_at))
                .map(|range| part.named_at..range.end);
            part.points = asked
                .and_then(|asked| points(self.text_in(&asked)))
                .or(share);
        }
    }

    /// How many steps an answer takes.
    fn steps(&self, answer: &[Range<usize>]) -> usize {
        let titles: Vec<&str> = answer
            .iter()
            .flat_map(|range| self.headings_in(range))
            .map(|(_, _, title)| title)
            .collect();
        let named = titles
            .iter()
            .filter(|title| {
                let title = fold(title);
                title.starts_with("step") || title.starts_with("etape")
            })
            .count();
        let headed = if named > 0 {
            named
        } else {
            titles.iter().filter(|title| !names_solution(title)).count()
        };
        let count = if headed > 0 {
            headed
        } else {
            answer
                .iter()
                .map(|range| blocks(self.lines_in(range)).len())
                .sum()
        };
        count.clamp(1, MOST_STEPS)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum BlockKind {
    Text,
    Formula,
    Picture,
    Table,
    Code,
    Callout,
}

pub(crate) struct Block {
    pub kind: BlockKind,
    pub range: Range<usize>,
    pub is_item: bool,
    /// A heading over what is given.
    pub is_heading: bool,
    /// How far it is moved in.
    pub indent: usize,
    /// Whether a letter names the item, and how far that is moved in.
    pub label: Option<(bool, usize)>,
}

/// The paragraphs, list items, formulas and figures of these lines, without headings.
fn blocks(lines: &[Line]) -> Vec<Block> {
    let mut blocks: Vec<Block> = Vec::new();
    let mut is_open = false;
    // How deep the callout is that the lines are in.
    let mut callout = None;
    for line in lines {
        if let Some(depth) = callout {
            if line.depth >= depth {
                if let Some(last) = blocks.last_mut().filter(|_| !line.is_blank()) {
                    last.range.end = line.end;
                }
                continue;
            }
            callout = None;
            is_open = false;
        }
        if line.is_blank() && !line.is_inside {
            is_open = false;
            continue;
        }
        if let Some((_, title)) = line.heading() {
            is_open = false;
            if heads_givens(title) {
                blocks.push(Block {
                    kind: BlockKind::Text,
                    range: line.start..line.end,
                    is_item: false,
                    is_heading: true,
                    indent: 0,
                    label: None,
                });
            }
            continue;
        }
        let text = line.content.trim();
        let is_fence = fence_marker(text).is_some();
        let kind = if line.is_inside && !text.starts_with("$$") && !is_fence {
            // It goes on with what the line above opened.
            blocks.last().map_or(BlockKind::Formula, |block| block.kind)
        } else if text.starts_with("$$") {
            BlockKind::Formula
        } else if line.is_inside {
            BlockKind::Code
        } else if line.depth > 0 && text.starts_with("[!") {
            callout = Some(line.depth);
            BlockKind::Callout
        } else if text.starts_with("![") {
            BlockKind::Picture
        } else if text.len() > 1 && text.starts_with('|') && text.ends_with('|') {
            BlockKind::Table
        } else {
            BlockKind::Text
        };
        let is_item = kind == BlockKind::Text
            && (line.label().is_some() || ["- ", "* ", "+ "].iter().any(|it| text.starts_with(it)));
        match blocks.last_mut() {
            Some(last) if is_open && last.kind == kind && !is_item => last.range.end = line.end,
            _ => blocks.push(Block {
                kind,
                range: line.start..line.end,
                is_item,
                is_heading: false,
                indent: line.indent(),
                label: line.label().filter(|_| is_item).map(|label| {
                    let is_letter = label.starts_with(|first: char| first.is_alphabetic());
                    (is_letter, line.indent())
                }),
            }),
        }
        is_open = true;
    }
    blocks
}

fn first_number(title: &str) -> Option<String> {
    let start = title.find(|character: char| character.is_ascii_digit())?;
    let number: String = title
        .get(start..)?
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    (number.len() <= 2).then_some(number)
}

/// The points printed beside a question, as in `(4 points)` or `1,5 pt`.
pub(crate) fn points(text: &str) -> Option<f32> {
    let mut last_number = None;
    let is_apart = |character: char| character.is_whitespace() || "()[]*_/:;".contains(character);
    for word in text.split(is_apart).filter(|word| !word.is_empty()) {
        let digits = word
            .find(|character: char| !character.is_ascii_digit() && !",.".contains(character))
            .unwrap_or(word.len());
        let (number, unit) = word.split_at(digits);
        let number = number.replace(',', ".").trim_end_matches('.').parse().ok();
        let unit = if unit.is_empty() && number.is_none() {
            word
        } else {
            unit
        };
        let unit = unit.trim_end_matches(['.', ',']).to_ascii_lowercase();
        if ["pt", "pts", "point", "points", "mark", "marks"].contains(&&*unit)
            && let Some(points) = number.or(last_number).filter(|points| *points > 0.)
        {
            return Some(points);
        }
        last_number = number;
    }
    None
}

pub(crate) fn fold(text: &str) -> String {
    use unicode_normalization::UnicodeNormalization as _;
    text.nfd()
        .filter(char::is_ascii)
        .collect::<String>()
        .to_ascii_lowercase()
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
        let mut start = from;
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
        }
        if start < part.start {
            hidden.push(start..part.start);
        }
        from = from.max(part.end);
    }
    if from < text.len() {
        hidden.push(from..text.len());
    }
    hidden
}
