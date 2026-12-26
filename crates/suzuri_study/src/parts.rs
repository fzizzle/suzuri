//! The parts of a note: what stands under a heading, or from a line that begins an exercise.
//! A letter can mean one thing in one part and another in the next, so what is said of it in a
//! part counts there, and in the parts inside of it.

const PAIRS: &[(&str, &str)] = &[("%%", "%%"), ("<!--", "-->")];

/// A line of the note that is not in the properties, in code or hidden.
pub enum Line<'a> {
    Text {
        start: usize,
        /// Without the end of the line.
        line: &'a str,
        /// How long the quote marks before its words are.
        quoted: usize,
        /// Without quote marks and the spaces before it.
        written: &'a str,
        is_hidden: bool,
    },
    /// A block of code begins.
    Code,
}

/// The lines of a note in their order. Only the first line of a block of code is among them, and
/// of what is hidden.
pub fn lines(text: &str) -> impl Iterator<Item = Line<'_>> {
    enum In<'a> {
        Text,
        Properties,
        Fence(&'a str),
        /// Until this closes it.
        Hidden(&'static str),
    }
    let mut state = In::Text;
    let mut start = 0;
    text.split_inclusive('\n').filter_map(move |line| {
        let at = start;
        start += line.len();
        let line = line.trim_end_matches(['\n', '\r']);
        let quoted = quote_length(line);
        let written = line[quoted..].trim_start();
        match state {
            In::Properties => {
                if line.trim_end() == "---" {
                    state = In::Text;
                }
                return None;
            }
            In::Fence(fence) => {
                if written.starts_with(fence)
                    && written.trim_start_matches(&fence[..1]).trim().is_empty()
                {
                    state = In::Text;
                }
                return None;
            }
            In::Hidden(end) => {
                if written.contains(end) {
                    state = In::Text;
                }
                return None;
            }
            In::Text => {}
        }
        if at == 0 && line.trim_end() == "---" {
            state = In::Properties;
            return None;
        }
        if let Some(fence) = ["```", "~~~"].into_iter().find(|f| written.starts_with(f)) {
            state = In::Fence(fence);
            return Some(Line::Code);
        }
        for (begins, ends) in PAIRS {
            if let Some(rest) = written.strip_prefix(begins)
                && !rest.contains(ends)
            {
                state = In::Hidden(ends);
            }
        }
        Some(Line::Text {
            start: at,
            line,
            quoted,
            written,
            is_hidden: PAIRS.iter().any(|(begins, _)| written.starts_with(begins)),
        })
    })
}

#[derive(Debug)]
pub struct Part {
    pub start: usize,
    level: usize,
    /// Empty where a line that is no heading begins it.
    pub title: String,
    /// It is one of several exercises.
    is_exercise: bool,
    /// It is called a question, which can go on with what the one before it found.
    is_question: bool,
}

/// In the order of the note.
#[derive(Debug, Default)]
pub struct Parts(Vec<Part>);

impl std::ops::Deref for Parts {
    type Target = [Part];

    fn deref(&self) -> &[Part] {
        &self.0
    }
}

impl Parts {
    pub fn new(text: &str) -> Self {
        let mut parts: Vec<Part> = Vec::new();
        let mut exercise_level = None;
        for line in lines(text) {
            let Line::Text { start, written, .. } = line else {
                continue;
            };
            let hashes = heading_hashes(written);
            let title = match hashes {
                Some(hashes) => written[hashes..].trim(),
                None => callout_title(written).unwrap_or(written),
            };
            let is_exercise = begins_exercise(title);
            let is_question = is_exercise
                && title
                    .trim_start_matches(['*', '_', ' '])
                    .to_lowercase()
                    .starts_with("question");
            if hashes.is_none() && !is_exercise {
                continue;
            }
            // Exercises that are no headings are all on one level, half a step
            // under the heading before the first of them.
            let level = match hashes {
                Some(hashes) => hashes * 2,
                None => *exercise_level
                    .get_or_insert_with(|| parts.last().map_or(1, |part| part.level + 1)),
            };
            let title = if hashes.is_some() { title } else { "" };
            parts.push(Part {
                start,
                level,
                title: plain(title.trim_end_matches('#').trim_end()),
                is_exercise,
                is_question,
            });
        }
        Self(parts)
    }

