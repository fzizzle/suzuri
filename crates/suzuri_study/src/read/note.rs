//! Where the formulas of a note are, and the text around each that may hold
//! the reason for its rows. Code, comments and the properties at the top are
//! passed over.

use std::ops::Range;

use markdown_live_preview::unclosed_dollars;

pub(super) struct Found {
    /// Between the dollars.
    pub start: usize,
    pub end: usize,
    /// Written in `$$`.
    pub display: bool,
    /// The text before the formula, back to the formula in `$$` or the heading
    /// or callout title before it.
    pub floor: usize,
    /// Where the text after it ends; `None` when nothing does.
    pub ceiling: Option<usize>,
}

/// The note without the list of names a draft ends with.
pub(super) fn without_list(note: &str) -> &str {
    let mut from = 0;
    while let Some(found) = note[from..].find("%% names") {
        let at = from + found;
        from = at + 1;
        let start = match note[..at].strip_suffix('\n') {
            Some(before) => before.strip_suffix('\r').unwrap_or(before).len(),
            None if at == 0 => 0,
            None => continue,
        };
        if is_list(&note[at + "%% names".len()..]) {
            return &note[..start];
        }
    }
    note
}

/// Whether this is the rest of a list, from after its first words to the end of
/// the note.
fn is_list(text: &str) -> bool {
    let text = text.trim_start_matches([' ', '\t']);
    let Some(mut rest) = text.strip_prefix('\r').unwrap_or(text).strip_prefix('\n') else {
        return false;
    };
    loop {
        if let Some(end) = rest.strip_prefix("%%") {
            return end.trim().is_empty();
        }
        match rest.split_once('\n') {
            Some((_, after)) => rest = after,
            None => return false,
        }
    }
}

/// Searches that have failed once, which would fail again from further on.
#[derive(Default)]
struct Spent {
    comment: bool,
    hidden: bool,
    display: bool,
}

/// The formulas of the note, and what of it is no text: the properties, blocks of code and the
/// formulas in `$$` with their dollars.
pub(super) fn formulas(note: &str) -> (Vec<Found>, Vec<Range<usize>>) {
    let mut found: Vec<Found> = Vec::new();
    let mut no_text = Vec::new();
    // The last formula in `$$`, and the last heading or callout title.
    let mut last: Option<usize> = None;
    let mut wall = 0;
    let mut spent = Spent::default();
    // Where the lines end that were searched for a `$$` that nobody closed, and where it is.
    let mut searched = 0;
    let mut unclosed = Vec::new();
    let mut at = properties_length(note).unwrap_or(0);
    if at > 0 {
        no_text.push(0..at);
    }
    while let Some(character) = note[at..].chars().next() {
        let rest = &note[at..];
        let line_start = at == 0 || note.as_bytes()[at - 1] == b'\n';
        if line_start {
            if let Some(length) = fence_length(rest) {
                no_text.push(at..at + length);
                at += length;
                continue;
            }
            if let Some(length) = heading_length(rest) {
                wall = at;
                if let Some(last) = last {
                    found[last].ceiling.get_or_insert(wall);
                }
                at += length;
                continue;
            }
        }
        let skip = match character {
            '`' if at == 0 || note.as_bytes()[at - 1] != b'`' => code_length(rest),
            '<' if !spent.comment && rest.starts_with("<!--") => {
                pair_length(rest, "<!--", "-->", &mut spent.comment)
            }
            '%' if !spent.hidden && rest.starts_with("%%") => {
                pair_length(rest, "%%", "%%", &mut spent.hidden)
            }
            '\\' => rest[1..].chars().next().map(|next| 1 + next.len_utf8()),
            _ => None,
        };
        if let Some(length) = skip {
            at += length;
            continue;
        }
        if at >= searched && rest.starts_with("$$") {
            let lines = lines_together(rest);
            unclosed = unclosed_dollars(lines)
                .into_iter()
                .map(|place| at + place)
                .collect();
            searched = at + lines.len();
        }
        if unclosed.binary_search(&at).is_ok() {
            at += 2;
            continue;
        }
        let formula = if character != '$' {
            None
        } else if let Some(length) = display_length(rest, &mut spent.display) {
            Some((true, 2, length))
        } else {
            line_length(rest).map(|length| (false, 1, length))
        };
        let Some((display, dollars, length)) = formula else {
            at += character.len_utf8();
            continue;
        };
        let (start, end) = (at + dollars, at + length - dollars);
        if display {
            no_text.push(at..at + length);
        }
        at += length;
        // An arrow `@V{f}VV` of a diagram is no name.
        if rest[..length].contains(r"\begin{CD}") {
            continue;
        }
        let floor = wall.max(last.map_or(0, |last| found[last].end));
        if display {
            if let Some(last) = last {
                found[last].ceiling.get_or_insert(start);
            }
            last = Some(found.len());
        }
        found.push(Found {
            start,
            end,
            display,
            floor,
            ceiling: None,
        });
    }
    (found, no_text)
}

