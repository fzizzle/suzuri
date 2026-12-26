//! What of a note goes to the agent with a question: the part it is asked in, the
//! statement of the problem, the parts around it, and then the nearest others for as
//! long as there is room.
//!
//! Properties, comments, pictures, blocks of code, paths and what is covered stay here.

use std::{collections::VecDeque, ops::Range};

use suzuri_study::{one_line, parts::plain};

use crate::{
    agent::{About, AgentQuestion},
    read::{Reading, line_around},
};

/// All of the note that is sent, in bytes, with its headings and names.
pub(crate) const MOST: usize = 12 * 1024;
const MOST_HEADINGS: usize = 1024;
const MOST_NAMES: usize = 2 * 1024;
const MOST_ROW: usize = 600;
/// More than for text, since half a matrix would be read as another one.
pub(crate) const MOST_FORMULA: usize = 4 * 1024;
/// Less than this of a part says nothing.
const LEAST: usize = 200;
const GAP: &str = "\n\n[…]\n\n";
/// Where a line or a part was cut off.
const CUT: &str = "[…]";

/// The question about a sign, or about the row itself where `sign` is `None`. `at` is in the row.
pub(crate) fn question(
    reading: &Reading,
    sign: Option<String>,
    at: usize,
    covered: &[Range<usize>],
) -> AgentQuestion {
    let changes = changes(reading, covered);
    AgentQuestion {
        about: match sign {
            Some(tex) => {
                let mut changes = Vec::new();
                omit_tex(&tex, 0..tex.len(), &mut changes);
                About::Sign {
                    tex: cut(&written(&tex, &changes, 0..tex.len()), MOST_FORMULA),
                }
            }
            None => About::Row,
        },
        row: row(reading, &changes, at),
        context: context(reading, &changes, at),
    }
}

/// A piece of the note, and what is sent in its place.
type Change = (Range<usize>, String);

/// The row of a formula in dollars, or the line of text.
fn row(reading: &Reading, changes: &[Change], at: usize) -> String {
    let text = &reading.text;
    let formula = reading
        .row_at(at)
        .filter(|row| reading.study.formulas[row.formula].display);
    let line = formula.map_or_else(|| line_around(text, at), |row| row.range.clone());
    let most = if formula.is_some() {
        MOST_FORMULA
    } else {
        MOST_ROW
    };
    let piece = piece_around(reading, &line, at, most);
    let mut words = one_line(&written(text, changes, piece.clone()));
    if piece.start > line.start {
        words = format!("{CUT} {words}");
    }
    if piece.end < line.end {
        words = format!("{words} {CUT}");
    }
    if formula.is_some() {
        format!("$${words}$$")
    } else {
        words
    }
}

/// Of a long line the words around the sign, with whole formulas between them.
fn piece_around(reading: &Reading, line: &Range<usize>, at: usize, most: usize) -> Range<usize> {
    if line.len() <= most {
        return line.clone();
    }
    let text = &reading.text;
    let at = text.floor_char_boundary(at);
    let mut start = line.start;
    if at > line.start + most / 2 {
        start = text.floor_char_boundary(at - most / 2);
        start += text[start..at].find(' ').unwrap_or(0);
    }
    let mut end = line.end;
    if at + most / 2 < line.end {
        end = text.floor_char_boundary(at + most / 2);
        end = text[at..end].rfind(' ').map_or(end, |space| at + space);
    }
    let formulas = reading.study.formulas.iter();
    for formula in formulas.filter(|formula| !formula.display) {
        let whole = formula.range.start.saturating_sub(1)..formula.range.end + 1;
        if whole.len() > MOST_FORMULA {
            continue;
        }
        if whole.contains(&start) {
            start = whole.start;
        }
        if whole.start < end && end < whole.end {
            end = whole.end;
        }
    }
    start.max(line.start)..end.min(line.end)
}

