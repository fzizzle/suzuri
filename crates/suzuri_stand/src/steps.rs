//! Finds the exercises of a note and the steps they are solved in. Nothing is
//! guessed: a step is one that the note numbers, or a part of the exercise as
//! the question strip finds them.

#[cfg(test)]
mod tests;

use std::ops::Range;

use markdown_live_preview::{Question, note_questions, question_text::asks, without_block_ids};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use suzuri_study::parts::Parts;

use crate::results::{
    Wording, asks_to_show, formula_tells, results, table_tells, tells, without_results,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Exercise {
    /// The whole question, for when Space is held.
    pub question: Vec<Piece>,
    pub question_figure: Option<Figure>,
    /// Where the question stands in the note. Empty if nothing above the steps is called one or
    /// asks something.
    pub told: Range<usize>,
    pub steps: Vec<Step>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    /// "Step 3" or "3.", as the note has it. Empty for a part of an exercise.
    pub label: String,
    /// It is a further task of the step before it in the list, with the same label and title.
    pub goes_on: bool,
    /// Without the label. Markdown.
    pub title: String,
    /// What is asked at this place of the note. Markdown.
    pub ask: String,
    pub range: Range<usize>,
    /// What stands before the result.
    pub say: Vec<Piece>,
    /// A figure that stands before the result.
    pub figure: Option<Figure>,
    pub clue: Option<Clue>,
    /// All from the first result on, which stays covered until it is asked for.
    pub worked: Vec<Piece>,
    /// Warnings included with the answer can also talk about a later task.
    warnings: Vec<Range<usize>>,
    /// A place in the last thing that shows with the result.
    pub worked_at: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Clue {
    pub title: String,
    pub body: Vec<Piece>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub range: Range<usize>,
    pub kind: PieceKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PieceKind {
    /// A paragraph or a list item, as Markdown.
    Text(String),
    /// LaTeX on lines of its own, without its dollars.
    Formula(String),
    /// Rows of cells, as Markdown. The first row is the header.
    Table(Vec<Vec<String>>),
    Code(String),
    Figure(Figure),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Figure {
    pub range: Range<usize>,
    /// The picture as the note names it. `None` for what only the page can
    /// draw: a page of a PDF, a diagram, something interactive.
    pub picture: Option<String>,
}

/// A piece of the note with where it stands.
#[derive(Clone, Debug)]
pub(crate) struct Block {
    pub piece: Piece,
    pub heading: Option<usize>,
    /// Where each of the quotes around it starts, the outermost first.
    pub quotes: Vec<usize>,
    /// How many lists it is in, and its number or bullet if it opens an item.
    lists: usize,
    item: Option<String>,
}

impl Block {
    pub fn text(&self) -> Option<&str> {
        match &self.piece.kind {
            PieceKind::Text(text) => Some(text),
            _ => None,
        }
    }

    fn start(&self) -> usize {
        self.piece.range.start
    }
}

pub fn exercises(note: &str) -> Vec<Exercise> {
    if crate::fault::is(20) {
        return Vec::new();
    }
    let blocks = blocks(note);
    let questions = note_questions(note);
    let mut groups = named_steps(&blocks, &questions);
    // The entries of one question follow each other, one for each of its parts.
    for entries in questions.chunk_by(|a, b| a.source == b.source) {
        let (Some(first), Some(last)) = (entries.first(), entries.last()) else {
            continue;
        };
        let scope = first.source.start..last.scope_end;
        let is_told = groups
            .iter()
            .flatten()
            .any(|opening| scope.contains(&blocks[opening.block].start()));
        if is_told {
            continue;
        }
        let numbered = numbered_steps(&blocks, first.source.end..last.scope_end);
        groups.push(if numbered.len() > 1 {
            numbered
        } else {
            parts(&blocks, entries)
        });
    }
    groups.retain(|group| !group.is_empty());
    groups.sort_by_key(|group| group[0].block);

    let starts = groups
        .iter()
        .flatten()
        .map(|opening| opening.block)
        .collect::<Vec<_>>();
    let parts = Parts::new(note);
    let mut before = 0;
    let mut exercises = groups
        .iter()
        .map(|group| {
            let exercise = read_exercise(&blocks, group, &starts, before, &questions, &parts);
            before = exercise.steps.last().map_or(before, |step| step.range.end);
            exercise
        })
        .collect::<Vec<_>>();
    let mut later = Vec::new();
    for exercise in exercises.iter_mut().rev() {
        keep_back(exercise, &mut later);
    }
    exercises
}

// --- Openings ---

/// Where a step begins.
struct Opening {
    block: usize,
    /// "Step 2a" comes after "Step 2".
    number: (u32, Option<char>),
    label: String,
    title: String,
    /// What follows the title in the same paragraph.
    rest: String,
}

fn named_steps(blocks: &[Block], questions: &[Question]) -> Vec<Vec<Opening>> {
    let mut groups: Vec<Vec<Opening>> = Vec::new();
    for (index, block) in blocks.iter().enumerate() {
        let Some((head, rest)) = head_of(block) else {
            continue;
        };
        let Some((label, number, title)) = step_name(&head) else {
            continue;
        };
        let opening = Opening {
            block: index,
            number,
            label,
            title: clean_title(title),
            rest: rest.to_string(),
        };
        let goes_on = groups.last_mut().filter(|group| {
            group.last().is_some_and(|last| {
                let between = blocks[last.block].start()..block.start();
                if questions
                    .iter()
                    .any(|question| between.contains(&question.source.start))
                {
                    return false;
                }
                // A new part of the same question can start again at Step 1.
                last.number < number
                    || questions.windows(2).any(|pair| {
                        pair[0].source == pair[1].source
                            && pair[0].source.end <= between.start
                            && between.start < pair[0].scope_end
                            && (pair[0].scope_end..pair[1].scope_end).contains(&between.end)
                    })
            })
        });
        match goes_on {
            Some(group) => group.push(opening),
            None => groups.push(vec![opening]),
        }
    }
    groups
}

/// "3. …", all written the same way as the first of them.
fn numbered_steps(blocks: &[Block], scope: Range<usize>) -> Vec<Opening> {
    let mut found: Vec<Opening> = Vec::new();
    for (index, block) in blocks.iter().enumerate() {
        if !scope.contains(&block.start()) {
            continue;
        }
        let Some((head, rest)) = head_of(block) else {
            continue;
        };
        let item = block.item.as_deref().filter(|item| *item != BULLET);
        let numbered = match item {
            Some(item) => number_before(item).map(|(number, _)| (number, head.as_str())),
            None => number_before(&head),
        };
        let Some((number, title)) = numbered else {
            continue;
        };
        let goes_on = found.last().is_none_or(|last| {
            let last_block = &blocks[last.block];
            last.number.0 < number
                && (
                    last_block.heading,
                    last_block.lists,
                    last_block.quotes.len(),
                ) == (block.heading, block.lists, block.quotes.len())
        });
        if goes_on {
            found.push(Opening {
                block: index,
                number: (number, None),
                label: format!("{number}."),
                title: clean_title(title),
                rest: rest.to_string(),
            });
        }
    }
    found
}

/// The parts of a question that a heading below it names.
fn parts(blocks: &[Block], entries: &[Question]) -> Vec<Opening> {
    entries
        .windows(2)
        .filter(|pair| pair[1].text != entries[0].text)
        .filter_map(|pair| {
            let start = pair[0].scope_end;
            let block = blocks.iter().position(|block| block.start() >= start)?;
            let title = blocks[block]
                .text()
                .filter(|_| blocks[block].heading.is_some())?;
            Some(Opening {
                block,
                number: (0, None),
                label: String::new(),
                title: title.to_string(),
                rest: String::new(),
            })
        })
        .collect()
}

/// A heading, or the bold words a paragraph opens with and the rest of it.
fn head_of(block: &Block) -> Option<(String, &str)> {
    let text = block.text()?;
    if block.heading.is_some() {
        return Some((text.replace("**", ""), ""));
    }
    let mark = ["**", "__"]
        .into_iter()
        .find(|mark| text.starts_with(mark))?;
    let (head, rest) = text[mark.len()..].split_once(mark)?;
    let rest = rest.trim_start_matches(|character: char| {
        character.is_whitespace() || matches!(character, '.' | ',' | ':' | ';' | '–' | '—')
    });
    Some((head.to_string(), rest))
}

/// The label, the number and the title of "Step 3, integrate".
pub(crate) fn step_name(head: &str) -> Option<(String, (u32, Option<char>), &str)> {
    let head = head.trim();
    let word_end = head.find(|character: char| !character.is_alphabetic())?;
    let word = head[..word_end].to_lowercase();
    if !matches!(word.as_str(), "step" | "étape" | "etape") {
        return None;
    }
    let after = head[word_end..].trim_start();
    let digits = after.len() - after.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let number = after[..digits].parse().ok()?;
    let mut rest = after[digits..].chars();
    let is_word = |character: Option<char>| character.is_some_and(char::is_alphanumeric);
    let letter = rest.next().filter(char::is_ascii_lowercase);
    let rest = match letter {
        Some(_) => rest.as_str(),
        None => &after[digits..],
    };
    if is_word(rest.chars().next()) {
        return None;
    }
    let label = head[..head.len() - rest.len()].to_string();
    Some((label, (number, letter), rest))
}

/// The 3 of "3. Integrate" and of "3) Integrate", and not of "3.2 Beams".
fn number_before(text: &str) -> Option<(u32, &str)> {
    let digits = text.find(|character: char| !character.is_ascii_digit())?;
    let rest = text[digits..].strip_prefix(['.', ')'])?;
    if rest.starts_with(|character: char| character.is_ascii_digit()) {
        return None;
    }
    Some((text[..digits].parse().ok()?, rest))
}

fn clean_title(title: &str) -> String {
    let title = title.trim_matches(|character: char| {
        character.is_whitespace() || matches!(character, '.' | ',' | ':' | ';' | '–' | '—' | '-')
    });
    let mut characters = title.chars();
    match characters.next() {
        Some(first) => first.to_uppercase().chain(characters).collect(),
        None => String::new(),
    }
}

// --- What a step holds ---

/// A marked answer can follow the prompt in the very same paragraph.
fn before_answer(text: &str) -> &str {
    for (index, letter) in text.char_indices() {
        if !matches!(letter, 'A' | 'a' | 'R' | 'r' | 'S' | 's') {
            continue;
        }
        let before = text[..index].trim_end_matches(['*', '_']);
        if !before.is_empty()
            && !before.ends_with('\n')
            && !before.trim_end().ends_with(['.', '?', '!'])
        {
            continue;
        }
        let Some((word, _)) = text[index..].split_once(':') else {
            break;
        };
        let word = word.trim_end_matches(['*', '_', ' ']).to_lowercase();
        if matches!(word.as_str(), "answer" | "réponse" | "solution") {
            if (crate::fault::is(4) && (before.is_empty() || before.ends_with('\n')))
                || (crate::fault::is(5) && !before.is_empty() && !before.ends_with('\n'))
            {
                continue;
            }
            return before.trim_end();
        }
    }
    text
}

fn read_exercise(
    blocks: &[Block],
    group: &[Opening],
    starts: &[usize],
    before: usize,
    questions: &[Question],
    parts: &Parts,
) -> Exercise {
    let start = blocks[group[0].block].start();
    let asked = questions
        .iter()
        .rfind(|question| (question.source.start..question.scope_end).contains(&start))
        .map(|question| question.source.clone());
    let first_heading =
        blocks[..group[0].block]
            .iter()
            .rfind(|block| match blocks[group[0].block].heading {
                Some(level) => block.heading.is_some_and(|other| other < level),
                None => block.heading.is_some(),
            });
    // The first step under the question: what is below it can give an answer away.
    let work = asked.as_ref().map_or(start, |asked| {
        starts
            .iter()
            .map(|block| blocks[*block].start())
            .find(|start| *start > asked.start)
            .unwrap_or(start)
    });
    // Where the note calls nothing a question, the last paragraph above that asks something is it.
    let task = blocks[..group[0].block].iter().rposition(|block| {
        asked.is_none()
            && block.start() >= before
            && block.heading.is_none()
            && block.quotes.is_empty()
            && block.text().is_some_and(|text| asks(before_answer(text)))
    });
    let told = match (&asked, task, first_heading) {
        (Some(asked), _, _) => asked.start..asked.end.min(work),
        (None, Some(task), _) => {
            let heading = blocks[..task].iter().rfind(|block| block.heading.is_some());
            let begins = heading.map_or(0, |heading| heading.piece.range.end);
            begins.max(before)..blocks[task].piece.range.end
        }
        (None, None, Some(heading)) => heading.piece.range.end.max(before)..start,
        (None, None, None) => before..start,
    };
    let above = blocks
        .iter()
        .filter(|block| told.contains(&block.start()) && block.heading.is_none())
        .collect::<Vec<_>>();
    // A hint or a solution in the question is no part of it.
    // Without a question no box is one either.
    let depth = asked
        .as_ref()
        .and_then(|_| blocks.iter().find(|block| told.contains(&block.start())))
        .map_or(0, |block| block.quotes.len());
    let mut question = above
        .iter()
        .filter(|block| block.quotes.len() <= depth)
        .filter(|block| !matches!(block.piece.kind, PieceKind::Figure(_)))
        .map(|block| without_callout_mark(block))
        .collect::<Vec<_>>();
    question.retain_mut(|piece| {
        if let PieceKind::Text(text) = &mut piece.kind {
            text.truncate(before_answer(text).len());
            return !text.is_empty();
        }
        true
    });
    // A picture in a solution box, or below the answer, is part of the solution.
    let answer = blocks.iter().find(|block| {
        (told.start..work).contains(&block.start())
            && block.quotes.len() <= depth
            && block.text().is_some_and(|text| before_answer(text) != text)
    });
    let end = answer.map_or(work, Block::start);
    let question_figure = blocks
        .iter()
        .filter(|block| (told.start..end).contains(&block.start()) && block.quotes.len() <= depth)
        .find_map(|block| figure(&block.piece))
        .or_else(|| drawing_above(&blocks[..group[0].block], start, starts, parts))
        .filter(|figure| figure.range.start < end);

    let ask_here = |place: usize| {
        let entry = questions.iter().find(|question| {
            Some(&question.source) == asked.as_ref() && place < question.scope_end
        });
        match entry {
            // Steps in the same section as the question are in its text.
            Some(entry) if entry.source.end <= work => before_answer(&entry.text).to_string(),
            _ => {
                let texts = question.iter().filter_map(|piece| match &piece.kind {
                    PieceKind::Text(text) => Some(text),
                    _ => None,
                });
                // What only stands above the steps can say what they find.
                let asked = match (&asked, task) {
                    (Some(_), _) => texts.clone().next(),
                    (None, Some(_)) => texts.clone().next_back(),
                    (None, None) => None,
                };
                asked
                    .cloned()
                    .or_else(|| Some(first_heading?.text()?.to_string()))
                    .unwrap_or_default()
            }
        }
    };

    let steps: Vec<Step> = group
        .iter()
        .flat_map(|opening| {
            let first = &blocks[opening.block];
            let after = opening.block + 1;
            let length = blocks[after..]
                .iter()
                .enumerate()
                .position(|(index, block)| {
                    let is_next = starts.contains(&(after + index));
                    let is_above = match first.heading {
                        Some(level) => block.heading.is_some_and(|other| other <= level),
                        None => block.heading.is_some() || block.lists < first.lists,
                    };
                    let is_question = questions.iter().any(|question| {
                        (first.piece.range.end..=block.start()).contains(&question.source.start)
                    });
                    is_next || is_above || is_question || block.quotes.len() < first.quotes.len()
                })
                .unwrap_or(blocks.len() - after);
            read_steps(
                opening,
                first,
                &blocks[after..after + length],
                ask_here(first.start()),
            )
        })
        .collect();
    Exercise {
        question,
        question_figure,
        told: if asked.is_some() || task.is_some() {
            told
        } else {
            start..start
        },
        steps,
    }
}

fn keep_back(exercise: &mut Exercise, later: &mut Vec<crate::results::Found>) {
    // A title can be shared by several tasks. An early hint or sentence can also
    // give away what the student is still to find in a later step.
    for step in exercise.steps.iter_mut().rev() {
        let safe = |piece: &Piece| match &piece.kind {
            PieceKind::Text(text) => !tells(text, later),
            PieceKind::Formula(latex) => !formula_tells(latex, later),
            PieceKind::Table(rows) => !table_tells(rows, later),
            _ => true,
        };
        // A table in a warning is not a second result of the step itself.
        for warning in &step.warnings {
            let inside = |piece: &Piece| warning.contains(&piece.range.start);
            if step
                .worked
                .iter()
                .any(|piece| inside(piece) && !safe(piece))
            {
                step.worked.retain(|piece| !inside(piece));
            }
        }
        if !later.is_empty() {
            if !crate::fault::is(6) {
                step.title = without_results(&step.title, later, Wording::Title);
            }
            // What a step in words alone finds is its own, also when a later one says it again.
            let mut first = None;
            if !crate::fault::is(15) && step.worked.iter().all(is_text) {
                if !crate::fault::is(16)
                    && let Some(from) = step.say.iter().position(|piece| !safe(piece))
                {
                    step.worked.splice(0..0, step.say.split_off(from));
                }
                first = step.worked.iter().find_map(|piece| {
                    let found = results(std::slice::from_ref(piece));
                    Some((piece.range.clone(), found.into_iter().next()?))
                });
            }
            if !crate::fault::is(7) {
                step.say.retain(safe);
            }
            step.worked.retain_mut(|piece| {
                if !is_text(piece) || safe(piece) {
                    return true;
                }
                // The same sentence or formula can also give away another step.
                let Some((_, own)) = first.as_ref().filter(|(range, _)| *range == piece.range)
                else {
                    return crate::fault::is(17);
                };
                let others = later
                    .iter()
                    .filter(|answer| {
                        !own.left.is(&answer.left)
                            || !crate::statements::is_same_value(&own.value, &answer.value)
                    })
                    .cloned()
                    .collect::<Vec<_>>();
                if !crate::fault::is(18)
                    && let PieceKind::Text(text) = &mut piece.kind
                {
                    *text = without_results(text, &others, Wording::Title);
                }
                true
            });
            step.clue
                .take_if(|clue| tells(&clue.title, later) || !clue.body.iter().all(safe));
        }
        let own = results(&step.worked);
        later.retain(|result| !own.contains(result));
        later.extend(own);
        if !crate::fault::is(4) && !crate::fault::is(5) {
            step.ask = without_results(&step.ask, later, Wording::QuietLine);
        }
    }
    let is_question = !exercise.told.is_empty();
    let mut proof_follows = false;
    exercise.question.retain_mut(|piece| {
        let target = std::mem::take(&mut proof_follows);
        match &mut piece.kind {
            PieceKind::Text(text) if is_question => {
                proof_follows = asks_to_show(text);
                *text = without_results(text, later, Wording::Statement);
                true
            }
            PieceKind::Text(text) => crate::fault::is(4) || !tells(text, later),
            PieceKind::Formula(latex) if is_question => {
                if (crate::fault::is(13) || !target) && !crate::fault::is(9) {
                    crate::results::hide_formula(latex, later, true);
                }
                true
            }
            PieceKind::Formula(latex) => !formula_tells(latex, later),
            PieceKind::Table(rows) => !table_tells(rows, later),
            _ => true,
        }
    });
}

/// The last drawing above the steps that is there for them. After the first step of the problem it
/// can show what that finds.
fn drawing_above(above: &[Block], start: usize, starts: &[usize], parts: &Parts) -> Option<Figure> {
    let is_first = |step: &usize| {
        let step = above.get(*step).map(Block::start);
        step.is_some_and(|step| parts.is_same_problem(step, start))
    };
    let first = starts.iter().copied().filter(is_first).min();
    above[..first.unwrap_or(above.len())]
        .iter()
        .rev()
        .filter(|block| parts.is_about(block.start(), start))
        // A box can hold the solution.
        .filter(|block| block.quotes.is_empty())
        .find_map(|block| figure(&block.piece))
}

/// A box in a step, with its kind and where it begins.
struct Aside {
    starts: usize,
    kind: String,
    clue: Clue,
}

/// The step at `opening`, and after it what the note asks for further on in it: words that lead
/// to another result are a task of their own, or one key would bring both results.
fn read_steps(opening: &Opening, first: &Block, blocks: &[Block], ask: String) -> Vec<Step> {
    let depth = first.quotes.len();
    let mut main = Vec::new();
    if !opening.rest.is_empty() {
        main.push(Piece {
            range: first.piece.range.clone(),
            kind: PieceKind::Text(opening.rest.clone()),
        });
    }
    let mut asides: Vec<Aside> = Vec::new();
    for block in blocks {
        let quote = block.quotes.get(depth).copied();
        let same = asides
            .last_mut()
            .filter(|aside| Some(aside.starts) == quote);
        if let Some(aside) = same {
            aside.clue.body.push(without_callout_mark(block));
            continue;
        }
        let callout = block.text().and_then(callout).zip(quote);
        let Some(((kind, title, body), starts)) = callout else {
            main.push(shown_piece(block));
            continue;
        };
        let body = (!body.is_empty()).then(|| Piece {
            range: block.piece.range.clone(),
            kind: PieceKind::Text(body.to_string()),
        });
        let clue = Clue {
            title: title.to_string(),
            body: body.into_iter().collect(),
        };
        asides.push(Aside { starts, kind, clue });
    }
    let end = blocks
        .last()
        .map_or(first.piece.range.end, |block| block.piece.range.end);

    let mut tasks = Vec::new();
    for task in tasks_begin(&main).into_iter().rev() {
        tasks.push(main.split_off(task));
    }
    tasks.push(main);
    tasks.reverse();
    // An empty step has a place too.
    let starts = tasks
        .iter()
        .enumerate()
        .map(|(index, task)| match task.first() {
            Some(piece) if index > 0 => piece.range.start,
            _ => first.start(),
        })
        .collect::<Vec<_>>();
    let mut steps = Vec::new();
    for (index, task) in tasks.into_iter().enumerate() {
        let next = starts.get(index + 1).copied();
        let after = asides
            .iter()
            .position(|aside| next.is_some_and(|next| aside.starts >= next));
        let rest = asides.split_off(after.unwrap_or(asides.len()));
        let own = std::mem::replace(&mut asides, rest);
        let mut step = read_task(task, own, &opening.title, starts[index]);
        step.label = opening.label.clone();
        step.goes_on = index > 0;
        step.ask = ask.clone();
        step.range.end = next.unwrap_or(end);
        // The drawing of a step is there for all of its tasks.
        if step.figure.is_none() {
            step.figure = steps.last().and_then(|before: &Step| before.figure.clone());
        }
        steps.push(step);
    }
    steps
}

/// Where the tasks of a step after its first begin: at the words right before a result that has
/// another one above it.
fn tasks_begin(main: &[Piece]) -> Vec<usize> {
    let mut begins = Vec::new();
    let mut last_result: Option<usize> = None;
    for (index, piece) in main.iter().enumerate() {
        if !is_result(piece) {
            continue;
        }
        if let Some(before) = last_result.filter(|before| before + 1 < index)
            && is_text(&main[index - 1])
        {
            // Words further up can say the result already.
            let found = results(std::slice::from_ref(piece));
            let tells_it = |piece: &Piece| match &piece.kind {
                PieceKind::Text(text) => tells(text, &found),
                _ => false,
            };
            let between = &main[before + 1..index];
            let told = between.iter().position(tells_it);
            begins.push(told.map_or(index - 1, |told| before + 1 + told));
        }
        last_result = Some(index);
    }
    begins
}

fn is_result(piece: &Piece) -> bool {
    !matches!(piece.kind, PieceKind::Text(_) | PieceKind::Figure(_))
}

fn is_text(piece: &Piece) -> bool {
    matches!(piece.kind, PieceKind::Text(_))
}

/// One task of a step: what it says, and what it finds.
fn read_task(mut main: Vec<Piece>, mut asides: Vec<Aside>, title: &str, start: usize) -> Step {
    let clue_end = |clue: &Clue| clue.body.last().map_or(0, last_place);
    // What the note warns of after a result is about that result.
    let found_at = main.iter().find(|piece| is_result(piece));
    let found_at = found_at.map(|piece| piece.range.start);
    let warnings = asides.extract_if(.., |aside| {
        is_warning(&aside.kind) && found_at.is_some_and(|found| aside.starts > found)
    });
    let warnings = warnings.collect::<Vec<_>>();
    let mut clue = asides
        .iter()
        .position(|aside| is_clue(&aside.kind))
        .map(|index| asides.remove(index).clue);

    let result = main
        .iter()
        .position(is_result)
        // Without a formula or a table the drawing is what the step is for.
        .or_else(|| main.iter().position(|piece| !is_text(piece)))
        // One paragraph alone tells the result; before others it says what to do.
        .unwrap_or(if main.len() > 1 { 1 } else { 0 });
    let mut worked = main.split_off(result.min(main.len()));
    let mut say = main;
    if worked.is_empty() {
        worked = asides
            .into_iter()
            .filter(|aside| !is_clue(&aside.kind))
            .flat_map(|aside| aside.clue.body)
            .collect();
    }
    let mut warning_ranges = Vec::new();
    for Aside { starts, clue, .. } in warnings {
        warning_ranges.push(starts..(clue_end(&clue).max(starts) + 1));
        let title = clue.title.replace("**", "");
        let title = (!title.is_empty()).then(|| Piece {
            range: starts..starts + 1,
            kind: PieceKind::Text(format!("**{title}**")),
        });
        let after = worked.iter().position(|piece| piece.range.start > starts);
        let place = after.unwrap_or(worked.len());
        worked.splice(place..place, title.into_iter().chain(clue.body));
    }
    // Words before the result, or a clue, that say it wait for it as well.
    let found = results(&worked);
    let tells_it = |piece: &Piece| match &piece.kind {
        PieceKind::Text(text) => tells(text, &found),
        PieceKind::Formula(latex) => formula_tells(latex, &found),
        PieceKind::Table(rows) => table_tells(rows, &found),
        _ => false,
    };
    if let Some(from) = say.iter().position(tells_it) {
        worked.splice(0..0, say.split_off(from));
    }
    if let Some(told) =
        clue.take_if(|clue| tells(&clue.title, &found) || clue.body.iter().any(tells_it))
    {
        worked.extend(told.body);
    }
    let figure = say.iter().find_map(figure);
    say.retain(is_text);

    let worked_at = worked
        .last()
        .map_or(start, last_place)
        .max(clue.as_ref().map_or(0, clue_end));
    Step {
        label: String::new(),
        goes_on: false,
        title: without_results(title, &found, Wording::Title),
        ask: String::new(),
        range: start..start,
        say,
        figure,
        clue,
        worked,
        worked_at,
        warnings: warning_ranges,
    }
}

fn last_place(piece: &Piece) -> usize {
    piece.range.end.saturating_sub(1).max(piece.range.start)
}

fn figure(piece: &Piece) -> Option<Figure> {
    match &piece.kind {
        PieceKind::Figure(figure) => Some(figure.clone()),
        _ => None,
    }
}

/// A piece on its own does not show that it was a heading or in a list.
fn shown_piece(block: &Block) -> Piece {
    let mut piece = block.piece.clone();
    if let PieceKind::Text(text) = &mut piece.kind {
        if block.heading.is_some() {
            *text = format!("**{}**", text.replace("**", ""));
        } else if let Some(item) = &block.item {
            *text = format!("{item} {text}");
        }
    }
    piece
}

fn without_callout_mark(block: &Block) -> Piece {
    let mut piece = shown_piece(block);
    if let Some((_, title, body)) = block.text().and_then(callout) {
        piece.kind = PieceKind::Text(format!("{title}\n{body}").trim().to_string());
    }
    piece
}

/// The kind, the title and the first paragraph of a callout.
pub(crate) fn callout(text: &str) -> Option<(String, &str, &str)> {
    let (kind, rest) = text.strip_prefix("[!")?.split_once(']')?;
    let rest = rest.strip_prefix(['+', '-']).unwrap_or(rest);
    let (title, body) = rest.split_once('\n').unwrap_or((rest, ""));
    Some((kind.trim().to_lowercase(), title.trim(), body.trim()))
}

fn is_clue(kind: &str) -> bool {
    matches!(kind, "tip" | "hint" | "clue" | "indice" | "astuce") || is_warning(kind)
}

fn is_warning(kind: &str) -> bool {
    matches!(kind, "warning" | "caution" | "attention")
}

// --- Blocks ---

const BULLET: &str = "•";

/// The note as one row of pieces, each with its place.
pub(crate) fn blocks(note: &str) -> Vec<Block> {
    let note = &without_comments(&suzuri_note_text::blank_properties(note));
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_MATH
        | Options::ENABLE_WIKILINKS;
    let mut writer = Writer {
        note,
        blocks: Vec::new(),
        run: None,
        heading: None,
        quotes: Vec::new(),
        lists: Vec::new(),
        item: None,
    };
    let mut events = Parser::new_ext(note, options).into_offset_iter();
    while let Some((event, range)) = events.next() {
        match event {
            Event::Start(Tag::BlockQuote(_)) => {
                writer.end_run();
                writer.quotes.push(range.start);
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                writer.end_run();
                writer.quotes.pop();
            }
            Event::Start(Tag::Heading { level, .. }) => {
                writer.end_run();
                writer.heading = Some(level as usize);
            }
            Event::End(TagEnd::Heading(_)) => {
                writer.end_run();
                writer.heading = None;
            }
            Event::Start(Tag::List(first)) => {
                writer.end_run();
                writer.lists.push(first);
            }
            Event::End(TagEnd::List(_)) => {
                writer.end_run();
                writer.lists.pop();
            }
            Event::Start(Tag::Item) => {
                writer.end_run();
                writer.item = Some(match writer.lists.last_mut() {
                    Some(Some(number)) => {
                        *number += 1;
                        format!("{}.", *number - 1)
                    }
                    _ => BULLET.to_string(),
                });
            }
            Event::DisplayMath(latex) => {
                writer.push(range, PieceKind::Formula(latex.trim().to_string()));
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                skip_to(&mut events, |end| matches!(end, TagEnd::Image));
                let picture = is_picture(&dest_url).then(|| dest_url.to_string());
                writer.push_figure(range, picture);
            }
            Event::Start(Tag::Table(_)) => {
                let mut rows: Vec<Vec<String>> = Vec::new();
                for (event, range) in events.by_ref() {
                    match event {
                        Event::Start(Tag::TableHead | Tag::TableRow) => rows.push(Vec::new()),
                        Event::Start(Tag::TableCell) => {
                            let cell = note[range].trim_matches(['|', ' ']);
                            if let Some(row) = rows.last_mut() {
                                row.push(cell.replace("\\|", "|"));
                            }
                        }
                        Event::End(TagEnd::Table) => break,
                        _ => {}
                    }
                }
                // The mark that names the table stands right under it, where a row would.
                rows.pop_if(|row| {
                    let row = row.join("");
                    !row.is_empty() && without_block_ids(&row).is_empty()
                });
                writer.push(range, PieceKind::Table(rows));
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                let code = text_to(&mut events, |end| matches!(end, TagEnd::CodeBlock));
                let is_diagram =
                    matches!(&kind, CodeBlockKind::Fenced(name) if &**name == "mermaid");
                if is_diagram {
                    writer.push_figure(range, None);
                } else {
                    writer.push(range, PieceKind::Code(code.trim_end().to_string()));
                }
            }
            Event::Start(Tag::HtmlBlock) => {
                let html = text_to(&mut events, |end| matches!(end, TagEnd::HtmlBlock));
                if html.contains("<iframe") || html.contains("<img") {
                    writer.push_figure(range, None);
                }
            }
            Event::Start(Tag::Paragraph | Tag::FootnoteDefinition(_))
            | Event::End(TagEnd::Paragraph | TagEnd::Item | TagEnd::FootnoteDefinition)
            | Event::Rule => writer.end_run(),
            _ => writer.go_on(range),
        }
    }
    writer.end_run();
    writer.blocks
}

struct Writer<'a> {
    note: &'a str,
    blocks: Vec<Block>,
    /// The text that is being read. Items of a list can have it without a
    /// paragraph around it.
    run: Option<Range<usize>>,
    heading: Option<usize>,
    quotes: Vec<usize>,
    lists: Vec<Option<u64>>,
    item: Option<String>,
}

impl Writer<'_> {
    fn go_on(&mut self, range: Range<usize>) {
        let run = self.run.get_or_insert(range.clone());
        run.end = run.end.max(range.end);
    }

    fn end_run(&mut self) {
        let Some(run) = self.run.take() else {
            return;
        };
        let source = &self.note[run.clone()];
        // A place in the text itself, not in the line above it.
        let marks = |character: char| character.is_whitespace() || character == '>';
        let start = run.start + source.len() - source.trim_start_matches(marks).len();
        let depth = self.quotes.len();
        let text = source
            .trim_matches(marks)
            .lines()
            .map(|line| {
                let mut line = line.trim();
                for _ in 0..depth {
                    line = line.strip_prefix('>').unwrap_or(line).trim_start();
                }
                line
            })
            .collect::<Vec<_>>()
            .join("\n");
        let text = without_block_ids(&text);
        // The full stop after a formula is not worth a line.
        if text.contains(char::is_alphanumeric) {
            let end = start + source.trim_matches(marks).len();
            self.add(start..end, PieceKind::Text(text));
        }
    }

    fn push(&mut self, range: Range<usize>, kind: PieceKind) {
        self.end_run();
        self.add(range, kind);
    }

    fn push_figure(&mut self, range: Range<usize>, picture: Option<String>) {
        let figure = Figure {
            range: range.clone(),
            picture,
        };
        self.push(range, PieceKind::Figure(figure));
    }

    fn add(&mut self, range: Range<usize>, kind: PieceKind) {
        self.blocks.push(Block {
            piece: Piece { range, kind },
            heading: self.heading,
            quotes: self.quotes.clone(),
            lists: self.lists.len(),
            item: self.item.take(),
        });
    }
}

fn is_picture(target: &str) -> bool {
    let is_file = !target.contains("://");
    let kind = target.rsplit_once('.').map(|(_, kind)| kind.to_lowercase());
    is_file
        && kind.is_some_and(|kind| {
            matches!(
                kind.as_str(),
                "svg" | "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp"
            )
        })
}

fn skip_to<'a>(
    events: &mut impl Iterator<Item = (Event<'a>, Range<usize>)>,
    is_end: impl Fn(&TagEnd) -> bool,
) {
    text_to(events, is_end);
}

fn text_to<'a>(
    events: &mut impl Iterator<Item = (Event<'a>, Range<usize>)>,
    is_end: impl Fn(&TagEnd) -> bool,
) -> String {
    let mut text = String::new();
    for (event, _) in events {
        match event {
            Event::End(end) if is_end(&end) => break,
            Event::Text(part) | Event::Html(part) => text.push_str(&part),
            _ => {}
        }
    }
    text
}

/// Blanks what stands between two `%%`, which the page does not show either.
/// Every place stays where it is.
fn without_comments(note: &str) -> String {
    let mut shown = String::with_capacity(note.len());
    for (index, part) in note.split("%%").enumerate() {
        let is_last = shown.len() + part.len() >= note.len();
        if index % 2 == 0 {
            shown.push_str(part);
        } else if note[shown.len()..].contains("%%") {
            shown.extend(part.chars().map(|character| {
                if character == '\n' {
                    "\n".to_string()
                } else {
                    " ".repeat(character.len_utf8())
                }
            }));
        } else {
            shown.push_str(part);
        }
        if !is_last {
            shown.push_str("  ");
        }
    }
    shown
}
