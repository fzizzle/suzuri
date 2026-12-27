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

use crate::sentences::{Below, Reader, heads_givens, length_inside, opens_answer, sentences};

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
const MOST_STEPS: usize = 12;
/// What comes before the number of a question, and what it counts as. "Step 2" and "Figure 2" are
/// not here: they answer no question.
const NAMING: &[(&str, Naming)] = &[
    ("question", Naming::Question),
    ("q", Naming::Question),
    ("exercise", Naming::Exercise),
    ("exercice", Naming::Exercise),
    ("problem", Naming::Exercise),
    ("probleme", Naming::Exercise),
    ("answer", Naming::Number),
    ("reponse", Naming::Number),
    ("solution", Naming::Number),
    ("part", Naming::Number),
    ("partie", Naming::Number),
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
    /// Whether code or a formula from a line above goes on in it.
    goes_on: bool,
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

    /// The name of the list item that starts here, as `a`, `3` or `4b`.
    fn label(&self) -> Option<String> {
        let text = self.content.trim_start();
        let text = text
            .strip_prefix(['-', '+'])
            .unwrap_or(text)
            .trim_start_matches([' ', '*', '_', '(']);
        let digits = text.bytes().take_while(u8::is_ascii_digit).count();
        let (number, rest) = text.split_at(digits);
        // Both `4b.` and `4.b)`.
        let letter = rest.strip_prefix('.').unwrap_or(rest);
        let letter = letter
            .split_once([')', '.'])
            .map(|(letter, _)| letter)
            .filter(|letter| {
                letter.len() == 1 && letter.bytes().all(|it| it.is_ascii_alphabetic())
            });
        let end = letter.map_or(digits, |letter| {
            digits + usize::from(rest.starts_with('.')) + letter.len()
        });
        let rest = text.get(end..)?.strip_prefix([')', '.'])?;
        let is_apart = rest.is_empty() || rest.starts_with([' ', '*', '_']);
        let is_name = digits <= 2 && end > 0;
        (!self.is_inside && is_apart && is_name)
            .then(|| format!("{number}{}", letter.unwrap_or_default()).to_ascii_lowercase())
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

    /// A question and its answer can both be in the heading.
    fn answer_in_title(&self) -> Option<usize> {
        let (_, title) = self.heading()?;
        if !is_question_heading(title) || !names_solution(title) {
            return None;
        }
        let answer = sentences(self.content)
            .into_iter()
            .skip(1)
            .find(|range| opens_answer(&self.content[range.clone()]))?;
        let prompt = &self.content[..answer.start];
        asks(
            prompt
                .split_once(['.', ':', '?'])
                .map_or(prompt, |(_, rest)| rest.trim()),
        )
        .then_some(self.start + answer.start)
    }

    /// Where an answer starts in this line, when the line says so.
    fn answer_start(&self) -> Option<usize> {
        if self.is_inside {
            return None;
        }
        let at = marked_answer(self.content)?;
        Some(if at == 0 {
            self.start
        } else {
            self.end - self.content.len() + at
        })
    }
}

/// Where a line without its quote marks says that an answer starts: at 0 when all of it is one.
fn marked_answer(content: &str) -> Option<usize> {
    let text = content.trim_start();
    if let Some((_, title)) = heading(content) {
        return names_solution(title).then_some(0);
    }
    if let Some((kind, title)) = text.strip_prefix("[!").and_then(|it| it.split_once(']')) {
        let kind = kind.trim().to_ascii_lowercase();
        let is_folded = title.starts_with('-') && !["question", "hint"].contains(&&*kind);
        let is_answer = is_folded
            || ["solution", "answer", "success", "check", "done"].contains(&&*kind)
            || names_solution(title);
        return is_answer.then_some(0);
    }
    if text.starts_with("<details") || opens_answer(text) {
        return Some(0);
    }
    // Behind the question, as in "What is the load? Answer: 4 N".
    let mut sentences = sentences(content).into_iter().skip(1);
    let answer = sentences.find(|range| {
        let sentence = content.get(range.clone()).unwrap_or_default();
        opens_answer(sentence)
    })?;
    Some(answer.start)
}

pub fn lines(text: &str) -> Vec<Line<'_>> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut fence: Option<&str> = None;
    let mut is_formula = false;
    // How deep the lines are that a formula can run through, and whether their `$$` pair up.
    let mut stretch: Option<(usize, bool)> = None;
    for line in text.split_inclusive('\n') {
        let end = start + line.trim_end_matches(['\n', '\r']).len();
        let (depth, content) = unquoted(line.trim_end_matches(['\n', '\r']), usize::MAX);
        let goes_on = fence.is_some() || is_formula;
        let mut is_inside = goes_on;
        if let Some(open) = fence {
            if fence_marker(content).is_some_and(|close| close.starts_with(open)) {
                fence = None;
            }
        } else if let Some(open) = fence_marker(content) {
            fence = Some(open);
            is_inside = true;
            stretch = None;
        } else {
            if ends_formulas(content, is_formula) {
                stretch = None;
            } else if stretch.is_none_or(|(of, _)| of != depth) {
                let from_here = text.get(start..).unwrap_or_default();
                stretch = Some((depth, dollars_pair_up(from_here, depth)));
            }
            is_formula =
                stretch.is_some_and(|(_, pairs)| pairs) && leaves_formula_open(content, is_formula);
            // A line with words before its `$$` begins outside the formula.
            let opened = content.trim().strip_prefix("$$");
            is_inside |= opened.is_some_and(|rest| {
                is_formula || rest.contains("$$") && !leaves_formula_open(content, false)
            });
        }
        lines.push(Line {
            start,
            end,
            depth,
            content,
            is_inside,
            goes_on,
        });
        start += line.len();
    }
    lines
}