fn context(reading: &Reading, changes: &[Change], at: usize) -> String {
    let text = &reading.text;
    let sections = reading.sections();
    let own = sections.partition_point(|section| section.start <= at);
    let own = own.saturating_sub(1);

    let mut top = String::new();
    let headings = reading.headings_above(at).into_iter();
    let headings = headings
        .map(|heading| plain(one_line(&written(text, changes, heading)).trim_end_matches('#')))
        .map(|heading| heading.trim().to_string())
        .filter(|heading| !heading.is_empty())
        .collect::<Vec<_>>()
        .join(" > ");
    if !headings.is_empty() {
        top += &format!("Under: {}\n\n", cut(&headings, MOST_HEADINGS));
    }
    // Omissions can overlap. At each start remember the furthest end so a
    // short link under a long sheet cannot make the rest of the sheet visible.
    let mut end = 0;
    let hidden = changes
        .iter()
        .map(|(range, _)| {
            end = end.max(range.end);
            range.start..end
        })
        .collect::<Vec<_>>();
    let names = reading.names_list(|sign| {
        let before = hidden.partition_point(|range| range.start < sign.end);
        before == 0 || hidden[before - 1].end <= sign.start
    });
    let names = fragment(&names, true);
    if !names.is_empty() {
        top += &format!("Names:\n{}\n\n", cut(&names, MOST_NAMES));
    }

    let mut order = vec![own];
    order.extend((0..sections.len()).filter(|section| reading.states_problem_for(*section, at)));
    order.extend(reading.sections_around(at));
    let mut others = (0..sections.len()).collect::<Vec<_>>();
    others.sort_by_key(|section| section.abs_diff(own));
    order.extend(others);

    let mut room = MOST - top.len();
    let mut taken: Vec<(usize, String)> = Vec::new();
    for section in order {
        if taken.iter().any(|(known, _)| *known == section) {
            continue;
        }
        let Some(range) = sections.get(section).cloned() else {
            continue;
        };
        let mut part = written(text, changes, range.clone());
        let left = room.saturating_sub(GAP.len());
        if section == own {
            // The rest is for the statement of the problem.
            let left = if sections.len() > 1 {
                left * 3 / 4
            } else {
                left
            };
            if part.len() > left {
                let line = line_around(text, at).start.max(range.start);
                part = around(
                    &written(text, changes, range.start..line),
                    &written(text, changes, line..range.end),
                    left,
                );
            }
        } else if part.len() > left {
            if left < LEAST {
                break;
            }
            part = cut(&part, left);
        }
        room = room.saturating_sub(part.len() + GAP.len());
        taken.push((section, part));
    }
    taken.sort_by_key(|(section, _)| *section);
    let mut last = None;
    for (section, part) in taken {
        if part.is_empty() {
            continue;
        }
        match last {
            Some(last) if last + 1 < section => top += GAP,
            Some(_) => top += "\n\n",
            None => {}
        }
        top += &part;
        last = Some(section);
    }
    top
}

/// The start of a text, up to the end of a line where that is possible, and a mark that there
/// was more.
fn cut(text: &str, most: usize) -> String {
    if text.len() <= most {
        return text.to_string();
    }
    let start = &text[..text.floor_char_boundary(most.saturating_sub(CUT.len() + 1))];
    if let Some(end) = start.rfind('\n') {
        return format!("{}\n{CUT}", &start[..end]);
    }
    let end = start.rfind(' ').unwrap_or(start.len());
    format!("{} {CUT}", &start[..end])
}

/// The lines nearest to the first one of `below`.
fn around(above: &str, below: &str, most: usize) -> String {
    let mut above = above.lines().rev().peekable();
    let mut below = below.lines().peekable();
    // With room for a mark at both ends.
    let most = most.saturating_sub(2 * (CUT.len() + 1));
    let first = cut(below.next().unwrap_or(""), most);
    let mut left = most.saturating_sub(first.len());
    let mut lines = VecDeque::from([first.as_str()]);
    loop {
        let before = lines.len();
        if let Some(line) = below.next_if(|line| line.len() < left) {
            left -= line.len() + 1;
            lines.push_back(line);
        }
        if let Some(line) = above.next_if(|line| line.len() < left) {
            left -= line.len() + 1;
            lines.push_front(line);
        }
        if lines.len() == before {
            break;
        }
    }
    if above.peek().is_some() {
        lines.push_front(CUT);
    }
    if below.peek().is_some() {
        lines.push_back(CUT);
    }
    Vec::from(lines).join("\n")
}

