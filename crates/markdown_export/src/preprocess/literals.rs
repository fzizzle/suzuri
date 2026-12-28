//! Sets aside code, formulas, and fences so rewrites never alter them, then puts them back.

use std::ops::Range;

use crate::note::literal_ranges;

/// Around the number that stands in the text for what was set aside, and around that of a
/// picture that is not yet staged. Unicode keeps these for a program's own use, so no note holds
/// them.
pub(super) const ASIDE: (char, char) = ('\u{fdd0}', '\u{fdd1}');
pub(super) const PICTURE: (char, char) = ('\u{fdd2}', '\u{fdd3}');
/// All of them. None may be left in what Pandoc is given.
pub(crate) const STAND_INS: [char; 4] = [ASIDE.0, ASIDE.1, PICTURE.0, PICTURE.1];

/// Keeps `piece` out of the text that is rewritten, and gives what stands for it there.
pub(super) fn stand_in(piece: String, aside: &mut Vec<String>) -> String {
    let stands_in = format!("{}{}{}", ASIDE.0, aside.len(), ASIDE.1);
    aside.push(piece);
    stands_in
}

/// Takes the code and the formulas out of `body`, leaving a number for each,
/// which [`put_back`] puts back as it was. Only `\(...\)` and `\[...\]` come
/// back as the `$...$` and `$$...$$` that Pandoc reads.
pub(super) fn set_aside(body: &str) -> (String, Vec<String>) {
    let body = &body.replace(STAND_INS, "");
    let brackets = bracket_math(body);
    let mut text = String::with_capacity(body.len());
    let mut aside = Vec::new();
    let mut copied = 0;
    for range in literal_ranges(body) {
        let found = &body[range.clone()];
        // A fence stays in the text, so that its line is still read as one.
        let fence = found.lines().next().and_then(opens_fence);
        let kept = fence.map_or(0, |fence| {
            found.len() - found.trim_start().len() + fence.len()
        });
        let taken = range.start + kept..range.start + found.trim_end().len();
        if taken.is_empty() {
            continue;
        }
        let piece = match brackets.iter().find(|(formula, _)| *formula == taken) {
            Some((_, is_display)) => dollar_math(body, taken.clone(), *is_display),
            None => body[taken.clone()].to_string(),
        };
        text.push_str(&body[copied..taken.start]);
        text.push_str(&stand_in(piece, &mut aside));
        copied = taken.end;
    }
    text.push_str(&body[copied..]);
    (text, aside)
}

pub(super) fn put_back(text: &str, aside: &[String]) -> String {
    let mut parts = text.split(ASIDE.0);
    let mut whole = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let found = part.split_once(ASIDE.1).and_then(|(number, rest)| {
            let piece = aside.get(number.parse::<usize>().ok()?)?;
            Some((piece, rest))
        });
        match found {
            Some((piece, rest)) => {
                whole.push_str(piece);
                whole.push_str(rest);
            }
            None => {
                whole.push(ASIDE.0);
                whole.push_str(part);
            }
        }
    }
    whole
}

/// A `\(...\)` or `\[...\]` formula of the preview as Pandoc reads it.
///
/// Pandoc's `tex_math_single_backslash` would read them directly, but it
/// takes every `\[` and `\(` for math: the escaped brackets of `see \[1\]`,
/// which the preview leaves as text, and the escapes this pass writes itself
/// (`\(1)` for a list lookalike, `\[` in a link label). Rewriting only what
/// the preview claims leaves every other escape meaning what it says.
fn dollar_math(body: &str, formula: Range<usize>, is_display: bool) -> String {
    let source = &body[formula.start + 2..formula.end - 2];
    if is_display {
        return format!("$${source}$$");
    }
    // Pandoc does not close `$` math right before a digit.
    let follows_digit = body[formula.end..].starts_with(|next: char| next.is_ascii_digit());
    let guard = if follows_digit { "<!-- -->" } else { "" };
    format!("${}${guard}", source.trim())
}