/// How long the words that lead to a formula may be, in characters.
const LONGEST_LEAD: usize = 120;

/// The sentence that ends with a colon right before a formula in `$$`: "Divide by `$k$`:" tells why
/// what follows comes from the formula before. So there must be one, in the same part of the note.
pub(super) fn lead(note: &str, found: &[Found], formula: usize) -> Option<Range<usize>> {
    let formula = found.get(formula).filter(|formula| formula.display)?;
    // The floor is the end of the formula before, unless a heading comes between.
    let before = |other: &Found| other.display && other.end == formula.floor;
    if !found.iter().any(before) {
        return None;
    }
    let from = formula.floor + 2;
    let text = note.get(from..formula.start.checked_sub(2)?)?;
    let is_mark = |character: char| matches!(character, '*' | '_' | '>');
    let text =
        text.trim_end_matches(|character: char| character.is_whitespace() || is_mark(character));
    if !text.ends_with(':') {
        return None;
    }
    // Its paragraph, or its point of a list.
    let (mut start, mut at) = (0, 0);
    for line in text.split_inclusive('\n') {
        let written = after_quote(line);
        if written.trim().is_empty() {
            start = at + line.len();
        } else if ["- ", "* ", "+ "]
            .iter()
            .any(|mark| written.starts_with(mark))
        {
            start = at;
        }
        at += line.len();
    }
    // Its last sentence. After the point of a short form no capital follows.
    let paragraph = &text[start..];
    let mut is_formula = false;
    let mut sentence = 0;
    for (at, character) in paragraph.char_indices() {
        if character == '$' {
            is_formula = !is_formula;
        }
        if is_formula || !matches!(character, '.' | '!' | '?') {
            continue;
        }
        let rest = &paragraph[at + 1..];
        let after = rest.trim_start_matches([')', '*', '_', '"', '”', '»']);
        let next = after
            .trim_start_matches(|character: char| character.is_whitespace() || is_mark(character));
        let begins = next.starts_with(|next: char| next.is_uppercase() || next == '$');
        if after.starts_with(char::is_whitespace) && begins {
            sentence = paragraph.len() - next.len();
        }
    }
    let words = &paragraph[sentence..];
    let is_air = |character: char| {
        character.is_whitespace() || is_mark(character) || matches!(character, '-' | '+')
    };
    let mut words = words.trim_start_matches(is_air);
    // The number of a point in a list.
    let after = words.trim_start_matches(|character: char| character.is_ascii_digit());
    if after.len() < words.len()
        && let Some(after) = after.strip_prefix(['.', ')'])
        && after.starts_with(' ')
    {
        words = after.trim_start_matches(is_air);
    }
    let start = text.len() - words.len();
    // What the page shows in another way than it is written.
    let is_plain = !["[[", "](", "`", "%%", "<!--"]
        .iter()
        .any(|mark| words.contains(mark));
    let length = words
        .split_whitespace()
        .map(|word| word.chars().count() + 1)
        .sum::<usize>();
    let says = words.chars().any(char::is_alphabetic);
    (is_plain && says && length <= LONGEST_LEAD + 1).then(|| from + start..from + text.len())
}

/// The properties at the top of a note, between two lines of `---`.
fn properties_length(note: &str) -> Option<usize> {
    let rest = note.strip_prefix('\u{feff}').unwrap_or(note);
    let rest = rest.strip_prefix("---")?;
    let rest = rest.strip_prefix('\r').unwrap_or(rest).strip_prefix('\n')?;
    let body = note.len() - rest.len();
    note[body..]
        .match_indices("\n---")
        .find_map(|(found, line)| {
            let end = body + found + line.len();
            let after = note[end..].trim_start_matches([' ', '\t']);
            let after = after.strip_prefix('\r').unwrap_or(after);
            (after.is_empty() || after.starts_with('\n')).then(|| note.len() - after.len())
        })
}

/// The quote marks and spaces that may stand before the mark of a block.
fn after_quote(line: &str) -> &str {
    line.trim_start_matches([' ', '\t', '>'])
}

