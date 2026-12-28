//! Which `$$` or `\[` and `\]` belong together where a formula takes lines of its own.

use std::ops::Range;

/// A `$$`, `\[` or `\]` at the edge of a line.
pub(crate) struct DisplaySign {
    pub range: Range<usize>,
    kind: SignKind,
}

#[derive(Clone, Copy, PartialEq)]
enum SignKind {
    Dollars { opens: bool, closes: bool },
    OpenBracket,
    CloseBracket,
}

/// What a line has to say about formulas on lines of their own.
pub(crate) enum DisplayLine {
    Nothing,
    Sign(DisplaySign),
    /// It has a formula of its own, or dollars in the middle: no formula goes on across it.
    Wall,
}

pub(crate) fn display_line(line: &str, start: usize) -> DisplayLine {
    let body = line.trim();
    let sign = |at: usize, kind| {
        let at = start + line.len() - line.trim_start().len() + at;
        DisplayLine::Sign(DisplaySign {
            range: at..at + 2,
            kind,
        })
    };
    match body {
        r"\[" => return sign(0, SignKind::OpenBracket),
        r"\]" => return sign(0, SignKind::CloseBracket),
        _ => {}
    }
    let mut dollars = body.match_indices("$$");
    let Some((at, _)) = dollars.next() else {
        return DisplayLine::Nothing;
    };
    let after = &body[at + 2..];
    if dollars.next().is_some() || after.starts_with('$') {
        return DisplayLine::Wall;
    }
    let closes = after.is_empty() || after.starts_with(" {#");
    let before = &body[..at];
    // What stands in a quote is a text of its own.
    if before.starts_with('>') {
        return DisplayLine::Wall;
    }
    if before.is_empty() || (after.is_empty() && is_list_marks(before)) {
        let opens = !after.starts_with(" {#");
        let closes = closes && before.is_empty();
        return sign(at, SignKind::Dollars { opens, closes });
    }
    if closes && !before.ends_with('\\') {
        let opens = false;
        return sign(at, SignKind::Dollars { opens, closes });
    }
    if is_list_marks(before) {
        let opens = true;
        return sign(
            at,
            SignKind::Dollars {
                opens,
                closes: false,
            },
        );
    }
    DisplayLine::Wall
}

/// Whether the text is only the marks of list items, as in `- 1. `.
pub(crate) fn is_list_marks(text: &str) -> bool {
    let mut rest = text;
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            return text.ends_with([' ', '\t']);
        }
        let digits = rest.trim_start_matches(|character: char| character.is_ascii_digit());
        let after = if digits.len() < rest.len() {
            digits.strip_prefix(['.', ')'])
        } else {
            rest.strip_prefix(['-', '*', '+'])
        };
        match after {
            Some(after) if after.starts_with([' ', '\t']) => rest = after,
            _ => return false,
        }
    }
}

/// Pairs the signs of lines that follow each other. As few as possible stay alone. Of an uneven
/// number, as while a new formula is begun above others, the one stays alone that leaves the
/// fewest words of the text inside formulas.
pub(crate) fn pair_signs(text: &str, signs: &[DisplaySign]) -> Vec<(Range<usize>, Range<usize>)> {
    let pairs = |open: &DisplaySign, close: &DisplaySign| {
        matches!(
            (open.kind, close.kind),
            (
                SignKind::Dollars { opens: true, .. },
                SignKind::Dollars { closes: true, .. }
            ) | (SignKind::OpenBracket, SignKind::CloseBracket)
        )
    };
    // For the signs from each one on: how many stay alone, how many words are inside formulas,
    // and whether this one opens a formula.
    let mut best = vec![(0, 0, false); signs.len() + 2];
    for at in (0..signs.len()).rev() {
        let (alone, words, _) = best[at + 1];
        best[at] = (alone + 1, words, false);
        if let Some(close) = signs.get(at + 1)
            && pairs(&signs[at], close)
        {
            let inside = &text[signs[at].range.end..close.range.start];
            let (alone, words, _) = best[at + 2];
            let words = words + words_in(inside);
            if (alone, words) <= (best[at].0, best[at].1) {
                best[at] = (alone, words, true);
            }
        }
    }
    let mut found = Vec::new();
    let mut at = 0;
    while at < signs.len() {
        if best[at].2 {
            found.push((signs[at].range.clone(), signs[at + 1].range.clone()));
            at += 1;
        }
        at += 1;
    }
    found
}

/// How many words of a text there are where a formula should be. A command has a backslash, and
/// the words of `\text{}` are in braces.
fn words_in(formula: &str) -> usize {
    if formula.trim().is_empty() {
        return usize::from(u16::MAX);
    }
    let mut words = 0;
    let mut depth = 0usize;
    let mut letters = 0;
    let mut is_command = false;
    for character in formula.chars().chain([' ']) {
        if character.is_alphabetic() {
            letters += 1;
            continue;
        }
        if letters >= 3 && !is_command && depth == 0 {
            words += 1;
        }
        letters = 0;
        is_command = character == '\\';
        match character {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    words
}

/// Where the `$$` are, in lines without an empty one between them, that begin a formula nobody has
/// closed yet.
pub fn unclosed_dollars(lines: &str) -> Vec<usize> {
    let mut starts = unclosed_displays(lines);
    starts.retain(|&at| lines[at..].starts_with("$$"));
    starts
}

pub(crate) fn unclosed_displays(lines: &str) -> Vec<usize> {
    let mut unclosed = Vec::new();
    let mut signs = Vec::new();
    let mut finish = |signs: &mut Vec<DisplaySign>| {
        let paired = pair_signs(lines, signs);
        let mut paired = paired
            .iter()
            .flat_map(|(open, close)| [open, close])
            .peekable();
        for sign in signs.drain(..) {
            if paired
                .next_if(|range| range.start == sign.range.start)
                .is_none()
                && matches!(
                    sign.kind,
                    SignKind::Dollars { opens: true, .. } | SignKind::OpenBracket
                )
            {
                unclosed.push(sign.range.start);
            }
        }
    };
    let mut start = 0;
    for line in lines.split_inclusive('\n') {
        let body = line.trim_start_matches([' ', '\t', '>']);
        match display_line(body, start + line.len() - body.len()) {
            DisplayLine::Nothing => {}
            DisplayLine::Sign(sign) => signs.push(sign),
            DisplayLine::Wall => finish(&mut signs),
        }
        start += line.len();
    }
    finish(&mut signs);
    unclosed
}