/// A part of the note as it is sent.
fn written(text: &str, changes: &[Change], range: Range<usize>) -> String {
    let mut sent = String::new();
    let mut at = range.start;
    for (piece, instead) in changes {
        if piece.end <= at {
            continue;
        }
        if piece.start >= range.end {
            break;
        }
        if piece.start >= at {
            sent += &text[at..piece.start];
            sent += instead;
        }
        at = piece.end;
    }
    if at < range.end {
        sent += &text[at..range.end];
    }
    let mut lines: Vec<&str> = Vec::new();
    for line in sent.lines().map(str::trim_end) {
        if !line.is_empty() || lines.last().is_some_and(|last| !last.is_empty()) {
            lines.push(line);
        }
    }
    while lines.last().is_some_and(|last| last.is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}

/// All that is not sent as it stands, in the order of the note.
fn changes(reading: &Reading, covered: &[Range<usize>]) -> Vec<Change> {
    omissions(&reading.text, &reading.study.formulas, covered, true)
}

/// Captions and names may contain comments, code or paths of their own. Never
/// expand another link inside a caption.
fn fragment(text: &str, keep_captions: bool) -> String {
    let formulas = suzuri_study::read(text, "{}").formulas;
    let changes = omissions(text, &formulas, &[], keep_captions);
    written(text, &changes, 0..text.len())
}

fn omissions(
    text: &str,
    formulas: &[suzuri_study::Formula],
    covered: &[Range<usize>],
    keep_captions: bool,
) -> Vec<Change> {
    let mut changes = covered
        .iter()
        .map(|range| (range.clone(), String::new()))
        .collect::<Vec<_>>();
    let known = formulas;
    let mut formulas = known.iter().peekable();
    // A dollar that belongs to no known formula.
    let mut is_open = false;
    let mut at = 0;
    if let Some(end) = end_of_properties(text) {
        changes.push((0..end, String::new()));
        at = end;
    }
    while let Some(character) = text[at..].chars().next() {
        while formulas
            .next_if(|formula| formula.range.start <= at)
            .is_some()
        {}
        if let Some(formula) = formulas.peek() {
            let dollars = if formula.display { 2 } else { 1 };
            if formula.range.start == at + dollars {
                omit_tex(text, formula.range.clone(), &mut changes);
                at = formula.range.end + dollars;
                continue;
            }
        }
        let rest = &text[at..];
        let starts_line = at == 0 || text.as_bytes()[at - 1] == b'\n';
        if starts_line && paragraph(rest).is_empty() {
            is_open = false;
        }
        if starts_line && let Some(length) = length_of_code(rest) {
            // The words before it announce something.
            changes.push((at..at + length, "[code]\n".into()));
            at += length;
            continue;
        }
        if starts_line && let Some(length) = length_of_reference(rest) {
            changes.push((at..at + length, String::new()));
            at += length;
            continue;
        }
        if begins_word(text, at)
            && let Some(length) = length_of_address(rest)
        {
            changes.push((at..at + length, String::new()));
            at += length;
            continue;
        }
        let (length, instead) = match character {
            // What is escaped begins nothing.
            '\\' => {
                let next = rest[1..].chars().next();
                at += 1 + next.map_or(0, char::len_utf8);
                continue;
            }
            '`' => {
                let run = rest.len() - rest.trim_start_matches('`').len();
                let Some(end) = end_of_code(paragraph(rest), run) else {
                    at += run;
                    continue;
                };
                omit_addresses(text, at..at + end, &mut changes);
                at += end;
                continue;
            }
            '%' if rest.starts_with("%%") => (length_to(rest, 2, "%%"), String::new()),
            // A dollar formula broken across lines may have no entry in the
            // study index. Still keep its line comment here, but not the rest
            // of "$5, or 20 % less".
            '%' if is_open && closes_later(text, at, known) => {
                (rest.find('\n').unwrap_or(rest.len()), String::new())
            }
            '$' => {
                is_open = !is_open;
                at += 1;
                continue;
            }
            '<' if rest.starts_with("<!--") => (length_to(rest, 4, "-->"), String::new()),
            '<' => match length_of_tag(rest) {
                Some(length) => (length, String::new()),
                None => {
                    at += 1;
                    continue;
                }
            },
            '!' | '[' => match link(rest) {
                Some((length, caption)) => {
                    // A comment can start in a caption and end beyond the link.
                    let length = if caption.matches("%%").count() % 2 == 1 {
                        length_to(rest, length, "%%")
                    } else if caption
                        .rsplit_once("<!--")
                        .is_some_and(|(_, tail)| !tail.contains("-->"))
                    {
                        length_to(rest, length, "-->")
                    } else {
                        length
                    };
                    let overlaps = covered
                        .iter()
                        .any(|range| range.start < at + length && range.end > at);
                    let words = if keep_captions && !overlaps {
                        fragment(&caption, false).trim().to_string()
                    } else {
                        String::new()
                    };
                    (length, words)
                }
                None => {
                    at += 1;
                    continue;
                }
            },
            _ => {
                at += character.len_utf8();
                continue;
            }
        };
        changes.push((at..at + length, instead));
        at += length;
    }
    changes.sort_by_key(|(range, _)| range.start);
    changes
}

/// Of code in a sentence only the paths stay here: `len(xs)` is what the sentence is about.
fn omit_addresses(text: &str, range: Range<usize>, changes: &mut Vec<Change>) {
    let mut at = range.start;
    while let Some(ch) = text[at..range.end].chars().next() {
        let length = length_of_address(&text[at..range.end]).filter(|_| begins_word(text, at));
        if let Some(length) = length {
            changes.push((at..at + length, String::new()));
        }
        at += length.unwrap_or(ch.len_utf8());
    }
}

/// Brackets and backticks mean something else in maths. A percent sign
/// starts a comment up to the line break, unless escaped.
fn omit_tex(text: &str, range: Range<usize>, changes: &mut Vec<Change>) {
    let mut at = range.start;
    // The braces that are open, and whether words stand in them.
    let mut braces: Vec<bool> = Vec::new();
    while let Some(ch) = text[at..range.end].chars().next() {
        let rest = &text[at..range.end];
        if ch == '\\' {
            let name = rest[1..].trim_start_matches(|c: char| c.is_ascii_alphabetic());
            let name = &rest[1..rest.len() - name.len()];
            if name.is_empty() {
                at += 1 + rest[1..].chars().next().map_or(0, char::len_utf8);
                continue;
            }
            at += 1 + name.len();
            if holds_words(name) && text[at..range.end].starts_with('{') {
                braces.push(true);
                at += 1;
            }
            continue;
        }
        let in_words = braces.last().is_some_and(|words| *words);
        match ch {
            '{' => braces.push(in_words),
            '}' => {
                braces.pop();
            }
            _ => {}
        }
        let length = if rest.starts_with("<!--") {
            Some(length_to(rest, 4, "-->"))
        } else if ch == '%' {
            let line = rest.split('\n').next().unwrap_or(rest);
            // Keep a numeric remainder such as 100 %% 7.
            if let Some(number) = line.strip_prefix("%%")
                && number.trim().parse::<u64>().is_ok()
            {
                at += line.len();
                continue;
            }
            // The page draws the sign among words, and one behind a number is meant.
            let is_of_words = in_words && closes_braces(line);
            let is_of_number = text[range.start..at]
                .trim_end_matches(' ')
                .ends_with(|c: char| c.is_ascii_digit());
            // Nothing stands behind it, as in `20\,%` and `\SI{20}{%}`.
            let after = &line[1..];
            let is_last = after.trim().is_empty() || (after.starts_with('}') && !braces.is_empty());
            if is_of_words || is_last || (is_of_number && !has_words(after)) {
                at += 1;
                continue;
            }
            Some(line.len())
        } else if at == range.start || begins_word(text, at) {
            // As in "f:\mathbb{R}", which is no drive.
            length_of_address(rest)
                .filter(|_| in_words || !rest[ch.len_utf8()..].starts_with(":\\"))
        } else {
            None
        };
        if let Some(length) = length {
            changes.push((at..at + length, String::new()));
            at += length;
        } else {
            at += ch.len_utf8();
        }
    }
}

/// Up to the end of what closes it. What nothing closes goes to the end of the note.
fn length_to(rest: &str, from: usize, close: &str) -> usize {
    rest[from..]
        .find(close)
        .map_or(rest.len(), |end| from + end + close.len())
}

fn end_of_properties(text: &str) -> Option<usize> {
    let first = text.trim_start_matches('\u{feff}');
    let body = first
        .strip_prefix("---\n")
        .or_else(|| first.strip_prefix("---\r\n"))?;
    let mut at = text.len() - body.len();
    for line in body.split_inclusive('\n') {
        at += line.len();
        if line.trim_end() == "---" {
            return Some(at);
        }
    }
    None
}

/// A block of code that begins with this line, up to the line that closes it.
fn length_of_code(rest: &str) -> Option<usize> {
    let written = |line: &str| line.trim_start_matches([' ', '\t', '>']).to_string();
    let mut lines = rest.split_inclusive('\n');
    let first = lines.next()?;
    let opened = written(first);
    let mark = opened
        .chars()
        .next()
        .filter(|mark| matches!(mark, '`' | '~'))?;
    let run = opened.len() - opened.trim_start_matches(mark).len();
    if run < 3 {
        return None;
    }
    let mut length = first.len();
    for line in lines {
        length += line.len();
        let line = written(line);
        let after = line.trim_start_matches(mark);
        if line.len() - after.len() >= run && after.trim().is_empty() {
            break;
        }
    }
    Some(length)
}

/// Up to the next blank line.
fn paragraph(rest: &str) -> &str {
    let mut length = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim().is_empty() {
            break;
        }
        length += line.len();
    }
    &rest[..length]
}

