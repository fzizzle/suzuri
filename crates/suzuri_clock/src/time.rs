//! The length of an exam as it is written, the time that is left as it is said, and the clock
//! both are measured by.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{Local, TimeZone as _};
use gpui::{App, Global};

use crate::questions::fold;

const LENGTHS: std::ops::RangeInclusive<u32> = 5..=300;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Length {
    Minutes(u32),
    /// Shorter or longer than an exam takes here.
    TooShortOrLong,
    /// Nothing that is a length, or one that is still being written.
    Unclear,
}

// --- Reading a length ---

#[derive(Clone, Copy, Debug, PartialEq)]
enum Token {
    /// `1:30`, or nothing when its minutes are not yet written or there are sixty.
    Clock(Option<f32>),
    Number {
        value: f32,
        is_whole: bool,
        /// Of one digit, so that more can follow.
        is_short: bool,
        is_word: bool,
    },
    /// Whether the word alone is an hour, as `hour` is and `h` is not.
    Hour(bool),
    Minute,
    /// A part of an hour, in minutes.
    Part(f32),
    And,
    Less,
    /// `a` and `an` stand for one.
    Article(bool),
    Comma,
    Slash,
    Other,
}

/// `one hour`, `45 min`, `1h30`, `1:30`, `an hour and a half` or `une heure moins le quart`. A
/// number alone is minutes.
pub(crate) fn read_length(text: &str) -> Length {
    match tokens(text).and_then(|tokens| minutes(&tokens)) {
        Some(minutes) if minutes < 0.5 => Length::Unclear,
        Some(minutes) if LENGTHS.contains(&(minutes.round() as u32)) => {
            Length::Minutes(minutes.round() as u32)
        }
        Some(_) => Length::TooShortOrLong,
        None => Length::Unclear,
    }
}

/// `None` for less than nothing, for `30-45`, and for a part of an hour that nobody means.
fn tokens(text: &str) -> Option<Vec<Token>> {
    let text = text
        .replace('½', " 1/2 ")
        .replace('¼', " 1/4 ")
        .replace('¾', " 3/4 ")
        .replace(['−', '–', '—'], "-")
        .replace(['’', '′'], "'");
    let characters: Vec<char> = fold(&text).chars().collect();
    let at = |index: usize| characters.get(index).copied().unwrap_or(' ');
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < characters.len() {
        let start = index;
        let character = at(index);
        if character.is_ascii_digit() {
            while at(index).is_ascii_digit() {
                index += 1;
            }
            let is_whole = !(matches!(at(index), '.' | ',') && at(index + 1).is_ascii_digit());
            if !is_whole {
                index += 1;
                while at(index).is_ascii_digit() {
                    index += 1;
                }
            }
            let number: String = characters.get(start..index)?.iter().collect();
            let value = number.replace(',', ".").parse().ok()?;
            if at(index) == ':' {
                let minutes: String = characters
                    .iter()
                    .skip(index + 1)
                    .take_while(|next| next.is_ascii_digit())
                    .collect();
                index += 1 + minutes.len();
                let past_the_hour = minutes.parse::<f32>().ok().filter(|it| *it < 60.);
                tokens.push(Token::Clock(
                    past_the_hour
                        .filter(|_| minutes.len() == 2)
                        .map(|minutes| value * 60. + minutes),
                ));
                continue;
            }
            tokens.push(Token::Number {
                value,
                is_whole,
                is_short: number.len() == 1,
                is_word: false,
            });
            if at(index) == '\'' && !at(index + 1).is_ascii_alphabetic() {
                tokens.push(Token::Minute);
                index += 1;
            }
        } else if character.is_ascii_alphabetic() {
            while at(index).is_ascii_alphabetic() {
                index += 1;
            }
            let word: String = characters.get(start..index)?.iter().collect();
            push_word(&mut tokens, &word)?;
        } else {
            index += 1;
            match character {
                '-' => {
                    let before = characters.get(..start)?.iter().rfind(|it| **it != ' ');
                    let after = characters.get(index..)?.iter().find(|it| **it != ' ');
                    let is_digit =
                        |it: Option<&char>| it.is_some_and(|character| character.is_ascii_digit());
                    let is_sign = start == 0 || !at(start - 1).is_ascii_alphanumeric();
                    if is_digit(after) && (is_digit(before) || (is_sign && at(index) != ' ')) {
                        return None;
                    }
                }
                ',' if !tokens.is_empty() => tokens.push(Token::Comma),
                '&' | '+' => tokens.push(Token::And),
                '/' => tokens.push(Token::Slash),
                _ => {}
            }
        }
    }
    Some(with_fractions(tokens))
}

