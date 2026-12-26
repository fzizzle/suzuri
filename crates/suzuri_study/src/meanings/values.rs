//! Where a sentence of the note gives a sign its value, as `$a = 1/\sqrt{2}$` does. That is no name,
//! but whoever asks what the sign is has the answer there.

use std::ops::Range;

use super::signs;

/// Before or after a formula, these say where something holds and not what a sign is.
const PLACES: &[&str] = &[
    "at", "on", "sur", "for", "when", "if", "until", "from", "to", "near", "en", "à", "pour", "si",
    "quand", "lorsque",
];

/// Units that stand behind the dollars and belong to the number in them.
const UNITS: &[&str] = &[
    "m", "mm", "cm", "km", "µm", "m²", "mm²", "cm²", "m³", "m/s", "m/s²", "N", "kN", "MN", "N/m",
    "kN/m", "N/mm", "Nm", "kNm", "Pa", "kPa", "MPa", "GPa", "bar", "kg", "g", "kg/m³", "s", "ms",
    "min", "h", "Hz", "rad", "rad/s", "°", "°C", "K", "W", "kW", "J", "kJ", "V", "A", "%",
];

/// `a` and `1/\sqrt{2}`, as they are written.
#[derive(Debug, PartialEq)]
pub(super) struct Given<'a> {
    pub key: String,
    pub value: &'a str,
}

/// The values that a formula in the text gives, each to one sign alone.
pub(super) fn given(formula: &str) -> Vec<Given<'_>> {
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

/// The values that a formula on its own lines gives, and where each begins in it.
pub(super) fn drawn(formula: &str) -> Vec<(usize, Given<'_>)> {
    let begins = |before: &str| {
        // Only space may stand between it and what parts it from the formula before.
        let mut before = before.trim_end();
        while !before.ends_with(r"\\")
            && let Some(rest) = [r"\", r"\,", r"\;", r"\:"]
                .iter()
                .find_map(|space| before.strip_suffix(space))
        {
            before = rest.trim_end();
        }
        let is_in_last = |start: &str, end: char| {
            before.rfind(start).is_some_and(|start| {
                before[start..].find(end) == Some(before.len() - start - end.len_utf8())
            })
        };
        before.is_empty()
            || [",", ";", "&", "=", r"\\", r"\quad", r"\qquad"]
                .iter()
                .any(|end| before.ends_with(end))
            || is_in_last(r"\begin{", '}')
            || is_in_last(r"\\[", ']')
    };
    let signs = signs::signs(formula, &[]).into_iter();
    let given = signs.filter_map(|sign| {
        let after = formula[sign.range.end..].trim_start_matches(['&', ' ', '\n']);
        let value = side(after.strip_prefix('=')?);
        let value = value.trim_matches(['&', ' ', '\n']);
        let holds_itself = signs::signs(value, &[])
            .iter()
            .any(|other| other.key == sign.key);
        // "`0 \text{ at } x = L`" holds at one place only.
        let is_place = value.split(r"\text{").skip(1).any(|words| {
            let word = words.split_whitespace().next().unwrap_or("");
            PLACES.contains(&word.trim_end_matches('}').to_lowercase().as_str())
        });
        let is_value = !value.is_empty() && !holds_itself && !is_place;
        (is_value && begins(&formula[..sign.range.start])).then_some((
            sign.range.start,
            Given {
                key: sign.key,
                value,
            },
        ))
    });
    given.collect()
}

/// The start of a formula up to where another one begins, with all that is equal in it.
fn side(formula: &str) -> &str {
    const ENDS: &[&str] = &[
        r"\\",
        r"\quad",
        r"\qquad",
        r"\end",
        r"\Rightarrow",
        r"\implies",
        "&&",
        "; ",
        ", ",
        ",\\",
        ",&",
    ];
    let end = place_outside(formula, |rest| ENDS.iter().any(|end| rest.starts_with(end)));
    &formula[..end.unwrap_or(formula.len())]
}

/// Whether two values can be the same one: a side of the one is a side of the other.
pub(super) fn is_same(one: &str, other: &str) -> bool {
    let others = other.split('=').map(signs::key).collect::<Vec<_>>();
    one.split('=')
        .any(|side| others.contains(&signs::key(side)))
}

/// A TeX space separates a number from a possible unit. Without it
/// the same letters are often factors in a product.
pub(super) fn units_in(source: &str) -> impl Iterator<Item = usize> + '_ {
    source
        .match_indices(['\\', '~'])
        .filter_map(|(start, _)| {
            if !source[..start]
                .trim_end()
                .ends_with(|c: char| c.is_ascii_digit())
            {
                return None;
            }
            let rest = [r"\,", r"\;", r"\:", r"\ ", "~"]
                .iter()
                .find_map(|space| source[start..].strip_prefix(space))?
                .trim_start();
            let unit = UNITS.iter().find(|unit| {
                rest.strip_prefix(**unit).is_some_and(|after| {
                    !after.starts_with(|c: char| c.is_alphabetic() || matches!(c, '_' | '\''))
                })
            })?;
            let at = source.len() - rest.len();
            Some(at..at + unit.len())
        })
        .flatten()
}

/// The unit that a number has behind its formula.
pub(super) fn unit(value: &str, after: &str) -> Option<Range<usize>> {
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
pub(super) fn is_a_place(before: &str, after: &str) -> bool {
    let is_place = |word: Option<&str>| {
        let word = word.unwrap_or_default().trim_matches(['(', ',']);
        PLACES.contains(&word.to_lowercase().as_str())
    };
    is_place(before.split_whitespace().next_back())
        || after.starts_with(' ') && is_place(after.split_whitespace().next())
}

/// Whether nothing but these stand between a formula and the one before it: what is said of that
/// one counts for this one too.
pub(super) fn goes_on(between: &str) -> bool {
    matches!(
        between.trim(),
        "" | "," | "and" | ", and" | "or" | "et" | "ou"
    )
}

/// Whether the note counts along this sign, takes its changes or a function of it. Then it has no
/// value of its own, and what it is set to is a place.
pub(super) fn is_counted_along(key: &str, others: &str) -> bool {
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
    let at = place_outside(formula, is_cut)?;
    let next = formula[at..].chars().next()?;
    matches!(next, ',' | '=').then_some((&formula[..at], &formula[at + next.len_utf8()..]))
}

/// The first place in no brackets at which `is_wanted`, or the bracket that closes one from before.
fn place_outside(formula: &str, is_wanted: impl Fn(&str) -> bool) -> Option<usize> {
    const OPEN: &[&str] = &["{", "(", "[", r"\{", r"\langle", r"\lbrace"];
    const CLOSE: &[&str] = &["}", ")", "]", r"\}", r"\rangle", r"\rbrace"];
    let mut depth = 0;
    let mut at = 0;
    while let Some(next) = formula[at..].chars().next() {
        let rest = &formula[at..];
        if depth == 0 && is_wanted(rest) {
            return Some(at);
        }
        let begins = |brackets: &[&str]| brackets.iter().any(|it| rest.starts_with(it));
        if begins(OPEN) {
            depth += 1;
        } else if begins(CLOSE) {
            if depth == 0 {
                return Some(at);
            }
            depth -= 1;
        }
        at += next.len_utf8();
        // The comma of a thin space is none.
        if next == '\\' {
            at += formula[at..].chars().next().map_or(0, char::len_utf8);
        }
    }
    None
}