/// The end of code inside a line that begins with `run` marks, which as many marks close.
fn end_of_code(rest: &str, run: usize) -> Option<usize> {
    let mut at = run;
    loop {
        at += rest[at..].find('`')?;
        let marks = rest[at..].len() - rest[at..].trim_start_matches('`').len();
        at += marks;
        if marks == run {
            return Some(at);
        }
    }
}

/// A line that says where a link of the note leads, as `[1]: /a/table.pdf "The table"`. A
/// footnote is text.
fn length_of_reference(rest: &str) -> Option<usize> {
    let line = rest.split_inclusive('\n').next()?;
    let inside = line.trim_start_matches([' ', '>']).strip_prefix('[')?;
    let (label, target) = inside.split_once("]:")?;
    if label.starts_with('^') || label.contains(']') {
        return None;
    }
    let target = target.trim();
    let after = match target.strip_prefix('<') {
        Some(target) => target.split_once('>')?.1,
        None => target
            .split_once([' ', '\t'])
            .map_or("", |(_, after)| after),
    };
    let after = after.trim();
    let is_title = after.is_empty() || after.starts_with(['"', '\'', '(']);
    (!target.is_empty() && is_title).then_some(line.len())
}

/// Whether the braces around the start of this line are closed on it.
fn closes_braces(line: &str) -> bool {
    let mut depth = 0;
    let mut escaped = false;
    line.chars().any(|ch| {
        match ch {
            _ if escaped => {
                escaped = false;
                return false;
            }
            '\\' => escaped = true,
            '{' => depth += 1,
            '}' => depth -= 1,
            _ => {}
        }
        depth < 0
    })
}

