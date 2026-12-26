//! Where a sentence of the note gives a sign its value, as `$a = 1/\sqrt{2}$` does. That is no name,
//! but whoever asks what the sign is has the answer there.

use std::ops::Range;

use crate::signs;

/// Before or after a formula, these say where something holds and not what a sign is.
const PLACES: &[&str] = &[
    "at", "for", "when", "if", "until", "from", "to", "near", "en", "à", "pour", "si", "quand",
    "lorsque",
];

/// Units that stand behind the dollars and belong to the number in them.
const UNITS: &[&str] = &[
    "m", "mm", "cm", "km", "µm", "m²", "mm²", "cm²", "m³", "m/s", "m/s²", "N", "kN", "MN", "N/m",
    "kN/m", "N/mm", "Nm", "kNm", "Pa", "kPa", "MPa", "GPa", "bar", "kg", "g", "kg/m³", "s", "ms",
    "min", "h", "Hz", "rad", "rad/s", "°", "°C", "K", "W", "kW", "J", "kJ", "V", "A", "%",
];

/// `a` and `1/\sqrt{2}`, as they are written.
#[derive(Debug, PartialEq)]
pub(crate) struct Given<'a> {
    pub key: String,
    pub value: &'a str,
}

/// The values that a formula in the text gives, each to one sign alone.
pub(crate) fn given(formula: &str) -> Vec<Given<'_>> {
    let mut found = Vec::new();
    let mut rest = Some(formula);
    while let Some(formula) = rest {
        let ends = |rest: &str| {
            rest.strip_prefix(',')
                .is_some_and(|rest| rest.starts_with([' ', '\\']))
        };
        let (part, next) =
            cut_at(formula, ends).map_or((formula, None), |(part, next)| (part, Some(next)));
        rest = next;
        let Some((left, value)) = cut_at(part, |rest| rest.starts_with('=')) else {
            continue;
        };
        let (key, value) = (signs::key(left), value.trim());
        let has_sign = |part: &str| {
            let signs = signs::signs(part, &[]);
            signs.iter().any(|sign| sign.key == key)
        };
        if !value.is_empty() && has_sign(left) && !has_sign(value) {
            found.push(Given { key, value });
        }
    }
    found
}

/// The unit that a number has behind its formula.
pub(crate) fn unit(value: &str, after: &str) -> Option<Range<usize>> {
    let is_number = |character: char| character.is_ascii_digit() || " .,-{}".contains(character);
    if !value.chars().all(is_number) {
        return None;
    }
    let from = after.len() - after.trim_start().len();
    let word = after[from..].split(' ').next()?;
    let word = word.trim_end_matches([',', ';', '.', ':', ')']);
    UNITS.contains(&word).then(|| from..from + word.len())
}

/// Whether the words around a formula make it a place: "at `$x = 3$`".
pub(crate) fn is_a_place(before: &str, after: &str) -> bool {
    let is_place = |word: Option<&str>| {
        let word = word.unwrap_or_default().trim_matches(['(', ',']);
        PLACES.contains(&word.to_lowercase().as_str())
    };
    is_place(before.split_whitespace().next_back())
        || after.starts_with(' ') && is_place(after.split_whitespace().next())
}

/// Whether nothing but these stand between a formula and the one before it: what is said of that
/// one counts for this one too.
pub(crate) fn goes_on(between: &str) -> bool {
    matches!(
        between.trim(),
        "" | "," | "and" | ", and" | "or" | "et" | "ou"
    )
}

/// Whether the note counts along this sign, takes its changes or a function of it. Then it has no
/// value of its own, and what it is set to is a place.
pub(crate) fn is_counted_along(key: &str, others: &str) -> bool {
    let changes = [format!("d{key}"), format!("({key})")];
    let partial = r"\partial";
    let changed = if key.starts_with('\\') {
        format!("{partial}{key}")
    } else {
        format!("{partial} {key}")
    };
    others != key
        && (changes.iter().any(|change| others.contains(change)) || others.contains(&changed))
}

/// What stands before and after the first character at which `is_cut`, but in no brackets.
fn cut_at(formula: &str, is_cut: impl Fn(&str) -> bool) -> Option<(&str, &str)> {
    let mut depth = 0i32;
    formula.char_indices().find_map(|(at, character)| {
        match character {
            '{' | '(' | '[' => depth += 1,
            '}' | ')' | ']' => depth -= 1,
            _ if depth == 0 && is_cut(&formula[at..]) => {
                return Some((&formula[..at], &formula[at + character.len_utf8()..]));
            }
            _ => {}
        }
        None
    })
}