fn push_word(tokens: &mut Vec<Token>, word: &str) -> Option<()> {
    let token = match word {
        "h" | "ho" | "hou" | "hours" | "hr" | "hrs" | "he" | "heu" | "heur" | "heures" => {
            Token::Hour(false)
        }
        "hour" | "heure" => Token::Hour(true),
        "m" | "mn" | "mi" | "min" | "mins" | "minu" | "minut" | "minute" | "minutes" => {
            Token::Minute
        }
        "half" | "halves" | "demi" | "demie" | "demis" | "demies" => Token::Part(30.),
        "quarter" | "quarters" | "quart" | "quarts" => Token::Part(15.),
        "third" | "thirds" | "tiers" => Token::Part(20.),
        "and" | "et" => Token::And,
        "less" | "minus" | "moins" => Token::Less,
        "a" | "an" => Token::Article(true),
        "the" | "of" | "d" | "de" | "du" | "la" | "le" | "l" => Token::Article(false),
        _ => match number_named(word) {
            Some(value) => {
                push_number_word(tokens, value);
                return Some(());
            }
            // A fifth or a tenth of an hour.
            None if ["th", "ths", "ieme", "iemes"]
                .iter()
                .any(|end| word.ends_with(end)) =>
            {
                return None;
            }
            None => Token::Other,
        },
    };
    tokens.push(token);
    Some(())
}

/// The words of one number follow each other: `forty five`, `quatre vingt dix`, `vingt et un`.
fn push_number_word(tokens: &mut Vec<Token>, value: f32) {
    let has_and = tokens.last() == Some(&Token::And);
    let place = tokens.len().checked_sub(if has_and { 2 } else { 1 });
    if let Some(Token::Number {
        value: before,
        is_word: true,
        ..
    }) = place.and_then(|place| tokens.get_mut(place))
    {
        let (tens, ones) = (*before % 100., *before % 10.);
        let joined = if value == 100. {
            (0. < *before && *before < 10.).then_some(*before * 100.)
        } else if tens == 4. && value == 20. {
            Some(*before + 76.)
        } else if tens == 0. && *before >= 100. && value > 0. {
            Some(*before + value)
        } else if tens == 10. {
            (6. < value && value < 10.).then_some(*before + value)
        } else if tens >= 20. && ones == 0. && value > 0. {
            let is_counted_on = (tens == 60. || tens == 80.) && value < 20.;
            (value < 10. || is_counted_on).then_some(*before + value)
        } else {
            None
        };
        let is_one_number = !has_and || *before >= 100. || value == 1. || value == 11.;
        if let Some(joined) = joined.filter(|_| is_one_number) {
            *before = joined;
            if has_and {
                tokens.pop();
            }
            return;
        }
    }
    tokens.push(Token::Number {
        value,
        is_whole: true,
        is_short: false,
        is_word: true,
    });
}

fn number_named(word: &str) -> Option<f32> {
    #[rustfmt::skip]
    const NUMBERS: &[(&str, u8)] = &[
        ("zero", 0), ("one", 1), ("two", 2), ("three", 3), ("four", 4), ("five", 5), ("six", 6),
        ("seven", 7), ("eight", 8), ("nine", 9), ("ten", 10), ("eleven", 11), ("twelve", 12),
        ("thirteen", 13), ("fourteen", 14), ("fifteen", 15), ("sixteen", 16), ("seventeen", 17),
        ("eighteen", 18), ("nineteen", 19), ("twenty", 20), ("thirty", 30), ("forty", 40),
        ("fifty", 50), ("sixty", 60), ("seventy", 70), ("eighty", 80), ("ninety", 90),
        ("hundred", 100), ("un", 1), ("une", 1), ("deux", 2), ("trois", 3), ("quatre", 4),
        ("cinq", 5), ("sept", 7), ("huit", 8), ("neuf", 9), ("dix", 10), ("onze", 11),
        ("douze", 12), ("treize", 13), ("quatorze", 14), ("quinze", 15), ("seize", 16),
        ("vingt", 20), ("vingts", 20), ("trente", 30), ("quarante", 40), ("cinquante", 50),
        ("soixante", 60), ("septante", 70), ("huitante", 80), ("octante", 80), ("nonante", 90),
        ("cent", 100), ("cents", 100),
    ];
    let (_, value) = NUMBERS.iter().find(|(name, _)| *name == word)?;
    Some(f32::from(*value))
}

