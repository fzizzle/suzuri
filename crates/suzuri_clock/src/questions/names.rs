//! Recognizes question and answer names, numbers, point values, and folded text.

use markdown_live_preview::question_text::part_name;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Naming {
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
pub(super) struct AnswerName {
    pub(super) naming: Naming,
    /// `4a` is `4` and `a`.
    pub(super) path: Vec<String>,
}

impl AnswerName {
    pub(super) fn read(title: &str) -> Option<Self> {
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

    pub(super) fn says_question(&self) -> bool {
        matches!(self.naming, Naming::Question | Naming::Exercise)
    }

    /// Whether this names the question with that name, or a part of it. `whole` is the name of
    /// the question that it can be a part of.
    pub(super) fn is_of(&self, name: &str, whole: Option<&AnswerName>) -> bool {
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
pub(super) fn name_path(word: &str) -> Option<Vec<String>> {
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

/// The level of a heading that has a number or a letter of its own.
pub(super) fn numbered_level(heading: Option<(usize, &str)>) -> usize {
    heading
        .filter(|(_, title)| part_name(title).is_some())
        .map_or(0, |(level, _)| level)
}

pub(super) fn question_number(title: &str) -> Option<String> {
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

pub(super) fn first_number(title: &str) -> Option<String> {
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