/// Whether a piece of a formula has a word in it that is no command.
fn has_words(tex: &str) -> bool {
    let mut letters = 0;
    let mut is_command = false;
    tex.chars().any(|ch| {
        if ch.is_alphabetic() {
            letters += 1;
        } else {
            letters = 0;
            is_command = ch == '\\';
        }
        letters > 1 && !is_command
    })
}

/// Whether a formula that is open here ends on a later line of the paragraph. The formulas that
/// are known have dollars of their own.
fn closes_later(text: &str, at: usize, formulas: &[suzuri_study::Formula]) -> bool {
    let rest = paragraph(&text[at..]);
    let line = rest.find('\n').unwrap_or(rest.len());
    rest[line..].match_indices('$').any(|(dollar, _)| {
        let dollar = at + line + dollar;
        let is_known = || {
            let range = |formula: &suzuri_study::Formula| {
                formula.range.start.saturating_sub(2)..formula.range.end + 2
            };
            formulas
                .iter()
                .any(|formula| range(formula).contains(&dollar))
        };
        !text[dollar + 1..].starts_with(char::is_alphanumeric)
            && !text[..dollar].ends_with('\\')
            && !is_known()
    })
}

/// A command with words in its braces, or with an address.
fn holds_words(command: &str) -> bool {
    command.starts_with("text")
        || matches!(
            command,
            "mbox" | "hbox" | "tag" | "href" | "url" | "includegraphics"
        )
}