/// Makes one token of `1/2`, and of `1 1/3`.
fn with_fractions(tokens: Vec<Token>) -> Vec<Token> {
    let mut read: Vec<Token> = Vec::new();
    let mut rest = tokens.as_slice();
    while let Some((token, after)) = rest.split_first() {
        rest = after;
        if let (
            Token::Number { value: share, .. },
            [Token::Slash, Token::Number { value: of, .. }, after @ ..],
        ) = (*token, after)
        {
            rest = after;
            let part = if *of > 0. { share / of } else { 0. };
            let is_part_of_hour = [0.25, 0.5, 0.75].contains(&part) && *of <= 4.;
            let whole = match read.last() {
                Some(Token::Number { value, .. }) => Some(*value),
                _ => None,
            };
            match whole {
                Some(_) if is_part_of_hour => read.extend([Token::And, Token::Part(part * 60.)]),
                Some(whole) => {
                    read.pop();
                    read.push(fraction(whole + part));
                }
                None if is_part_of_hour => read.push(Token::Part(part * 60.)),
                None => read.push(fraction(part)),
            }
            continue;
        }
        read.push(*token);
    }
    read
}

fn fraction(value: f32) -> Token {
    Token::Number {
        value,
        is_whole: false,
        is_short: false,
        is_word: false,
    }
}

fn minutes(tokens: &[Token]) -> Option<f32> {
    for (index, token) in tokens.iter().enumerate() {
        let after = tokens.get(index + 1..).unwrap_or_default();
        match token {
            Token::Clock(minutes) => return *minutes,
            Token::Part(minutes) => return Some(*minutes),
            Token::Number { value, .. } => match after {
                [Token::Hour(_), rest @ ..] => return past_the_hour(value * 60., rest),
                [Token::Minute, ..] => return Some(*value),
                [Token::Part(part), ..] => return Some(value * part),
                [Token::And, rest @ ..] if part_of_hour(rest).is_some() => {
                    return part_of_hour(rest).map(|part| value * 60. + part);
                }
                _ => {}
            },
            Token::Hour(is_whole_word) => {
                let is_counted = index
                    .checked_sub(1)
                    .is_some_and(|before| tokens.get(before) == Some(&Token::Article(true)));
                if *is_whole_word || is_counted {
                    return past_the_hour(60., after);
                }
            }
            _ => {}
        }
    }
    let mut numbers = tokens
        .iter()
        .filter(|token| matches!(token, Token::Number { .. }));
    match (numbers.next(), numbers.next(), tokens.last()) {
        (
            Some(only),
            None,
            Some(
                last @ Token::Number {
                    value,
                    is_whole: true,
                    is_short,
                    is_word,
                },
            ),
        ) if only == last => {
            let goes_on = (*is_short || *is_word) && *value < 5.;
            (!goes_on).then_some(*value)
        }
        _ => None,
    }
}

/// `half`, `a quarter` or `three quarters`.
fn part_of_hour(tokens: &[Token]) -> Option<f32> {
    match after_articles(tokens) {
        [Token::Part(part), ..] => Some(*part),
        [Token::Number { value, .. }, Token::Part(part), ..] => Some(value * part),
        _ => None,
    }
}

fn after_articles(tokens: &[Token]) -> &[Token] {
    let first = tokens
        .iter()
        .position(|token| !matches!(token, Token::Article(_)));
    tokens
        .get(first.unwrap_or(tokens.len())..)
        .unwrap_or_default()
}

