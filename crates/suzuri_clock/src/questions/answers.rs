//! Matches answers to exam questions in headings, callouts, lists, and end-of-note solutions, and weights questions by points or steps.

use std::ops::Range;

use collections::HashSet;
use markdown_live_preview::question_text::names_solution;

use super::names::{AnswerName, Naming, fold, name_path, points};
use super::scan::{Line, blocks};
use super::{ExamQuestion, Found, Note, Told};

const MOST_STEPS: usize = 12;

impl Note<'_> {
    /// What of `answer` answers each of the questions with these names, where the note tells it
    /// for certain. A wrong place would teach something wrong, so what is numbered for another
    /// reason, as steps are, counts for nothing. Unless they `can_count`, only names that say
    /// "question" do.
    pub(super) fn answers_named(
        &self,
        names: &[&str],
        found: &Found,
        answer: &Range<usize>,
        can_count: bool,
    ) -> Vec<Told> {
        let unknown = vec![None; names.len()];
        let whole = AnswerName::read(&found.title).filter(AnswerName::says_question);
        // "Exercise 2" is no part of exercise 2.
        let is_whole = |name: &AnswerName| {
            whole
                .as_ref()
                .is_some_and(|whole| whole.naming == name.naming && whole.path == name.path)
        };
        // Nor is exercise 1.
        let is_other = |name: &AnswerName| {
            whole
                .as_ref()
                .is_some_and(|whole| whole.naming == name.naming && whole.path != name.path)
        };
        let is_asked = |name: &AnswerName| {
            let mut names = names.iter();
            !is_whole(name)
                && !is_other(name)
                && names.any(|asked| name.is_of(asked, whole.as_ref()))
        };

        let headings: Vec<_> = self.headings_in(answer).collect();
        let own = headings
            .iter()
            .position(|(_, _, title)| AnswerName::read(title).is_some_and(|name| is_whole(&name)));
        let own = own.and_then(|own| {
            let (line, level, _) = headings.get(own)?;
            let mut after = headings.iter().skip(own + 1);
            let next = after.find(|(_, next, _)| next <= level);
            Some(line.end..next.map_or(answer.end, |(next, _, _)| next.start))
        });
        let answer = own.as_ref().unwrap_or(answer);
        let says_solution = |(_, _, title): &(&Line, usize, &str)| {
            let name = AnswerName::read(title);
            names_solution(title)
                && !name.is_some_and(|name| name.naming == Naming::Question && is_asked(&name))
        };
        let solutions: Vec<_> = self.headings_in(answer).filter(says_solution).collect();
        let level = solutions.iter().map(|(_, level, _)| *level).min();
        let mut solutions = solutions.iter().filter(|it| Some(it.1) == level);
        let (answer, numbered_level) = match (solutions.next(), solutions.next()) {
            (Some((line, level, _)), None) => {
                let below = line.end..answer.end;
                let next = self.headings_in(&below).find(|(_, next, _)| next <= level);
                match next {
                    Some((next, _, _)) if self.trimmed(line.end..next.start).is_some() => {
                        (line.end..next.start, 0)
                    }
                    // The sections right after it can be of its own level.
                    _ => (below, 0),
                }
            }
            _ => (answer.clone(), found.numbered_level),
        };

        let headings: Vec<_> = self.headings_in(&answer).collect();
        let mut named: Vec<(usize, usize, AnswerName)> = headings
            .iter()
            .enumerate()
            .filter(|(_, (_, level, _))| *level > numbered_level)
            .filter_map(|(index, (_, level, title))| {
                Some((index, *level, AnswerName::read(title)?))
            })
            .filter(|(_, _, name)| !is_whole(name))
            .collect();
        // What is named below another name is a part of that.
        let least = named.iter().map(|(_, level, _)| *level).min();
        named.retain(|(_, level, _)| Some(*level) == least);
        let is_said = named.iter().any(|(_, _, name)| name.says_question());
        if is_said {
            named.retain(|(_, _, name)| name.says_question());
        } else if named
            .iter()
            .any(|(_, _, name)| name.naming == Naming::Number)
        {
            named.retain(|(_, _, name)| name.naming == Naming::Number);
        }
        if named.iter().any(|(_, _, name)| is_other(name)) {
            return unknown;
        }
        if named.is_empty() {
            if let Some(boxes) = self.answers_in_boxes(names, whole.as_ref(), &answer) {
                return boxes;
            }
            let items = (headings.is_empty() && can_count)
                .then(|| self.answers_in_list(names, whole.as_ref(), &answer));
            return items.flatten().unwrap_or(unknown);
        }

        // Numbers alone can also count something else: there have to be as many as there are
        // questions, all in one place.
        let around = |index: usize| {
            let above = headings.get(..index)?.iter();
            above
                .rev()
                .find(|(_, level, _)| Some(*level) < least)
                .map(|(line, _, _)| line.start)
        };
        let is_certain = is_said
            || can_count && {
                let first = named.first().map(|(index, _, _)| around(*index));
                let mut paths = HashSet::default();
                named.iter().all(|(index, _, name)| {
                    is_asked(name) && Some(around(*index)) == first && paths.insert(&name.path)
                }) && names.iter().all(|asked| {
                    let mut named = named.iter();
                    named.any(|(_, _, name)| name.is_of(asked, whole.as_ref()))
                })
            };
        if !is_certain {
            return unknown;
        }
        let section = |index: usize| {
            let start = headings.get(index)?.0.start;
            let end = headings
                .iter()
                .skip(index + 1)
                .find(|(_, level, _)| Some(*level) <= least)
                .map_or(answer.end, |(next, _, _)| next.start);
            self.trimmed(start..end)
        };
        let told = |asked: &&str| {
            let sections: Vec<Range<usize>> = named
                .iter()
                .filter(|(_, _, name)| name.is_of(asked, whole.as_ref()))
                .filter_map(|(index, _, _)| section(*index))
                .collect();
            // A section that expressly answers another question cannot stand in for this one.
            (is_said || !sections.is_empty()).then_some(sections)
        };
        names.iter().map(told).collect()
    }

    /// A solution box can name its question even when the boxes come in another order.
    fn answers_in_boxes(
        &self,
        names: &[&str],
        whole: Option<&AnswerName>,
        answer: &Range<usize>,
    ) -> Option<Vec<Told>> {
        let lines = self.lines_in(answer);
        let mut told = vec![Vec::new(); names.len()];
        for (index, line) in lines.iter().enumerate() {
            if line.depth == 0
                || !line.content.trim_start().starts_with("[!")
                || line.answer_start() != Some(line.start)
            {
                continue;
            }
            let (_, title) = line.content.split_once(']')?;
            let name = AnswerName::read(title)?;
            if !name.says_question() {
                return None;
            }
            let end = lines[index + 1..]
                .iter()
                .find(|next| {
                    next.depth < line.depth
                        || next.depth == line.depth && next.content.trim_start().starts_with("[!")
                })
                .map_or(answer.end, |next| next.start);
            for (asked, parts) in names.iter().zip(&mut told) {
                if name.is_of(asked, whole) {
                    parts.extend(self.trimmed(line.start..end));
                }
            }
        }
        told.iter()
            .any(|parts| !parts.is_empty())
            .then(|| told.into_iter().map(Some).collect())
    }

    /// The same for an answer without headings, in which a list can have the names of the
    /// questions. Below some words a list is one of steps, unless letters name it.
    fn answers_in_list(
        &self,
        names: &[&str],
        whole: Option<&AnswerName>,
        answer: &Range<usize>,
    ) -> Option<Vec<Told>> {
        let lists = self.lists(answer);
        let [list] = lists.as_slice() else {
            return None;
        };
        let (_, first) = list.first()?;
        let above = answer.start..first.start;
        let is_right_below = self.lines_in(&above).iter().all(|line| {
            let text = line.content.trim();
            let is_short = text.split_whitespace().count() <= 4;
            text.is_empty() || line.answer_start() == Some(line.start) && is_short
        });
        let has_letters = |name: &str| name.starts_with(|first: char| first.is_alphabetic());
        let is_lettered = list.iter().all(|(name, _)| has_letters(name));
        let item_name = |name: &str| AnswerName {
            naming: Naming::Number,
            path: name_path(&format!("{name})")).unwrap_or_default(),
        };
        let is_of = |item: &str, asked: &str| item_name(item).is_of(asked, whole);
        let is_certain = (is_right_below || is_lettered)
            && (list.iter()).all(|(item, _)| names.iter().any(|asked| is_of(item, asked)))
            && (names.iter()).all(|asked| list.iter().any(|(item, _)| is_of(item, asked)));
        let last = list.len().saturating_sub(1);
        let told = |asked: &&str| {
            let items = list.iter().enumerate();
            let items = items.filter(|(_, (item, _))| is_of(item, asked));
            let ranges = items.filter_map(|(index, (_, range))| {
                // Whatever comes after the last goes on with it.
                let end = if index == last { answer.end } else { range.end };
                self.trimmed(range.start..end)
            });
            Some(ranges.collect()).filter(|ranges: &Vec<Range<usize>>| !ranges.is_empty())
        };
        is_certain.then(|| names.iter().map(told).collect())
    }

    /// Finds the answers that sections after all of the questions give by their numbers.
    pub(super) fn find_answers_at_the_end(
        &self,
        found: &[Found],
        questions: &mut [Vec<ExamQuestion>],
    ) {
        let Some((first, last)) = found.first().zip(found.last()) else {
            return;
        };
        let solution = self
            .headings_in(&(last.range.start..self.text.len()))
            .find(|(line, _, title)| line.start > last.range.start && names_solution(title));
        // "Solution" inside the last question is to that alone, and "Solutions" is not.
        let is_shared = last.list_until.is_some()
            || solution.as_ref().is_some_and(|(_, level, title)| {
                *level <= last.level
                    || fold(title)
                        .split(|character: char| !character.is_alphanumeric())
                        .any(|word| names_solution(word) && word.ends_with('s'))
            });
        let solution = solution.map(|(line, _, _)| line.start..self.text.len());
        // The sections after a list can have its numbers without a word that says so.
        let after_list = || {
            let until = last
                .list_until
                .filter(|_| first.list_until == last.list_until)?;
            Some(until..self.text.len())
        };
        let is_solution = solution.is_some();
        let Some(section) = solution.or_else(after_list) else {
            return;
        };
        // The work on the last question can seem to go on to the end of the note.
        let before = |answer: &[Range<usize>]| -> Vec<Range<usize>> {
            let ranges = answer.iter().filter(|range| range.start < section.start);
            ranges
                .filter_map(|range| self.trimmed(range.start..range.end.min(section.start)))
                .collect()
        };
        let numbers: Vec<String> = questions
            .iter()
            .filter_map(|parts| Some(parts.first()?.number.clone()))
            .collect();
        if numbers.len() != questions.len() {
            return;
        }
        let names: Vec<&str> = numbers.iter().map(String::as_str).collect();
        let is_answered = questions
            .iter()
            .flatten()
            .any(|question| !before(&question.answer).is_empty());
        let has_none = questions
            .iter()
            .flatten()
            .all(|question| question.answer.is_empty());
        if names.len() == 1 && !has_none {
            return;
        }
        let told = if names.len() == 1 {
            // It has the only solution there is.
            vec![self.trimmed(section.clone()).map(|section| vec![section])]
        } else {
            let list = Found {
                title: String::new(),
                title_until: 0,
                named_until: 0,
                range: section.clone(),
                given: Vec::new(),
                numbered_level: if is_solution { 0 } else { last.numbered_level },
                level: last.level,
                list_until: None,
            };
            self.answers_named(&names, &list, &section, is_shared && !is_answered)
        };

        let is_all_told = told.iter().all(Option::is_some);
        let is_any_told = told.iter().any(Option::is_some);
        if (is_answered && !is_all_told) || (!is_any_told && !(is_solution && is_shared)) {
            return;
        }
        let all: Vec<Range<usize>> = self.trimmed(section.clone()).into_iter().collect();
        for ((parts, found), told) in questions.iter_mut().zip(found).zip(told) {
            let is_told = told.is_some();
            let ranges = told.unwrap_or_else(|| all.clone());
            let by_part = match (parts.len(), ranges.as_slice()) {
                (2.., [range]) => {
                    if parts.iter().any(|part| !before(&part.answer).is_empty()) {
                        continue;
                    }
                    let names: Vec<&str> = (parts.iter())
                        .filter_map(|part| part.part.as_deref())
                        .collect();
                    // Below the heading that names the question itself.
                    let first = self.lines_in(range).first();
                    let below = first.filter(|line| line.heading().is_some());
                    let start = below.map_or(range.start, |line| line.end);
                    self.answers_named(&names, found, &(start..range.end), true)
                }
                _ => Vec::new(),
            };
            let has_parts = parts.len() > 1;
            for (index, part) in parts.iter_mut().enumerate() {
                let of_part = by_part.get(index).cloned().flatten();
                part.is_whole_solution = !(is_told && !has_parts || of_part.is_some());
                part.answer = before(&part.answer);
                part.answer
                    .extend(of_part.unwrap_or_else(|| ranges.clone()));
            }
        }
    }

    /// Parts without points of their own share those of the question.
    pub(super) fn find_points(&self, found: &Found, parts: &mut [ExamQuestion]) {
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
    pub(super) fn steps(&self, answer: &[Range<usize>]) -> usize {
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