    /// The parts a place is in, the outermost first.
    pub fn path(&self, at: usize) -> Vec<usize> {
        let mut path: Vec<usize> = Vec::new();
        let before = self.iter().take_while(|part| part.start <= at);
        for (index, part) in before.enumerate() {
            while path
                .last()
                .is_some_and(|last| self[*last].level >= part.level)
            {
                path.pop();
            }
            path.push(index);
        }
        path
    }

    /// Whether two places are in the same exercise, or in none of several.
    pub fn is_same_exercise(&self, one: usize, other: usize) -> bool {
        let exercise = |at| {
            self.path(at)
                .into_iter()
                .rev()
                .find(|part| self[*part].is_exercise)
        };
        exercise(one) == exercise(other)
    }

    /// The same, but several questions are all about one problem.
    pub fn is_same_problem(&self, one: usize, other: usize) -> bool {
        let problem = |at| {
            self.path(at)
                .into_iter()
                .rev()
                .find(|part| self[*part].is_exercise && !self[*part].is_question)
        };
        problem(one) == problem(other)
    }

    /// Whether what is said at one place is said for the other: it is in the same
    /// part of the note, in one around it, or where the problem is stated.
    pub fn is_about(&self, said: usize, at: usize) -> bool {
        self.nearness(said, at).is_some()
    }

    /// The same, and how near it is: more for what is said in a smaller part.
    pub fn nearness(&self, said: usize, at: usize) -> Option<usize> {
        let (said, at) = (self.path(said), self.path(at));
        let is_about = at.starts_with(&said) || {
            let between = said.last().copied().unwrap_or(0)..at.last().map_or(0, |last| last + 1);
            said.split_last().is_some_and(|(last, around)| {
                at.starts_with(around)
                    && states_problem(&self[*last].title)
                    && self
                        .get(between)
                        .is_some_and(|parts| !parts.iter().any(|part| part.is_exercise))
            })
        };
        is_about.then_some(said.len())
    }
}

/// How many hashes a heading begins with.
pub fn heading_hashes(written: &str) -> Option<usize> {
    let hashes = written.len() - written.trim_start_matches('#').len();
    ((1..=6).contains(&hashes) && written[hashes..].starts_with([' ', '\t'])).then_some(hashes)
}

/// Headings whose text is meant for all that comes with them. With a number it is
/// one of several.
pub fn states_problem(title: &str) -> bool {
    const TITLES: &[&str] = &[
        "question",
        "problem",
        "the problem",
        "problem statement",
        "statement",
        "given",
        "data",
        "notation",
        "notations",
        "symbols",
        "assumptions",
        "énoncé",
        "enoncé",
        "problème",
        "données",
        "symboles",
        "hypothèses",
    ];
    let title = title
        .trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | ')' | ' '))
        .trim_end_matches([':', '.', ' '])
        .to_lowercase();
    TITLES.contains(&title.as_str())
}

/// Whether a line begins one of several exercises, also where it is no heading.
fn begins_exercise(line: &str) -> bool {
    const WORDS: &[&str] = &[
        "exercise",
        "exercice",
        "problem",
        "problème",
        "question",
        "example",
        "exemple",
        "case",
        "cas",
    ];
    let line = line.trim_start_matches(['*', '_', ' ']).to_lowercase();
    WORDS.iter().any(|word| {
        line.strip_prefix(word)
            .is_some_and(|rest| rest.trim_start().starts_with(|c: char| c.is_ascii_digit()))
    })
}

/// Takes the marks of quotes and callouts off a line, and says how long they are.
pub fn quote_length(line: &str) -> usize {
    let rest = line.trim_start_matches([' ', '\t', '>']);
    if line[..line.len() - rest.len()].contains('>') {
        line.len() - rest.len()
    } else {
        0
    }
}

pub fn callout_title(line: &str) -> Option<&str> {
    let (_, title) = line.strip_prefix("[!")?.split_once(']')?;
    Some(title.trim_start_matches(['+', '-']).trim())
}

/// A title as it is read: emphasis goes, formulas stay in their dollars.
pub fn plain(title: &str) -> String {
    title
        .split('$')
        .enumerate()
        .map(|(index, piece)| match index % 2 {
            0 => piece.replace(['*', '_', '`'], ""),
            _ => format!("${piece}$"),
        })
        .collect()
}