/// Whether an address could begin here. A slash behind a word or a bracket means "over", as in
/// `\text{J}/kg/K`.
fn begins_word(text: &str, at: usize) -> bool {
    let before = &text[..at];
    if !text[at..].starts_with('/') {
        return !before.ends_with(char::is_alphanumeric);
    }
    let before = before.trim_end_matches(['*', '_', '~']);
    !before.ends_with(|c: char| c.is_alphanumeric() || ")]}$".contains(c))
}

/// An address or a path that stands in the text as it is: `https://…`, `~/notes/a.md`,
/// `/srv/a.pdf` or `C:\a.pdf`. What ends the sentence is not part of it.
fn length_of_address(rest: &str) -> Option<usize> {
    let first = rest.chars().next()?;
    if !first.is_alphanumeric() && !matches!(first, '/' | '~' | '.' | '_' | '$') {
        return None;
    }
    let end = rest.find(|c: char| c.is_whitespace() || "<>\"`|*".contains(c));
    let word = &rest[..end.unwrap_or(rest.len())];
    let word = word.split('}').next().unwrap_or(word);
    let word = word.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '\'']);
    let has_name = |after: &str| after.starts_with(|c: char| c.is_alphanumeric() || c == '.');
    let scheme = word.find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '+' | '-' | '.'));
    let is_address = word.starts_with("./") || word.starts_with("../")
        || scheme.is_some_and(|end| word[end..].starts_with("://"))
        || word.strip_prefix("www.").is_some_and(has_name)
        || word.strip_prefix("~/").is_some_and(has_name)
        || word.strip_prefix("$HOME/").is_some_and(has_name)
        // One slash alone may be meant as "over", and so may two before units.
        || word.strip_prefix('/').is_some_and(|path| {
            path.split_once('/').is_some_and(|(folder, name)| has_name(folder) && has_name(name))
                && path.split('/').any(|part| {
                    part.contains('.') || part.chars().filter(|c| c.is_alphabetic()).count() > 3
                })
        })
        || (first.is_ascii_alphabetic() && word[1..].strip_prefix(":\\").is_some_and(has_name));
    (is_address || is_file(word)).then_some(word.len())
}

fn is_file(word: &str) -> bool {
    let file = word.split(['#', '?']).next().unwrap_or(word);
    let Some((_, suffix)) = file.rsplit_once('.') else {
        return false;
    };
    let suffix = suffix.to_ascii_lowercase();
    // The name of a program alone, as in "run it with Node.js", is a word.
    let is_program = matches!(
        suffix.as_str(),
        "py" | "ipynb"
            | "rs"
            | "c"
            | "h"
            | "cpp"
            | "java"
            | "js"
            | "ts"
            | "m"
            | "r"
            | "sh"
            | "yaml"
            | "yml"
            | "toml"
            | "css"
            | "bib"
            | "canvas"
            | "zip"
            | "mp3"
            | "m4a"
            | "wav"
            | "mp4"
            | "mov"
            | "doc"
            | "ppt"
            | "pptx"
            | "xls"
    );
    let folders = file.split('/').rev().skip(1);
    if is_program && folders.into_iter().any(|folder| folder.len() > 2) {
        return true;
    }
    matches!(
        suffix.as_str(),
        "md" | "markdown"
            | "study"
            | "pdf"
            | "svg"
            | "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "txt"
            | "csv"
            | "tex"
            | "json"
            | "html"
            | "docx"
            | "xlsx"
    )
}