/// What follows the hours: `30`, `and a half`, `less ten`.
fn past_the_hour(hours: f32, tokens: &[Token]) -> Option<f32> {
    let has_comma = tokens.first() == Some(&Token::Comma);
    let first = tokens
        .iter()
        .position(|token| !matches!(token, Token::Comma | Token::And));
    let mut rest = tokens
        .get(first.unwrap_or(tokens.len())..)
        .unwrap_or_default();
    let mut sign = 1.;
    if let [Token::Less, after @ ..] = rest {
        rest = after;
        sign = -1.;
    }
    if let Some(part) = part_of_hour(rest) {
        return Some(hours + sign * part);
    }
    match after_articles(rest) {
        [
            Token::Number {
                value,
                is_whole: true,
                ..
            },
            after @ ..,
        ] => {
            let is_in_minutes = after.first() == Some(&Token::Minute);
            if has_comma && !after.is_empty() && !is_in_minutes {
                return Some(hours);
            }
            (is_in_minutes || *value < 60.).then_some(hours + sign * value)
        }
        _ => Some(hours),
    }
}

// --- Saying what is left ---

const ONES: [&str; 20] = [
    "no",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];
const TENS: [&str; 6] = ["", "ten", "twenty", "thirty", "forty", "fifty"];

fn in_words(minutes: u32) -> String {
    let word = |number: u32| -> String {
        let name = |names: &[&str], number: u32| {
            names
                .get(number as usize)
                .copied()
                .unwrap_or_default()
                .to_string()
        };
        match number {
            0..=19 => name(&ONES, number),
            _ if number.is_multiple_of(10) => name(&TENS, number / 10),
            _ => format!("{}-{}", name(&TENS, number / 10), name(&ONES, number % 10)),
        }
    };
    let past_the_hour = match minutes % 60 {
        1 => "one minute".to_string(),
        past => format!("{} minutes", word(past)),
    };
    let hours = match minutes / 60 {
        0 => return past_the_hour,
        1 => "an hour".to_string(),
        hours => format!("{} hours", word(hours)),
    };
    match minutes % 60 {
        0 => hours,
        15 => format!("{hours} and a quarter"),
        30 => format!("{hours} and a half"),
        _ => format!("{hours} and {past_the_hour}"),
    }
}

fn is_or_are(minutes: u32) -> &'static str {
    if [1, 60, 75, 90].contains(&minutes) {
        "is"
    } else {
        "are"
    }
}

/// Whole minutes up to twelve, and every five above, but never more than there were.
pub(crate) fn left_in_words(left: Duration, length: Duration) -> String {
    let minutes = left.as_secs_f32() / 60.;
    if left.is_zero() {
        return "no time is left".to_string();
    }
    if minutes < 1. {
        return "less than a minute is left".to_string();
    }
    let said = if minutes < 12.5 {
        minutes.round() as u32
    } else {
        ((minutes / 5.).round() as u32 * 5).min((length.as_secs() / 60) as u32)
    };
    let about = if said > 12 { "about " } else { "" };
    format!("{about}{} {} left", in_words(said), is_or_are(said))
}

/// What the line says when Enter would begin an exam of so many minutes.
pub(crate) fn next_in_words(minutes: u32) -> String {
    let next = match minutes {
        30 => "half hour is".to_string(),
        _ => {
            let words = in_words(minutes);
            let words = words.strip_prefix("an ").unwrap_or(&words);
            format!("{words} {}", is_or_are(minutes))
        }
    };
    format!("The next {next} an exam.")
}

/// Ten minutes for a question, to the quarter of an hour.
pub(crate) fn proposed_length(questions: usize) -> &'static str {
    match questions {
        0..=2 => "half an hour",
        3..=5 => "45 minutes",
        6 | 7 => "one hour",
        8..=10 => "an hour and a half",
        _ => "two hours",
    }
}

// --- The clock ---

/// In tests, the time of day, moved by hand.
pub struct SetClock(pub SystemTime);

impl Global for SetClock {}

/// The time of day, since a clock that counts from the start of the computer can stop while it
/// sleeps.
pub(crate) fn now(cx: &App) -> SystemTime {
    cx.try_global::<SetClock>()
        .map_or_else(SystemTime::now, |clock| clock.0)
}

pub(crate) fn seconds(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

/// The first second of the day after `time`, where the computer is.
pub(crate) fn next_day(time: i64) -> i64 {
    Local
        .timestamp_opt(time, 0)
        .earliest()
        .and_then(|time| time.date_naive().succ_opt()?.and_hms_opt(0, 0, 0))
        // On some days clocks are put forward at midnight.
        .and_then(|midnight| Local.from_local_datetime(&midnight).earliest())
        .map_or(time + 24 * 60 * 60, |midnight| midnight.timestamp())
}
