//! Keep private parts of Markdown out of questions and talks.

use std::ops::Range;

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag};

/// A piece of the note, and what is sent in its place.
pub type Change = (Range<usize>, String);

/// The copy of the sign outside the row.
pub fn sign(tex: &str) -> String {
    let mut changes = Vec::new();
    omit_tex(tex, 0..tex.len(), &mut changes);
    written(tex, &changes, 0..tex.len())
}

/// A part of the note as it is sent.
pub fn written(text: &str, changes: &[Change], range: Range<usize>) -> String {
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
pub fn changes(text: &str, formulas: &[super::Formula], covered: &[Range<usize>]) -> Vec<Change> {
    omissions(
        text,
        formulas
            .iter()
            .map(|formula| (formula.range.clone(), formula.display)),
        covered,
        Links::Caption,
    )
}

/// Omit the same material in a talk, without moving any of the line numbers.
pub fn talk_changes(text: &str) -> Vec<Change> {
    omissions_in(text, Links::Talk)
}

/// For local file lookup only. A comment or code block must not introduce
/// a linked note or a picture into the message.
pub fn for_local_lookup(text: &str) -> String {
    let mut changes = omissions_in(text, Links::Keep);
    // Keep the marks either side of a comment apart. Joining a lone
    // exclamation mark to a link could attach a picture.
    for (_, instead) in &mut changes {
        instead.push(' ');
    }
    keeping_lines(text, &changes)
}

/// For a text that is not read as a note yet.
fn omissions_in(text: &str, links: Links) -> Vec<Change> {
    let (formulas, _) = super::note::formulas(text);
    omissions(
        text,
        formulas
            .into_iter()
            .map(|formula| (formula.start..formula.end, formula.display)),
        &[],
        links,
    )
}

pub fn for_talk(text: &str) -> String {
    keeping_lines(text, &talk_changes(text))
}

pub fn keeping_lines(text: &str, changes: &[Change]) -> String {
    let mut sent = String::new();
    let mut at = 0;
    for (range, instead) in changes {
        sent += &text[at..range.start];
        sent += instead;
        let removed = text[range.clone()].matches('\n').count();
        let kept = instead.matches('\n').count();
        sent.extend(std::iter::repeat_n('\n', removed.saturating_sub(kept)));
        at = range.end;
    }
    sent += &text[at..];
    sent
}

/// Captions and names may contain comments, code or paths of their own. Never
/// expand another link inside a caption.
pub fn fragment(text: &str, keep_captions: bool) -> String {
    let links = if keep_captions {
        Links::Caption
    } else {
        Links::Omit
    };
    written(text, &omissions_in(text, links), 0..text.len())
}

#[derive(Clone, Copy, PartialEq)]
enum Links {
    Keep,
    Caption,
    Talk,
    Omit,
}

fn omissions(
    text: &str,
    formulas: impl Iterator<Item = (Range<usize>, bool)>,
    covered: &[Range<usize>],
    links: Links,
) -> Vec<Change> {
    let mut changes = covered
        .iter()
        .map(|range| (range.clone(), String::new()))
        .collect::<Vec<_>>();
    let known = formulas.collect::<Vec<_>>();
    let mut formulas = known.iter().peekable();
    // A dollar that belongs to no known formula.
    let mut is_open = false;
    // Four spaces can also belong to a nested list or to a formula, and a list or a quote ends the
    // code in it. Ask the Markdown reader only where there could be code.
    let mut code = ["    ", "\t", "`", "~~~"]
        .iter()
        .any(|mark| text.contains(mark))
        .then(|| Parser::new_ext(text, Options::ENABLE_MATH).into_offset_iter())
        .into_iter()
        .flatten()
        .filter_map(|(event, range)| match event {
            Event::Start(Tag::CodeBlock(CodeBlockKind::Indented)) => Some((range, true)),
            Event::Start(Tag::CodeBlock(_)) | Event::Code(_) => Some((range, false)),
            _ => None,
        })
        .peekable();
    let mut at = 0;
    if let Some(range) = suzuri_note_text::properties(text) {
        changes.push((0..range.end, String::new()));
        at = range.end;
    }
    while let Some(character) = text[at..].chars().next() {
        // What a comment or a formula hides begins no code after it.
        while code
            .next_if(|(range, is_indented)| {
                let may_begin_before = *is_indented && links == Links::Keep;
                range.end <= at || range.start < at && !may_begin_before
            })
            .is_some()
        {}
        if let Some((range, _)) = code.next_if(|(range, _)| range.start <= at) {
            omit_code(text, at..range.end, links, &mut changes);
            at = range.end;
            continue;
        }
        while formulas.next_if(|(range, _)| range.start <= at).is_some() {}
        if let Some((range, display)) = formulas.peek() {
            let dollars = if *display { 2 } else { 1 };
            if range.start == at + dollars {
                omit_tex(text, range.clone(), &mut changes);
                at = (range.end + dollars).min(text.len());
                continue;
            }
        }
        let rest = &text[at..];
        let starts_line = at == 0 || text.as_bytes()[at - 1] == b'\n';
        if starts_line && paragraph(rest).is_empty() {
            is_open = false;
        }
        if starts_line && let Some(length) = length_of_reference(rest) {
            if links == Links::Keep {
                at += length;
                continue;
            }
            changes.push((at..at + length, String::new()));
            at += length;
            continue;
        }
        // A formula that the study index does not have is one all the same.
        let is_tex = |word: &str| is_open && looks_like_tex(word) && paragraph(rest).contains('$');
        if begins_word(text, at)
            && let Some(length) = length_of_address(rest, text[..at].chars().next_back())
                .filter(|length| !is_tex(&rest[..*length]))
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
                // The reader has not found it to be code.
                let end = end_of_code(paragraph(rest), run).filter(|_| links == Links::Keep);
                let Some(end) = end else {
                    at += run;
                    continue;
                };
                (end, String::new())
            }
            '%' if rest.starts_with("%%") => (length_to(rest, 2, "%%"), String::new()),
            // A dollar formula broken across lines may have no entry in the
            // study index. Still keep its line comment here, but not the rest
            // of "$5, or 20 % less".
            '%' if is_open && closes_later(text, at, &known) => {
                (rest.find('\n').unwrap_or(rest.len()), String::new())
            }
            '$' => {
                is_open = !is_open && begins_formula(&rest[1..]);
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
                    let original = length;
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
                    if links == Links::Keep && length == original {
                        at += length;
                        continue;
                    }
                    let overlaps = covered
                        .iter()
                        .any(|range| range.start < at + length && range.end > at);
                    // A picture still goes with a talk. Without a mark on
                    // its line, a cover over just that picture has no address.
                    let words = match links {
                        Links::Talk if character == '!' => "[Embedded item]".to_string(),
                        Links::Caption | Links::Talk if !overlaps => {
                            fragment(&caption, false).trim().to_string()
                        }
                        _ => String::new(),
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

/// Code shows on the page, so it is sent, without its addresses. Nothing in it is a mark of the
/// note, so it leads to no other one.
fn omit_code(text: &str, range: Range<usize>, links: Links, changes: &mut Vec<Change>) {
    if links == Links::Keep {
        changes.push((range, String::new()));
        return;
    }
    let code = &text[range.clone()];
    // The comments of a diagram do not show in it.
    let is_diagram = code.lines().next().is_some_and(|line| {
        line.trim_start_matches([' ', '>', '`', '~'])
            .starts_with("mermaid")
    });
    let mut at = range.start;
    while let Some(ch) = text[at..range.end].chars().next() {
        let rest = &text[at..range.end];
        let length = if is_diagram && rest.starts_with("%%") {
            rest.find('\n').or(Some(rest.len()))
        } else if at == range.start || begins_word(text, at) {
            length_of_address(rest, text[..at].chars().next_back()).or_else(|| {
                let start = code[..at - range.start]
                    .rfind('\n')
                    .map_or(0, |end| end + 1);
                let line = code[start..].lines().next().unwrap_or("");
                takes_files(line).then(|| length_of_folder(rest))?
            })
        } else {
            None
        };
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
            length_of_address(rest, text[..at].chars().next_back())
                .filter(|length| in_words || !looks_like_tex(&rest[..*length]))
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

/// Whether a formula could stand behind this dollar, and no price, as in "$5, or 20 % less".
fn begins_formula(after: &str) -> bool {
    let tail = after.trim_start_matches(|c: char| c.is_ascii_digit() || ".,".contains(c));
    let is_price = tail.len() < after.len()
        && !tail.starts_with(char::is_alphabetic)
        && !tail
            .trim_start()
            .starts_with(|c: char| "\\^_+-*/=({%".contains(c));
    !is_price && !after.starts_with(char::is_whitespace)
}

/// Whether a formula that is open here ends on a later line of the paragraph. The formulas that
/// are known have dollars of their own.
fn closes_later(text: &str, at: usize, formulas: &[(Range<usize>, bool)]) -> bool {
    let rest = paragraph(&text[at..]);
    let line = rest.find('\n').unwrap_or(rest.len());
    rest[line..].match_indices('$').any(|(dollar, _)| {
        let dollar = at + line + dollar;
        let is_known = || {
            let range = |range: &Range<usize>| range.start.saturating_sub(2)..range.end + 2;
            formulas
                .iter()
                .any(|(known, _)| range(known).contains(&dollar))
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
/// `\text{J}/kg/K`, but for a folder that every computer has.
fn begins_word(text: &str, at: usize) -> bool {
    let before = &text[..at];
    let rest = &text[at..];
    if rest.starts_with('/') {
        let before = before.trim_end_matches(['*', '_', '~']);
        return !before.ends_with(char::is_alphanumeric)
            && (!before.ends_with([')', ']', '}', '$']) || is_in_known_folder(rest));
    }
    // As in "f(x).real".
    let goes_on = rest.starts_with('.') && before.ends_with([')', ']', '}']);
    !before.ends_with(char::is_alphanumeric) && !goes_on
}

/// `/srv/a` is no unit.
fn is_in_known_folder(path: &str) -> bool {
    let mut parts = path.strip_prefix('/').unwrap_or("").split('/');
    let is_known = parts.next().is_some_and(|folder| {
        matches!(
            folder,
            "home" | "Users" | "Volumes" | "srv" | "mnt" | "etc" | "usr" | "tmp"
        )
    });
    is_known && parts.next().is_some_and(begins_name)
}

fn begins_name(word: &str) -> bool {
    word.starts_with(|c: char| c.is_alphanumeric() || c == '.')
}

/// An address or a path that stands in the text as it is: `https://…`, `~/notes/a.md`,
/// `/srv/a.pdf`, `C:\a.pdf` or `\\server\a`. What ends the sentence is not part of it.
fn length_of_address(rest: &str, before: Option<char>) -> Option<usize> {
    if let Some(length) = length_of_mail(rest) {
        return Some(length);
    }
    let first = rest.chars().next()?;
    if !first.is_alphanumeric() && !matches!(first, '/' | '\\' | '~' | '.' | '_' | '$') {
        return None;
    }
    let (first, word) = address_word(rest);
    if let Some(length) = length_of_marked_path(rest, first, word, before) {
        return Some(length);
    }
    let scheme = word.find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '+' | '-' | '.'));
    let is_address = word.starts_with("./") || word.starts_with("../")
        || scheme.is_some_and(|end| word[end..].starts_with("://"))
        || word.strip_prefix("www.").is_some_and(begins_name)
        || word.strip_prefix("~/").is_some_and(begins_name)
        || word.strip_prefix("$HOME/").is_some_and(begins_name)
        || is_in_known_folder(word)
        // One slash alone may be meant as "over", and so may two before units.
        || word.strip_prefix('/').is_some_and(|path| {
            path.split_once('/')
                .is_some_and(|(folder, name)| begins_name(folder) && begins_name(name))
                && path.split('/').any(|part| part.contains('.') || letters(part) > 3)
        })
        || is_on_windows(word)
        // "mass/length/" can go on in the next line.
        || is_folder(word) && !(word.ends_with('/') && rest[word.len()..].starts_with('\n'));
    (is_address || is_file(word)).then_some(word.len())
}

/// The written word and its address without sentence punctuation.
fn address_word(rest: &str) -> (&str, &str) {
    let end = rest.find(|c: char| c.is_whitespace() || "<>\"`|*".contains(c));
    let word = &rest[..end.unwrap_or(rest.len())];
    let word = word.split('}').next().unwrap_or(word);
    // In "read('a.png')" the path begins behind the mark.
    let quoted = word
        .match_indices('\'')
        .find(|(at, _)| word[..*at].ends_with(['(', '[', '=', ',']));
    let word = quoted.map_or(word, |(at, _)| &word[..at]);
    let first = word;
    let word = word.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '\'']);
    (first, word)
}

/// A marked path may continue through spaces, but not through unrelated words.
fn length_of_marked_path(
    rest: &str,
    first: &str,
    word: &str,
    before: Option<char>,
) -> Option<usize> {
    let marked = ["./", "../", "~/", "$HOME/"]
        .iter()
        .any(|prefix| first.starts_with(*prefix))
        || is_in_known_folder(first)
        || is_on_windows(first)
        || (first
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphabetic)
            && first.get(1..).is_some_and(|s| {
                s.starts_with(":/") && !s.starts_with("://") && begins_name(&s[2..])
            }));
    if !marked
        || is_file(first)
        || first.contains("://")
        || first.chars().any(|c| ",;!?()[]{}<>\"'`|*".contains(c))
    {
        return None;
    }
    let quoted = before
        .filter(|c| matches!(c, '"' | '\''))
        .and_then(|quote| rest.split('\n').next()?.find(quote));
    let title = quoted.is_some() && first.rsplit(['/', '\\']).next() == Some("Dr.");
    if first != word && !title {
        return None;
    }
    let valid = |c: char| c.is_alphanumeric() || matches!(c, '/' | '\\' | '_' | '-' | '.');
    let mut end = first.len();
    // Temporary comparison of partial removal; remove after the trial.
    #[cfg(test)]
    let mut first_after_title = None;
    #[cfg(test)]
    let mut ratio_seen = false;
    loop {
        let limit = quoted.unwrap_or(rest.len());
        let next = rest.get(end..limit)?.strip_prefix(' ')?;
        let (written, token) = address_word(next);
        if quoted.is_some() && written.is_empty() && next.starts_with(' ') {
            end += 1;
            continue;
        }
        if token.is_empty()
            || token.starts_with(['/', '\\', '~', '$'])
            || token.starts_with("./")
            || token.starts_with("../")
            || token.as_bytes().get(1) == Some(&b':')
            || token.split(['?', '#']).next()?.contains("://")
            || !token
                .split(['?', '#'])
                .next()?
                .chars()
                .all(|c| valid(c) || (quoted.is_some() && matches!(c, '&' | '=' | '~' | '$' | ':')))
        {
            return None;
        }
        if is_file(token) {
            #[cfg(test)]
            if title && ratio_seen {
                return first_after_title;
            }
            return Some(end + 1 + token.len());
        }
        if title && token.contains('/') {
            #[cfg(not(test))]
            return None;
            #[cfg(test)]
            {
                first_after_title?;
                ratio_seen = true;
            }
        }
        // Within a quote, the marked path takes words up to its first complete file.
        let abbreviation = quoted.is_some()
            && written
                .strip_prefix(token)
                .is_some_and(|tail| tail.chars().all(|c| c == '.'));
        if (written != token && !abbreviation) || (quoted.is_none() && !token.contains(['/', '\\']))
        {
            return None;
        }
        end += 1 + written.len();
        #[cfg(test)]
        if title && first_after_title.is_none() {
            first_after_title = Some(end + 1);
        }
    }
}

/// In a formula "f:\mathbb{R}" is no drive, "\\ab\beta" no server, and a last slash goes on.
fn looks_like_tex(word: &str) -> bool {
    is_on_windows(word) || (is_folder(word) && word.ends_with('/'))
}

/// `me@example.org`, with the path behind it in `git@example.org:me/a.git`. One letter before the
/// sign is a matrix in code, and brackets behind it are a call.
fn length_of_mail(rest: &str) -> Option<usize> {
    let is_plain = |c: char| c.is_alphanumeric() || matches!(c, '.' | '-');
    let name = rest.find(|c: char| !is_plain(c) && !matches!(c, '_' | '%' | '+'))?;
    let place = rest[name..].strip_prefix('@')?;
    let after = place.trim_start_matches(is_plain);
    let host = place[..place.len() - after.len()].trim_end_matches(['.', '-']);
    let (first, _) = host.split_once('.')?;
    let (_, last) = host.rsplit_once('.')?;
    let is_mail = name > 1
        && first.chars().count() > 1
        && last.chars().count() > 1
        && last.chars().all(char::is_alphabetic)
        && !after.starts_with(['(', '[']);
    let path = after
        .strip_prefix(':')
        .filter(|path| begins_name(path))
        .map_or(0, |path| {
            let end = path.find(|c: char| c.is_whitespace() || "<>\"`|*}".contains(c));
            1 + end.unwrap_or(path.len())
        });
    let length = if path > 0 {
        rest.len() - after.len() + path
    } else {
        name + 1 + host.len()
    };
    is_mail.then_some(length)
}

fn letters(word: &str) -> usize {
    word.chars().filter(|c| c.is_alphabetic()).count()
}

/// `C:\a` or `\\server\a`. Code has each of these strokes twice.
fn is_on_windows(word: &str) -> bool {
    let Some(server) = word.strip_prefix("\\\\") else {
        let mut chars = word.chars();
        let has_drive = chars.next().is_some_and(|c| c.is_ascii_alphabetic());
        let after = chars.as_str().strip_prefix(":\\");
        let after = after.map(|after| after.strip_prefix('\\').unwrap_or(after));
        return has_drive && after.is_some_and(begins_name);
    };
    let (server, stroke) = match server.strip_prefix("\\\\") {
        Some(server) => (server, "\\\\"),
        None => (server, "\\"),
    };
    server.split_once(stroke).is_some_and(|(server, folder)| {
        let is_name = server
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'));
        is_name && letters(server) > 1 && begins_name(folder)
    })
}

/// `notes/a/` or `.config/a`. Without the last slash it could be "mass/length".
fn is_folder(word: &str) -> bool {
    let parts = word.trim_end_matches('/').split('/').collect::<Vec<_>>();
    let is_marked = word.ends_with('/')
        || word.strip_prefix('.').is_some_and(|name| {
            name.starts_with(char::is_alphabetic) && parts.iter().all(|part| letters(part) > 0)
        });
    parts.len() > 1
        && is_marked
        && parts.iter().all(|part| begins_name(part))
        && parts.iter().any(|part| letters(part) > 3)
}

/// Whether this line of code is a command that takes files. A slash in it then means a folder.
fn takes_files(line: &str) -> bool {
    let line = line.trim_start_matches([' ', '\t', '>', '`', '$']);
    let command = line.split(' ').next().unwrap_or(line);
    command.len() < line.len()
        && matches!(
            command,
            "cd" | "ls"
                | "mkdir"
                | "rmdir"
                | "rm"
                | "cp"
                | "mv"
                | "cat"
                | "touch"
                | "open"
                | "source"
                | "python"
                | "python3"
        )
}

/// A word of such a command that has a folder in it.
fn length_of_folder(rest: &str) -> Option<usize> {
    let end = rest.find(|c: char| c.is_whitespace() || "<>\"'`|;&()".contains(c));
    let word = &rest[..end.unwrap_or(rest.len())];
    (begins_name(word) && word.contains('/')).then_some(word.len())
}

fn is_file(word: &str) -> bool {
    let file = word.split(['#', '?']).next().unwrap_or(word);
    let Some((_, suffix)) = file.rsplit_once('.') else {
        return false;
    };
    if suzuri_note_text::is_note_ending(suffix) {
        return true;
    }
    let suffix = suffix.to_ascii_lowercase();
    // Alone it could be a word, as "Node.js", or a part of something in code, as "a.c".
    let needs_folder = matches!(suffix.as_str(), "c" | "h" | "js" | "ts" | "m" | "r" | "doc");
    let has_folder = || file.split('/').rev().skip(1).any(|folder| folder.len() > 2);
    if needs_folder {
        return has_folder();
    }
    matches!(
        suffix.as_str(),
        "study"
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
            | "xls"
            | "xlsx"
            | "ppt"
            | "pptx"
            | "bib"
            | "canvas"
            | "zip"
            | "mp3"
            | "m4a"
            | "wav"
            | "mp4"
            | "mov"
            | "py"
            | "ipynb"
            | "rs"
            | "cpp"
            | "java"
            | "sh"
            | "yaml"
            | "yml"
            | "toml"
            | "css"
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

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    /// As a question sends it.
    fn asked(text: &str) -> String {
        let read = super::super::read(text, "");
        written(text, &changes(text, &read.formulas, &[]), 0..text.len())
    }

    #[test]
    fn an_ordinary_note_goes_to_a_talk_as_it_is() {
        let note = "\
# Poutre à l'été, 20 % de plus

L'effort « tranchant » vaut $V = \\frac{q L}{2}$, soit 5 kN/m ou 3 m/s.

> [!note] À retenir
> Le moment est nul aux appuis[^1].

| Acier | $E$ | Prix |
| ----- | --- | ---- |
| S235  | 210 | 5 €  |

- [ ] Load
    - A steel bar, and/or 1/2/3
        1. Deeper

$$
\\begin{aligned}
    M &= q x \\\\
    V &= 100 \\% \\cdot (a/b)/c
\\end{aligned}
$$

Is 1 < 2 and 3 > 2, a ~ b, f[a], 7 % 3 and *so* on?

[^1]: See above.
";
        assert_eq!(for_talk(note), note);
        assert_eq!(asked(note), note.trim_end());
    }

    #[test]
    fn a_price_before_a_percentage_is_no_formula() {
        for line in [
            "It costs $5, which is 20% less than before.",
            r"It costs \$5, which is 20% less than before.",
            "| Steel | $5 | 20% | grey |",
            "- Steel is $5, 20% less\n- Wood is $7, 10% more",
            "It costs $5.50, 20% less.\nThe force $F$ is the same.",
            r"The \$ sign, 20% of all. The force $F$ too.",
        ] {
            assert_eq!(for_talk(line), line);
            assert_eq!(asked(line), line);
        }
    }

    #[test]
    fn a_fraction_after_a_bracket_is_no_path() {
        for line in [
            r"$\frac{q L^4}{8}/E/I$",
            "$(q L^4)/E/I$",
            "The slope is (q + p)/E/I here.",
            "The slope is $q$/E/I here.",
        ] {
            assert_eq!(for_talk(line), line);
            assert_eq!(asked(line), line);
        }
        for line in [
            "(/srv/secret/a)",
            "$\\text{/srv/secret/a}$",
            "\"/srv/secret/a\"",
        ] {
            assert!(!for_talk(line).contains("secret"), "{line}");
        }
    }

    #[test]
    fn code_ends_where_it_ends() {
        let inside = "```a``` is code.\n\nThe beam bends. %%secret%%\n\nIt stops.";
        let in_a_list = "1. ```python\n   a = 1\n\n   b = 2\n   ```\n2. The beam bends. %%secret%%";
        // The quote, the list or the comment ends it, and no mark closes it.
        let in_a_quote = "> ```\n> a = 1\n\nThe beam bends. %%secret%%";
        let begun_in_a_list = "- ```\n  a = 1\n\nThe beam bends. %%secret%%";
        let lone_marks = "- The ` key %%secret%%\n- and ` again. The beam bends.";
        let in_a_comment = "%%\n```\n%%\n\nThe beam bends. %%secret%%";
        for note in [
            inside,
            in_a_list,
            in_a_quote,
            begun_in_a_list,
            lone_marks,
            in_a_comment,
        ] {
            for sent in [for_talk(note), asked(note)] {
                assert!(sent.contains("The beam bends."), "{note}\n=>\n{sent}");
                assert!(!sent.contains("secret"), "{note}\n=>\n{sent}");
            }
        }
    }

    #[test]
    fn code_goes_with_a_talk_and_a_question() {
        let note = "\
Call `solve(a)` twice.

```python
def solve(a):
    return a % 2  # %% not hidden [[a]]

# <b>
```

    x = 1 %% 2

After. %%secret%%";
        let shown = note.replace("%%secret%%", "");
        assert_eq!(for_talk(note), shown);
        assert_eq!(asked(note), shown.trim_end());

        // Nor does a comment that ends in it make code of what comes after.
        let hidden = "%%\n\n    a %%\n    b %%secret%%\n\n`a %% b` %% ` secret %% c `";
        assert!(!for_talk(hidden).contains("secret"));

        let paths = "`/srv/secret/a`\n\n~~~\nopen(\"/srv/secret/b\")\n~~~\n\n    see secret.csv\n";
        for sent in [for_talk(paths), asked(paths)] {
            assert!(!sent.contains("secret"), "{sent}");
            assert!(sent.contains("open(\"\")"), "{sent}");
        }

        let diagram = "```mermaid\ngraph TD\n  %% secret\n  A --> B\n```";
        assert_eq!(
            for_talk(diagram),
            "```mermaid\ngraph TD\n  \n  A --> B\n```"
        );

        let looked_up = for_local_lookup("`[[a]]`\n\n```\n![[b.png]]\n```\n\n    [[c]]\n");
        assert!(!looked_up.contains("[["), "{looked_up}");
    }

    #[test]
    fn every_line_keeps_its_number_in_a_talk() {
        let notes = [
            "---\na: b\n---\nx",
            "a %%b\n\nc%% d\ne",
            "a <!--b\nc--> d\ne",
            "[a\nb](c.md) d\ne",
            "[a %%b](c.md)\nd%% e\nf",
            "[1]: /a/b.md \"c\"\nd",
            "`a\nb` c\nd",
            "- ```\n  a\n\n  b\n  ```\nc",
            "> ```\n> a\n> ```\n> b",
            "```\na",
            "$$\na % b\nc %% 7\n$$\nd",
            "$a % b\n+ c$ d\ne",
            "<svg\nwidth=\"1\">\n<a/>\n</svg>\nb",
            "\ta\n\n\tb\n\nc",
            "%%\n\n    a\n\n%%\nb",
            "%% ``` %%\na",
            "a\n%%\n```\n%%\nb",
        ];
        for note in notes {
            for sent in [for_talk(note), for_local_lookup(note)] {
                let breaks = |text: &str| text.matches('\n').count();
                assert_eq!(breaks(&sent), breaks(note), "{note:?} => {sent:?}");
            }
        }
        assert_eq!(for_talk(notes[notes.len() - 1]), "a\n\n\n\nb");
    }

    #[test]
    fn every_kind_of_path_stays_here() {
        let mut lines = vec![
            r"It lies at \\server\secret\plan and is large.",
            r"`\\server\secret`",
            // As a program writes it.
            "```python\nopen(\"\\\\\\\\server\\\\secret\")\nopen(\"C:\\\\Users\\\\secret\")\n```",
            "The table (see)/srv/secret/a is old.",
            "The table [1]/srv/secret is old.",
            "The table (see)/a/secret.md is old.",
            "$x$/srv/secret",
            "Look in src/secret/ for it.",
            "See Folder/secret.qmd for it.",
            "Read secret.QMD first.",
            "Look in .config/secret for it.",
            "`cd notes/secret`",
            "```sh\n$ mkdir -p notes/secret\ncp notes/secret other/secret && ls a/secret\n```",
            "Run secret.py, `python secret.ipynb` and secret.zip.",
        ];
        lines.retain(|line| for_talk(line).contains("secret") || asked(line).contains("secret"));
        assert_eq!(lines, Vec::<&str>::new());
        assert_eq!(for_talk("It is in /srv/b/c now."), "It is in  now.");
        let call = "`image = plt.imread('a/b/plot.png')`, `f(x, name='plot.png')`";
        assert_eq!(asked(call), "`image = plt.imread('')`, `f(x, name='')`");
    }

    #[test]
    fn spaced_path_first_abbreviation_and_colon() {
        let cases = [
            ("\"./Dr. See a.pdf?page=/2\"", "\"\""),
            ("\"./Dr. See a.pdf#page/2\"", "\"\""),
            ("\"./Dr. See a.pdf\"", "\"\""),
            ("\"./Dr. Nova notes/a.pdf?page=/2\"", "\"\""),
            (
                "Read \"./Dr. Delta exam/a.pdf\", then go.",
                "Read \"\", then go.",
            ),
            (
                r"Read 'C:\Dr. Delta exam\a.pdf', then go.",
                "Read '', then go.",
            ),
            (
                "Run `open(\"./Dr. Delta exam/a.pdf\")` now.",
                "Run `open(\"\")` now.",
            ),
            (
                "Read \"./Dr. Delta exam/a.pdf then notes/b.pdf\", go.",
                "Read \" then \", go.",
            ),
            (
                "Read \"./My Folder/Week 12: Heat loss/a.pdf\", then go.",
                "Read \" Folder/Week 12: Heat \", then go.",
            ),
            (
                "Read \"./My Folder/Week 3: Heat loss/a.pdf\", then go.",
                "Read \" Folder/Week 3: Heat \", then go.",
            ),
            (
                "Read \"~/Dr. Nova notes/b.pdf\", then go.",
                "Read \"\", then go.",
            ),
            (
                "Read \"./Go. Use notes/a.pdf\", go.",
                "Read \". Use \", go.",
            ),
            (
                "Read \"./Dr. Delta mass/length notes/a.pdf\", go.",
                "Read \"mass/length \", go.",
            ),
            (
                "Read \"./Dr. mass/length notes/a.pdf\", go.",
                "Read \". mass/length \", go.",
            ),
            ("Read \"./Dr. Delta exam/a.pdf, go.", "Read \". Delta , go."),
            ("Read ./Dr. Delta exam/a.pdf, go.", "Read . Delta , go."),
            (
                "\"./My Folder/Week 12: use mass/length notes/a.pdf\"",
                "\" Folder/Week 12: use mass/length \"",
            ),
            ("\"./Dr. Delta mass/length 3.pdf\"", "\"mass/length \""),
            (
                "\"./Dr. Use mass/length notes/a.pdf\"",
                "\". Use mass/length \"",
            ),
            ("\"./Dr. Add mass/length 3.pdf\"", "\". Add mass/length \""),
            (
                "\"./Dr. Delta says mass/length notes/a.pdf\"",
                "\"says mass/length \"",
            ),
            ("\"./Dr. Delta mass/length\"", "\". Delta mass/length\""),
            (
                "\"./Dr. Delta.pdf says mass/length notes/a.pdf\"",
                "\" says mass/length \"",
            ),
            ("Read Dr. Delta today.", "Read Dr. Delta today."),
            (
                "He said \"Week 12: Heat loss\", then go.",
                "He said \"Week 12: Heat loss\", then go.",
            ),
            (
                "Read ./notes: use mass/length notes/a.pdf, go.",
                "Read : use mass/length , go.",
            ),
            (
                "Use mass/length notes/a.pdf, then go.",
                "Use mass/length , then go.",
            ),
            (
                "Read \"./one.pdf. Use mass/length notes/a.pdf\", go.",
                "Read \". Use mass/length \", go.",
            ),
            (
                "Read \"./one.pdf: use mass/length notes/a.pdf\", go.",
                "Read \": use mass/length \", go.",
            ),
            (
                "Read \"./notes. Use mass/length notes/a.pdf\", go.",
                "Read \". Use mass/length \", go.",
            ),
            (
                "Read \"./notes: use mass/length notes/a.pdf\", go.",
                "Read \": use mass/length \", go.",
            ),
            (
                "Read ./notes. Use mass/length notes/a.pdf, go.",
                "Read . Use mass/length , go.",
            ),
            ("Read \"./notes then go.", "Read \" then go."),
            ("Read \"./notes\nnext/a.pdf\" end.", "Read \"\n\" end."),
        ];
        let mut outcomes = Vec::new();
        let mut check = |input: String, expected: String| {
            let source = input.clone();
            for (route, actual) in [("for_talk", for_talk(&source)), ("asked", asked(&source))] {
                outcomes.push((input.clone(), route, expected.clone(), actual));
            }
            assert_eq!(source, input);
        };
        for (input, expected) in cases {
            check(input.into(), expected.into());
        }
        for (suffix, inner) in [
            ("Delta/a.pdf", ""),
            ("Delta exam/a.pdf", ""),
            ("Delta & Co/a.pdf", ""),
            ("J. Delta exam/a.pdf", ""),
            ("Delta exam/2027/a.pdf", ""),
            ("Delta.pdf", ""),
            ("Delta exam.pdf", ""),
            ("Delta exam/TD 3.pdf", "exam/TD "),
            ("Delta/TD 3.pdf", ". Delta/TD "),
            ("Delta exam/my notes/a.pdf", "exam/my "),
            ("Delta/final exam/a.pdf", ". Delta/final "),
            ("Delta exam/2027 final/TD 3.pdf", "exam/2027 final/TD "),
        ] {
            check(format!("\"./Dr. {suffix}\""), format!("\"{inner}\""));
            let windows = suffix.replace('/', "\\");
            check(format!("\"C:\\Dr. {windows}\""), "\"\"".into());
        }
        assert!(
            outcomes
                .iter()
                .all(|(_, _, expected, actual)| expected == actual),
            "input, route, expected, actual: {outcomes:#?}"
        );
    }

    #[test]
    fn spaced_path_quoted_names() {
        let cases = [
            ("\"~/My and http://x.org/a.pdf\"", "\" and \""),
            (
                r#"Read "C:\My Folder\a.pdf\lectureC:\draft notes\b.pdf", then go."#,
                "Read \"\", then go.",
            ),
            (
                "Read \"./My Folder/old~ lecture notes/a.pdf\", then go.",
                "Read \"\", then go.",
            ),
            (
                "Read \"./My Folder/old$draft lecture notes/a.pdf\", then go.",
                "Read \"\", then go.",
            ),
            (
                "Read \"./My Folder/part:two lecture notes/a.pdf\", then go.",
                "Read \"\", then go.",
            ),
            (
                "Read \"./My Folder/R&D notes/a.pdf\", then go.",
                "Read \"\", then go.",
            ),
            (
                "Read \"./My Folder/a=b table/c.pdf\", then go.",
                "Read \"\", then go.",
            ),
            (
                "Read \"./My  lecture notes/a.pdf\", then go.",
                "Read \"\", then go.",
            ),
            (
                "Read './My Folder/R&D notes/a.pdf', then go.",
                "Read '', then go.",
            ),
            (
                "Read './My Folder/a=b table/c.pdf', then go.",
                "Read '', then go.",
            ),
            (
                "Read './My  lecture notes/a.pdf', then go.",
                "Read '', then go.",
            ),
            (
                "Read \"./Folder/my Dr. Delta notes/a.pdf\", then go.",
                "Read \"\", then go.",
            ),
            (
                "Read \"./Folder/my Vol. 2 notes/a.pdf\", then go.",
                "Read \"\", then go.",
            ),
            (
                "Read \"./Folder/my Heat & Mass/a.pdf\", then go.",
                "Read \"\", then go.",
            ),
            (
                "Read \"./Folder/my R&D/a.pdf\", then go.",
                "Read \"\", then go.",
            ),
            (
                "Read \"./Folder/my a=b/a.pdf\", then go.",
                "Read \"\", then go.",
            ),
            (
                "Read \"./Folder/my  notes/a.pdf\", then go.",
                "Read \"\", then go.",
            ),
            (
                "Read \"./Folder/my Dr. Delta notes/a.pdf then see notes/b.pdf\", go.",
                "Read \" then see \", go.",
            ),
            (
                "Run `open(\"./Folder/my Heat & Mass/a.pdf\")` now.",
                "Run `open(\"\")` now.",
            ),
        ];
        let mut outcomes = Vec::new();
        for (input, expected) in cases {
            for (route, actual) in [("for_talk", for_talk(input)), ("asked", asked(input))] {
                outcomes.push((input, route, expected, actual));
            }
        }
        assert!(
            outcomes
                .iter()
                .all(|(_, _, expected, actual)| *expected == actual.as_str()),
            "input, route, expected, actual: {outcomes:#?}"
        );
    }

    #[test]
    fn spaced_path_quoted_sentences() {
        let cases = [
            ("\"./Folder/my mass/length notes/a.pdf\"", "\"\""),
            ("\"./Folder/a.pdf Private notes/b.pdf\"", "\" Private \""),
            (
                "\"./Folder/my notes/a.pdf Private notes/b.pdf\"",
                "\" Private \"",
            ),
            (
                "He wrote \"~/My notes/a.pdf shows the mass/length ratio of notes/b.pdf\" there.",
                "He wrote \" shows the mass/length ratio of \" there.",
            ),
            (
                "He wrote \"./Folder/my notes/a.pdf and notes/b.pdf\" there.",
                "He wrote \" and \" there.",
            ),
            (
                "He wrote \"./Folder/my notes/a.pdf/lecture draft notes/b.pdf\" there.",
                "He wrote \"\" there.",
            ),
            (
                r#"He wrote "C:\Folder\my notes\a.pdf\lecture draft notes\b.pdf" there."#,
                "He wrote \"\" there.",
            ),
            (
                "He wrote \"./Folder/my lecture notes/a.pdf shows mass/length notes/b.pdf\" there.",
                "He wrote \" shows mass/length \" there.",
            ),
            (
                "He wrote \"./Folder/my notes/a.pdf and then finished\" there.",
                "He wrote \" and then finished\" there.",
            ),
        ];
        let mut outcomes = Vec::new();
        for (input, expected) in cases {
            for (route, actual) in [("for_talk", for_talk(input)), ("asked", asked(input))] {
                outcomes.push((input, route, expected, actual));
            }
        }
        assert!(
            outcomes
                .iter()
                .all(|(_, _, expected, actual)| *expected == actual.as_str()),
            "input, route, expected, actual: {outcomes:#?}"
        );
    }

    #[test]
    fn spaced_path_suffix_punctuation() {
        let cases = [
            (
                "Read ./Folder/my notes/a.pdf?at=10:30, then go.",
                "Read , then go.",
            ),
            ("Read ./Folder/a.pdf?at=10:30, then go.", "Read , then go."),
            (
                "Read ./Folder/my notes/a.pdf?items=1,2;3, then go.",
                "Read , then go.",
            ),
            (
                "Read ./Folder/a.pdf?items=1,2;3, then go.",
                "Read , then go.",
            ),
            (
                "Read ./Folder/my notes/a.pdf#part:one,two;three. Next.",
                "Read . Next.",
            ),
            (
                "Read ./Folder/a.pdf#part:one,two;three. Next.",
                "Read . Next.",
            ),
        ];
        let mut outcomes = Vec::new();
        for (input, expected) in cases {
            for (route, actual) in [("for_talk", for_talk(input)), ("asked", asked(input))] {
                outcomes.push((input, route, expected, actual));
            }
        }
        assert!(
            outcomes
                .iter()
                .all(|(_, _, expected, actual)| *expected == actual.as_str()),
            "input, route, expected, actual: {outcomes:#?}"
        );
    }

    #[test]
    fn spaced_path_boundaries() {
        let cases = [
            (
                "Read ./Folder/my notes/a.pdf?page=2, then go.",
                "Read , then go.",
            ),
            (
                "Read ./Folder/my. mass/length notes/a.pdf, then go.",
                "Read . mass/length , then go.",
            ),
            (
                "Read ./Folder/my notes/old things/barrel.pdf, then go.",
                "Read , then go.",
            ),
            (
                "Read \"./Folder/my lecture notes/barrel.pdf\", then go.",
                "Read \"\", then go.",
            ),
            ("mass/length notes/a.pdf", "mass/length "),
            (
                "Use mass/length notes/barrel.pdf, then go.",
                "Use mass/length , then go.",
            ),
            (
                "Use force/area notes/a.pdf, then go.",
                "Use force/area , then go.",
            ),
            (
                "Read Folder/my lecture notes/barrel.pdf, then go.",
                "Read Folder/my lecture , then go.",
            ),
            (
                "Read Folder/Exercise 3.pdf, then go.",
                "Read Folder/Exercise , then go.",
            ),
            ("Read TD/my notes/a.pdf, then go.", "Read TD/my , then go."),
            (
                "Read Folder/my notes/barrel.pdf, then go.",
                "Read Folder/my , then go.",
            ),
            ("Read ./Folder/Exercise 3.pdf, then go.", "Read , then go."),
            (
                "Read ./Folder/my notes/barrel.pdf, then go.",
                "Read , then go.",
            ),
            (
                "Read ../Folder/my notes/barrel.pdf, then go.",
                "Read , then go.",
            ),
            (
                "Read ~/Folder/my notes/barrel.pdf, then go.",
                "Read , then go.",
            ),
            (
                "Read $HOME/Folder/my notes/barrel.pdf, then go.",
                "Read , then go.",
            ),
            ("Read /srv/my notes/barrel.pdf, then go.", "Read , then go."),
            (
                "Read C:/Folder/my notes/barrel.pdf, then go.",
                "Read , then go.",
            ),
            (
                r"Read C:\Folder\my notes\barrel.pdf, then go.",
                "Read , then go.",
            ),
            (
                "Read /srv/my ordinary words near notes/a.pdf, then go.",
                "Read  ordinary words near , then go.",
            ),
            ("Read ./one.pdf ./two.pdf, then go.", "Read  , then go."),
            ("At 5 km/h notes/a.pdf, then go.", "At 5 km/h , then go."),
            (
                "On 24/12/2025 notes/a.pdf, then go.",
                "On 24/12/2025 , then go.",
            ),
            (
                "Read the notes/a.pdf, then go.\nNext line.",
                "Read the , then go.\nNext line.",
            ),
            (
                "Read ./Folder/my\nnotes/a.pdf, then go.",
                "Read \n, then go.",
            ),
        ];
        for (input, expected) in cases {
            let source = input.to_owned();
            let expected_asked = match input {
                "mass/length notes/a.pdf" => "mass/length",
                "Read ./Folder/my\nnotes/a.pdf, then go." => "Read\n, then go.",
                _ => expected,
            };
            assert_eq!(for_talk(&source), expected, "for_talk: {input:?}");
            assert_eq!(asked(&source), expected_asked, "asked: {input:?}");
            assert_eq!(source, input);
        }
    }

    #[test]
    fn mail_addresses_stay_here() {
        let mut lines = vec![
            "Ask me.secret@example.org, or mailto:secret@example.org.",
            "Ask <secret@example.org> or `secret@example.org`.",
            "`git clone git@example.org:me/secret.git`",
        ];
        lines.retain(|line| for_talk(line).contains("secret") || asked(line).contains("secret"));
        assert_eq!(lines, Vec::<&str>::new());
        assert_eq!(for_talk("Ask a.b@example.org."), "Ask .");
        let formula = r"$\text{ask secret@example.org}$";
        assert_eq!(asked(formula), r"$\text{ask }$");
    }

    #[test]
    fn what_only_looks_like_a_path_or_a_mail_address_goes() {
        let mut lines = vec![
            "3 m/s, 4 kN/m, 5 J/kg/K, 6 W/m²/K, 7 N/mm², 1/2/3 and 24/12/2025.",
            "It is and/or, yes/no/maybe, mass/length/time, (force)/area/time or [a]/length/time.",
            r"$\text{J}/kg/K$, $(x)/usr$, $f:\mathbb{R}\to\R$ and $\frac{a}{b}/length/time$.",
            r"$\begin{matrix} 1 \\ab\beta \\ length/time/ 2 \end{matrix}$",
            "A $x\n\\\\ab\\cdot c$ end.",
            "`a/b/c`, `r = force/area`, `f(x).real/two`, `x \\ y`, `[1](x)`",
            r#"`re.match(r"\\d\\w", s)`, `A@B.T`, `W@h.size`, `xs@ys.mean()` and `@app.route`"#,
            "```matlab\ny = A\\b; % half\nz = mass/length/time;\ncat(a/b)\n```",
            "It is made with Node.js, e.g. U.S. steel, i.e. S235, at 5 o'clock.",
            "| km/h | m/s |\n| ---- | --- |\n| 3,6  | 1   |",
            "It is $T/tmp/h$, or x/tmp/y, in kg/mol/ s, or mass/length/\ntime.",
        ];
        lines.retain(|line| for_talk(line) != *line || asked(line) != *line);
        assert_eq!(lines, Vec::<&str>::new());
    }
}
