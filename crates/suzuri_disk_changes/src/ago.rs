//! How long ago something was, in the words of a letter.

use chrono::{DateTime, Datelike as _, Local};

const NUMBERS: [&str; 21] = [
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
    "twenty",
];

/// A time that is still to come is that of a clock that is wrong.
pub(super) fn ago(when: DateTime<Local>, now: DateTime<Local>) -> String {
    let minutes = now.signed_duration_since(when).num_minutes();
    let hours = minutes / 60;
    let nights = now
        .date_naive()
        .signed_duration_since(when.date_naive())
        .num_days();
    match (minutes, nights) {
        (..1, _) => "just now".into(),
        (1, _) => "a minute ago".into(),
        (2..60, _) => format!("{} minutes ago", number(minutes)),
        (60..120, _) => "an hour ago".into(),
        (_, 0) => format!("{} hours ago", number(hours)),
        // The same evening, for whoever is still up.
        (_, 1) if hours < 6 => format!("{} hours ago", number(hours)),
        (_, 1) => "yesterday".into(),
        (_, 2..=6) => when.format("on %A").to_string(),
        _ if when.year() == now.year() => when.format("on %-d %B").to_string(),
        _ => when.format("on %-d %B %Y").to_string(),
    }
}

/// Above twenty it goes by fives.
fn number(number: i64) -> String {
    let word = |number: i64| NUMBERS.get(number as usize).copied().unwrap_or_default();
    match number {
        ..=20 => word(number).into(),
        _ => {
            let tens = ["twenty", "thirty", "forty", "fifty"];
            let tens = tens.get((number / 10 - 2) as usize).copied();
            let tens = tens.unwrap_or_default();
            if number % 10 < 5 {
                tens.into()
            } else {
                format!("{tens}-five")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use chrono::{TimeDelta, TimeZone as _};

    use super::*;

    #[test]
    fn as_somebody_would_say_it() {
        // A Wednesday.
        let now = Local.with_ymd_and_hms(2026, 3, 18, 14, 30, 0).unwrap();
        for (before, words) in [
            (TimeDelta::minutes(-10), "just now"),
            (TimeDelta::seconds(59), "just now"),
            (TimeDelta::minutes(1), "a minute ago"),
            (TimeDelta::minutes(7), "seven minutes ago"),
            (TimeDelta::minutes(20), "twenty minutes ago"),
            (TimeDelta::minutes(24), "twenty minutes ago"),
            (TimeDelta::minutes(59), "fifty-five minutes ago"),
            (TimeDelta::minutes(119), "an hour ago"),
            (TimeDelta::hours(3), "three hours ago"),
            (TimeDelta::hours(20), "yesterday"),
            (TimeDelta::days(2), "on Monday"),
            (TimeDelta::days(17), "on 1 March"),
            (TimeDelta::days(365), "on 18 March 2025"),
        ] {
            assert_eq!(ago(now - before, now), words);
        }
        let night = Local.with_ymd_and_hms(2026, 3, 18, 0, 30, 0).unwrap();
        assert_eq!(ago(night - TimeDelta::hours(2), night), "two hours ago");
    }
}