/// An HTML tag, which can hold a path. Its words are not in it, but those of a script or a
/// drawing are code.
fn length_of_tag(rest: &str) -> Option<usize> {
    let tag = paragraph(rest);
    let inside = tag.strip_prefix('<')?;
    let name = inside.strip_prefix('/').unwrap_or(inside);
    if !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let end = name.find(|c: char| !c.is_ascii_alphanumeric() && c != '-')?;
    // As in `<https://…>` too.
    if !name[end..].starts_with(|c: char| c.is_whitespace() || matches!(c, '>' | '/' | ':')) {
        return None;
    }
    let mut quote = None;
    let length = tag.char_indices().find_map(|(at, ch)| {
        match quote {
            Some(mark) if mark == ch => quote = None,
            None if matches!(ch, '"' | '\'') => quote = Some(ch),
            None if ch == '>' => return Some(at + 1),
            _ => {}
        }
        None
    })?;
    // "x <y and z> 2" compares.
    let has_words = name[end..length - 1 - (tag.len() - name.len())].contains(char::is_whitespace);
    if has_words && !tag[..length].contains(['=', '/']) {
        return None;
    }
    let name = name[..end].to_ascii_lowercase();
    let is_code = ["script", "style", "svg"].contains(&name.as_str());
    if is_code && !inside.starts_with('/') && !tag[..length].ends_with("/>") {
        let closed = rest.to_ascii_lowercase().find(&format!("</{name}"));
        return Some(closed.map_or(rest.len(), |at| length_to(rest, at, ">")));
    }
    Some(length)
}

/// How long a link or a picture is, and the words it is read as.
fn link(rest: &str) -> Option<(usize, String)> {
    let line = paragraph(rest);
    let is_picture = line.starts_with('!');
    let inside = line.strip_prefix('!').unwrap_or(line);
    let marks = line.len() - inside.len();
    if let Some(inside) = inside.strip_prefix("[[") {
        let end = inside.find("]]")?;
        let target = &inside[..end];
        let words = match target.rsplit_once('|') {
            Some((_, words)) => words.to_string(),
            None if is_file(target) => String::new(),
            // Not the folders before the name.
            None => {
                let name = target.rsplit('/').next().unwrap_or(target);
                name.trim_start_matches('#').replace('#', ", ")
            }
        };
        let words = if is_picture { String::new() } else { words };
        return Some((marks + 2 + end + 2, words));
    }
    let inside = inside.strip_prefix('[')?;
    let end = inside.find(']')?;
    let address = inside[end + 1..].strip_prefix('(')?;
    let length = marks + 1 + end + 2 + end_of_address(address)?;
    let words = if is_picture { "" } else { &inside[..end] };
    Some((length, words.to_string()))
}

/// The end of the brackets around the address of a link, which can have brackets in it.
fn end_of_address(address: &str) -> Option<usize> {
    let mut depth = 0;
    let mut escaped = false;
    let mut until = None;
    for (at, ch) in address.char_indices() {
        if escaped {
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if let Some(mark) = until {
            if ch == mark {
                until = None;
            }
        } else {
            match ch {
                '<' if at == 0 => until = Some('>'),
                '"' | '\'' if address[..at].ends_with(char::is_whitespace) => until = Some(ch),
                '(' => depth += 1,
                ')' if depth == 0 => return Some(at + 1),
                ')' => depth -= 1,
                _ => {}
            }
        }
    }
    None
}