/// A line cut at the `$$` that begin or end a displayed formula: those that are neither in code
/// nor behind a backslash. The pieces are outside a formula and inside one in turn, and `is_open`
/// says which the first is.
pub(crate) fn dollar_pieces(content: &str, mut is_open: bool) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut piece_start = 0;
    let mut at = 0;
    while let Some(rest) = content.get(at..)
        && let Some(first) = rest.chars().next()
    {
        if rest.starts_with("$$") {
            pieces.push(content.get(piece_start..at).unwrap_or_default());
            is_open = !is_open;
            at += 2;
            piece_start = at;
        } else if first == '\\' {
            at += rest.chars().take(2).map(char::len_utf8).sum::<usize>();
        } else if first == '`' && !is_open {
            at += length_inside(rest, first);
        } else {
            at += first.len_utf8();
        }
    }
    pieces.push(content.get(piece_start..).unwrap_or_default());
    pieces
}

fn leaves_formula_open(content: &str, is_open: bool) -> bool {
    let is_changed = dollar_pieces(content, is_open).len().is_multiple_of(2);
    is_open != is_changed
}

/// Whether no displayed formula runs into or across a line: the page draws none across a blank
/// line, a heading or code, and no `$$` may take a marked answer into one. An answer behind the
/// `$$` that close a formula is outside it, and ends nothing.
fn ends_formulas(content: &str, is_open: bool) -> bool {
    let takes_in = |answer| leaves_formula_open(content.get(..answer).unwrap_or_default(), is_open);
    content.trim().is_empty()
        || heading(content).is_some()
        || fence_marker(content).is_some()
        || marked_answer(content).is_some_and(takes_in)
}