/// A block of code, from its fence to the one that closes it.
fn fence_length(rest: &str) -> Option<usize> {
    let mut line = after_quote(rest);
    if let Some(after) = line.strip_prefix(['-', '*', '+']) {
        line = after.strip_prefix(' ').unwrap_or(line);
    } else {
        let after = line.trim_start_matches(|character: char| character.is_ascii_digit());
        if after.len() < line.len()
            && let Some(after) = after
                .strip_prefix(['.', ')'])
                .and_then(|after| after.strip_prefix(' '))
        {
            line = after;
        }
    }
    let first = line.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let count = line.len() - line.trim_start_matches(first).len();
    if count < 3 {
        return None;
    }
    let fence = &line[..count];
    let mut at = rest.len() - line.len() + line.find('\n')? + 1;
    while at < rest.len() {
        let end = rest[at..].find('\n').map_or(rest.len(), |end| at + end);
        let closes = after_quote(&rest[at..end])
            .strip_prefix(fence)
            .is_some_and(|after| {
                let after = after
                    .trim_start_matches(['`', '~'])
                    .trim_start_matches([' ', '\t']);
                after.is_empty() || after == "\r"
            });
        if closes {
            return Some(end);
        }
        at = end + 1;
    }
    Some(rest.len())
}

/// The mark of a heading or of the title of a callout.
fn heading_length(rest: &str) -> Option<usize> {
    let line = after_quote(rest);
    let lead = rest.len() - line.len();
    let hashes = line.len() - line.trim_start_matches('#').len();
    if (1..=6).contains(&hashes) && line[hashes..].starts_with([' ', '\t']) {
        return Some(lead + hashes + 1);
    }
    let kind = line.strip_prefix("[!")?;
    let after = kind.trim_start_matches(|character: char| {
        character.is_alphanumeric() || matches!(character, '_' | '-')
    });
    (after.len() < kind.len() && after.starts_with(']')).then(|| rest.len() - after.len() + 1)
}

/// Inline code: it ends with as many backticks as it began with, in the same
/// paragraph.
fn code_length(rest: &str) -> Option<usize> {
    let ticks = rest.len() - rest.trim_start_matches('`').len();
    let mut at = ticks;
    while let Some(character) = rest[at..].chars().next() {
        if character == '`' {
            let run = rest.len() - at - rest[at..].trim_start_matches('`').len();
            if run == ticks && at > ticks {
                return Some(at + run);
            }
            at += run;
            continue;
        }
        if character == '\n' && ends_paragraph(&rest[at + 1..]) {
            return None;
        }
        at += character.len_utf8();
    }
    None
}

/// Whether the line that starts here is empty.
fn ends_paragraph(line: &str) -> bool {
    line.trim_start_matches([' ', '\t']).starts_with('\n')
}

fn pair_length(rest: &str, open: &str, close: &str, spent: &mut bool) -> Option<usize> {
    match rest[open.len()..].find(close) {
        Some(found) => Some(open.len() + found + close.len()),
        None => {
            *spent = true;
            None
        }
    }
}

/// The lines from here to an empty one or a block of code.
fn lines_together(rest: &str) -> &str {
    let mut end = 0;
    for line in rest.split_inclusive('\n') {
        let written = after_quote(line);
        if end > 0
            && (written.trim().is_empty()
                || ["```", "~~~"]
                    .iter()
                    .any(|fence| written.starts_with(fence)))
        {
            break;
        }
        end += line.len();
    }
    &rest[..end]
}

/// `$$…$$` with something in it and no empty line, as the page draws it.
fn display_length(rest: &str, spent: &mut bool) -> Option<usize> {
    if *spent || !rest.starts_with("$$") {
        return None;
    }
    let mut at = 2;
    while let Some(character) = rest[at..].chars().next() {
        if at > 2 && rest[at..].starts_with("$$") {
            return Some(at + 2);
        }
        if character == '\n' && after_quote(&rest[at + 1..]).starts_with(['\n', '\r']) {
            return None;
        }
        if character == '\\' {
            let Some(next) = rest[at + 1..].chars().next() else {
                break;
            };
            at += 1 + next.len_utf8();
        } else {
            at += character.len_utf8();
        }
    }
    *spent = true;
    None
}

/// `$…$`: no space inside the dollars, no digit after, no empty line between.
fn line_length(rest: &str) -> Option<usize> {
    let body = rest.strip_prefix('$')?;
    if body.starts_with(|character: char| character.is_whitespace() || character == '$') {
        return None;
    }
    let mut at = 1;
    let mut previous = '$';
    while let Some(character) = rest[at..].chars().next() {
        match character {
            '$' => {
                let after = &rest[at + 1..];
                let closes = at > 1
                    && !previous.is_whitespace()
                    && !after.starts_with(|next: char| next.is_ascii_digit());
                return closes.then_some(at + 1);
            }
            '\\' => {
                previous = rest[at + 1..].chars().next()?;
                at += 1 + previous.len_utf8();
                continue;
            }
            '\n' if ends_paragraph(&rest[at + 1..]) => return None,
            _ => {}
        }
        previous = character;
        at += character.len_utf8();
    }
    None
}