/// The `\(...\)` and `\[...\]` formulas outside code, with whether each is a
/// `\[...\]`. That one begins its line, but text may still follow it, which
/// makes it no formula. The rules are the preview's: delimiters pair within a
/// paragraph.
pub(crate) fn bracket_math(body: &str) -> Vec<(Range<usize>, bool)> {
    let mut formulas = Vec::new();
    if !body.contains(r"\(") && !body.contains(r"\[") {
        return formulas;
    }
    let mut fence: Option<String> = None;
    let mut indented_code = false;
    let mut paragraph = 0..0;
    let mut line_end = 0;
    for line in body.split_inclusive('\n') {
        line_end += line.len();
        if let Some(open_fence) = &fence {
            if closes_fence(line, open_fence) {
                fence = None;
            }
            paragraph = line_end..line_end;
            continue;
        }
        let opened = opens_fence(line);
        if opened.is_some() || line.trim().is_empty() {
            collect_bracket_math(body, paragraph, &mut formulas);
            paragraph = line_end..line_end;
            indented_code &= opened.is_some();
            fence = opened;
            continue;
        }
        // An indented code block, like `    sed 's/\(a\)/\1/'`, is code.
        if paragraph.is_empty() && (line.starts_with("    ") || line.starts_with('\t')) {
            indented_code = true;
        }
        if indented_code {
            paragraph.start = line_end;
        }
        paragraph.end = line_end;
    }
    collect_bracket_math(body, paragraph, &mut formulas);
    formulas
}

fn collect_bracket_math(body: &str, range: Range<usize>, formulas: &mut Vec<(Range<usize>, bool)>) {
    let paragraph = &body[range.clone()];
    let mut delimiters = Vec::new();
    let mut index = 0;
    while let Some(offset) = paragraph[index..].find(['`', '\\', ']']) {
        let at = index + offset;
        let rest = &paragraph[at..];
        if rest.starts_with('`') {
            index = at + code_span_length(rest).unwrap_or(1);
            continue;
        }
        if rest.starts_with(']') {
            // `Foo_\(bar\)` in a link's destination escapes a URL's
            // parentheses.
            index = at + rest.strip_prefix("](").map_or(1, destination_length);
            continue;
        }
        // A backslash escapes the next character, so `\\(` is a backslash
        // followed by a parenthesis.
        match rest.get(..2) {
            Some(delimiter @ (r"\(" | r"\)" | r"\[" | r"\]")) => {
                delimiters.push((at, delimiter));
            }
            _ => {}
        }
        index = at + rest.chars().take(2).map(char::len_utf8).sum::<usize>();
    }

    let mut open: Option<(usize, &str)> = None;
    for (at, delimiter) in delimiters {
        match (open, delimiter) {
            (Some((start, r"\(")), r"\)") | (Some((start, r"\[")), r"\]") => {
                open = None;
                if !paragraph[start + 2..at].trim().is_empty() {
                    formulas.push((
                        range.start + start..range.start + at + 2,
                        delimiter == r"\]",
                    ));
                }
            }
            // A mid-line `\[` is an escaped bracket, never an opener.
            (_, r"\[")
                if !paragraph[..at]
                    .rsplit('\n')
                    .next()
                    .is_none_or(|line| line.trim().is_empty()) => {}
            // A second opener means the first was a stray escape.
            (_, r"\(" | r"\[") => open = Some((at, delimiter)),
            _ => {}
        }
    }
}

/// The byte length of `](` plus the link destination after it, through its
/// closing parenthesis, which may enclose balanced or escaped parentheses.
/// The whole rest when the destination never closes.
fn destination_length(destination: &str) -> usize {
    let mut depth = 0;
    let mut characters = destination.char_indices();
    while let Some((index, character)) = characters.next() {
        match character {
            '\\' => {
                characters.next();
            }
            '(' => depth += 1,
            ')' if depth == 0 => return 2 + index + 1,
            ')' => depth -= 1,
            '\n' => return 2 + index,
            _ => {}
        }
    }
    2 + destination.len()
}

/// The fence a line opens, if it opens one. Returned rather than a bool
/// because a fence closes only on a run of its own character at least as long
/// as the opener, so the opener has to be remembered.
pub(crate) fn opens_fence(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    for character in ['`', '~'] {
        let run: String = trimmed
            .chars()
            .take_while(|&found| found == character)
            .collect();
        // "```a```" is a code span.
        let is_code_span = character == '`' && trimmed[run.len()..].contains('`');
        if run.len() >= 3 && !is_code_span {
            return Some(run);
        }
    }
    None
}

pub(crate) fn closes_fence(line: &str, open_fence: &str) -> bool {
    let Some(character) = open_fence.chars().next() else {
        return false;
    };
    let trimmed = line.trim();
    trimmed.chars().all(|found| found == character) && trimmed.len() >= open_fence.len()
}

/// The byte length of the code span starting at `text`, including both
/// delimiters.
fn code_span_length(text: &str) -> Option<usize> {
    let ticks = text
        .chars()
        .take_while(|&character| character == '`')
        .count();
    let delimiter = &text[..ticks];
    let remainder = &text[ticks..];
    let mut search = 0;
    while let Some(found) = remainder[search..].find(delimiter) {
        let absolute = search + found;
        let after = absolute + delimiter.len();
        let longer = remainder[after..].starts_with('`');
        if !longer {
            return Some(ticks + after);
        }
        search = after;
    }
    None
}