/// Whether every `$$` has its partner before the stretch of lines that starts here is over. Where
/// one is left over there is no telling which, so the exam takes none of them for a formula and
/// reads the lines as words, which covers more. The page can still draw some of them.
fn dollars_pair_up(from_here: &str, depth: usize) -> bool {
    let mut is_left_open = false;
    for line in from_here.lines() {
        let (own_depth, content) = unquoted(line, usize::MAX);
        if own_depth != depth || ends_formulas(content, is_left_open) {
            break;
        }
        is_left_open = leaves_formula_open(content, is_left_open);
    }
    !is_left_open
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Naming {
    /// It says itself that this is a question.
    Question,
    Exercise,
    /// A number, as sections and steps have too.
    Number,
    /// The same, with nothing but a space behind it.
    BareNumber,
}

/// The name of a heading, as the note can also name a question.
#[derive(Debug, PartialEq)]
struct AnswerName {
    naming: Naming,
    /// `4a` is `4` and `a`.
    path: Vec<String>,
}

impl AnswerName {
    fn read(title: &str) -> Option<Self> {
        let title = fold(title).replace(['#', '*', '_'], " ");
        let mut words = title.split_whitespace().peekable();
        while let Some(word) = words.next() {
            let word = word.trim_matches(|character: char| !character.is_alphanumeric());
            let short = word
                .strip_prefix('q')
                .filter(|rest| rest.starts_with(|first: char| first.is_ascii_digit()));
            let naming = match short {
                Some(_) => Some(Naming::Question),
                None => NAMING
                    .iter()
                    .find(|(name, _)| *name == word)
                    .map(|(_, naming)| *naming),
            };
            let Some(naming) = naming else { continue };
            let name = match short {
                Some(name) => name,
                None => words.peek().copied().unwrap_or_default(),
            };
            // "Answer a question" names no part.
            let is_letter = name.len() == 1 && !["answer", "solution"].contains(&word);
            let marked = if is_letter {
                format!("{name})")
            } else {
                name.to_string()
            };
            let Some(mut path) = name_path(&marked) else {
                continue;
            };
            // "Question 2 (a)"
            let mut after = words.skip(usize::from(short.is_none()));
            if let [_] = path.as_slice()
                && let Some(part) = after.next().and_then(|word| word.strip_prefix('('))
                && let Some((part, _)) = part.split_once(')')
                && part.len() == 1
                && part.bytes().all(|byte| byte.is_ascii_alphabetic())
            {
                path.push(part.to_string());
            }
            return Some(Self { naming, path });
        }
        let mut words = title.split_whitespace();
        let first = words.next()?;
        if words
            .next()
            .is_some_and(|word| matches!(word.trim_end_matches(['.', ':']), "step" | "etape"))
        {
            return None;
        }
        let is_bare = first.bytes().all(|byte| byte.is_ascii_digit());
        let naming = if is_bare {
            Naming::BareNumber
        } else if first.ends_with([')', '.', ':']) || first.contains('.') {
            Naming::Number
        } else {
            return None;
        };
        name_path(first).map(|path| Self { naming, path })
    }

    fn says_question(&self) -> bool {
        matches!(self.naming, Naming::Question | Naming::Exercise)
    }

    /// Whether this names the question with that name, or a part of it. `whole` is the name of
    /// the question that it can be a part of.
    fn is_of(&self, name: &str, whole: Option<&AnswerName>) -> bool {
        let path = whole
            .and_then(|whole| self.path.strip_prefix(whole.path.as_slice()))
            .filter(|rest| !rest.is_empty())
            .unwrap_or(&self.path);
        let all = path.concat();
        // The answer to `4a` can be in section 4, with that to `4b`.
        let has_letter = |rest: &str| rest.starts_with(|first: char| first.is_ascii_alphabetic());
        path.first().is_some_and(|first| first == name)
            || all == name
            || path.join(" ") == name
            || (path.len() == 1 && name.strip_prefix(&*all).is_some_and(has_letter))
    }
}

/// The `2` and `a` of `2a`, `2(a)`, `2.a` and `2(a):`. A letter alone needs a mark behind it.
fn name_path(word: &str) -> Option<Vec<String>> {
    let mut path: Vec<String> = Vec::new();
    let mut rest = word;
    loop {
        let start = rest.trim_start_matches(['(', '.', ')']);
        let is_digit = start.starts_with(|first: char| first.is_ascii_digit());
        let length = start
            .bytes()
            .take_while(|byte| byte.is_ascii_alphanumeric() && byte.is_ascii_digit() == is_digit)
            .count();
        if length == 0 {
            break;
        }
        let (name, after) = start.split_at(length);
        let is_marked = after.starts_with([')', '.', ':']) || !path.is_empty();
        if length > if is_digit { 2 } else { 1 } || !(is_digit || is_marked) {
            return None;
        }
        path.push(name.to_string());
        rest = after;
    }
    (!path.is_empty()).then_some(path)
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

    /// What of `answer` answers each of the questions with these names, where the note tells it
    /// for certain. A wrong place would teach something wrong, so what is numbered for another
    /// reason, as steps are, counts for nothing. Unless they `can_count`, only names that say
    /// "question" do.
    fn answers_named(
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
    fn find_answers_at_the_end(&self, found: &[Found], questions: &mut [Vec<ExamQuestion>]) {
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
        let kind = if line.goes_on {
            // It goes on with what the line above opened.
            blocks.last().map_or(BlockKind::Formula, |block| block.kind)
        } else if line.is_inside && text.starts_with("$$") {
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
            && !line.goes_on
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

/// The level of a heading that has a number or a letter of its own.
fn numbered_level(heading: Option<(usize, &str)>) -> usize {
    heading
        .filter(|(_, title)| part_name(title).is_some())
        .map_or(0, |(level, _)| level)
}

fn question_number(title: &str) -> Option<String> {
    let number = first_number(title)?;
    if let Some(name) = AnswerName::read(title)
        && let [first, part] = name.path.as_slice()
        && first == &number
        && part.starts_with(|letter: char| letter.is_ascii_alphabetic())
    {
        let separator = if title.contains(&format!("({part})")) {
            " "
        } else {
            ""
        };
        return Some(format!("{number}{separator}{part}"));
    }
    Some(number)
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
