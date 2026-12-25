//! Small CSS stylesheet and declaration reader for SVG `<style>` and `style=`.
//!
//! Handles comments, strings, nested brackets and braces, `@media` queries,
//! and custom properties (`--*`) without losing neighbouring declarations.

use crate::PageColors;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Declaration {
    pub(crate) name: String,
    pub(crate) value: String,
    pub(crate) important: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct RawRule {
    pub(crate) selectors: Vec<String>,
    pub(crate) declarations: Vec<Declaration>,
}

/// Parses a `<style>` body into rules, keeping `@media` blocks that match `page`
/// in their original order and dropping every other `@` rule.
pub(crate) fn parse_stylesheet(css: &str, page: &PageColors) -> Vec<RawRule> {
    let mut rules = Vec::new();
    parse_rules_into(css, page, &mut rules);
    rules
}

fn parse_rules_into(css: &str, page: &PageColors, out: &mut Vec<RawRule>) {
    let bytes = css.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        i = skip_ws_and_comments(css, i);
        if i >= bytes.len() {
            break;
        }

        if bytes[i] == b'@' {
            let at_start = i + 1;
            let at_end = scan_ident_end(bytes, at_start);
            let keyword = css[at_start..at_end].to_ascii_lowercase();
            let prelude_start = at_end;
            let (prelude_end, delim) = scan_until_top_level(css, prelude_start, b'{', Some(b';'));
            let prelude = &css[prelude_start..prelude_end];
            if delim == Some(b'{') {
                let (block, next) = read_balanced_block(css, prelude_end);
                i = next;
                if keyword == "media" && eval_media_query_list(prelude, page) {
                    parse_rules_into(block, page, out);
                }
            } else {
                i = if delim.is_some() {
                    prelude_end + 1
                } else {
                    prelude_end
                };
            }
            continue;
        }

        if bytes[i] == b'}' {
            i += 1;
            continue;
        }

        let sel_start = i;
        let (sel_end, delim) = scan_until_top_level(css, sel_start, b'{', None);
        if delim != Some(b'{') {
            break;
        }
        let raw_selector_list = &css[sel_start..sel_end];
        let (block, next) = read_balanced_block(css, sel_end);
        i = next;

        let declarations = parse_declarations(block);
        if declarations.is_empty() {
            continue;
        }

        let selectors: Vec<String> = split_top_level(raw_selector_list, b',')
            .into_iter()
            .filter_map(|sel| {
                let cleaned = strip_comments(sel);
                let trimmed = cleaned.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    Some(rewrite_root_selector(trimmed))
                }
            })
            .collect();

        if !selectors.is_empty() {
            out.push(RawRule {
                selectors,
                declarations,
            });
        }
    }
}

/// Parses a CSS declaration list (from a rule body or a `style=` attribute).
/// One unreadable declaration loses only itself.
pub(crate) fn parse_declarations(input: &str) -> Vec<Declaration> {
    let mut out = Vec::new();
    for part in split_top_level(input, b';') {
        if let Some(decl) = parse_one_declaration(part) {
            out.push(decl);
        }
    }
    out
}

fn parse_one_declaration(raw: &str) -> Option<Declaration> {
    let cleaned = strip_comments(raw);
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return None;
    }

    let colon = find_top_level_byte(trimmed, b':')?;
    let raw_name = trimmed[..colon].trim();
    let raw_value = trimmed[colon + 1..].trim();

    let name = if raw_name.starts_with("--") {
        if raw_name.len() <= 2
            || raw_name.bytes().any(|b| {
                b.is_ascii_whitespace()
                    || b.is_ascii_control()
                    || matches!(b, b'{' | b'}' | b';' | b':')
            })
        {
            return None;
        }
        raw_name.to_string()
    } else {
        if raw_name.is_empty()
            || !raw_name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return None;
        }
        raw_name.to_ascii_lowercase()
    };

    let (value_part, important) = strip_important(raw_value);
    let value = value_part.trim();
    if value.is_empty() && !name.starts_with("--") {
        return None;
    }
    if !has_balanced_delimiters(value) {
        return None;
    }

    Some(Declaration {
        name,
        value: value.to_string(),
        important,
    })
}

fn strip_important(value: &str) -> (&str, bool) {
    let trimmed = value.trim_end();
    if trimmed.len() >= 9 {
        let split = trimmed.len() - 9;
        if trimmed.is_char_boundary(split) && trimmed[split..].eq_ignore_ascii_case("important") {
            let before = trimmed[..split].trim_end();
            if let Some(rest) = before.strip_suffix('!') {
                return (rest.trim_end(), true);
            }
        }
    }
    (trimmed, false)
}

fn has_balanced_delimiters(input: &str) -> bool {
    let bytes = input.as_bytes();
    let mut stack = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' => {
                let Some(next) = skip_string(bytes, i) else {
                    return false;
                };
                i = next;
                continue;
            }
            b'(' => stack.push(b')'),
            b'[' => stack.push(b']'),
            b'{' => stack.push(b'}'),
            b')' | b']' | b'}' => {
                if stack.pop() != Some(bytes[i]) {
                    return false;
                }
            }
            _ => {}
        }
        i += 1;
    }
    stack.is_empty()
}

/// Evaluates a `@media` query list. Understands `prefers-color-scheme: light|dark`,
/// `screen`, `print`, `all`, `not`, `and`, and commas. Anything else is false.
pub(crate) fn eval_media_query_list(prelude: &str, page: &PageColors) -> bool {
    let cleaned = strip_comments(prelude);
    split_top_level(&cleaned, b',')
        .into_iter()
        .any(|query| eval_media_query(query.trim(), page))
}

fn eval_media_query(query: &str, page: &PageColors) -> bool {
    if query.is_empty() {
        return false;
    }

    let mut rest = query;
    let mut negated = false;
    if let Some(after_not) = strip_leading_keyword(rest, "not") {
        negated = true;
        rest = after_not;
    }

    let terms = match split_media_and_terms(rest) {
        Some(terms) if !terms.is_empty() => terms,
        _ => return false,
    };

    let mut result = true;
    for (idx, term) in terms.into_iter().enumerate() {
        let val = eval_media_term(term, idx == 0, page);
        match val {
            Some(b) => result &= b,
            None => return false,
        }
    }

    if negated { !result } else { result }
}

fn eval_media_term(term: &str, allow_type: bool, page: &PageColors) -> Option<bool> {
    let term = term.trim();
    if term.starts_with('(') && term.ends_with(')') {
        let inner = term[1..term.len() - 1].trim();
        let colon = find_top_level_byte(inner, b':')?;
        let feature = inner[..colon].trim();
        let value = inner[colon + 1..].trim();
        if feature.eq_ignore_ascii_case("prefers-color-scheme") {
            if value.eq_ignore_ascii_case("dark") {
                return Some(page.is_dark());
            } else if value.eq_ignore_ascii_case("light") {
                return Some(!page.is_dark());
            }
        }
        return None;
    }

    if allow_type {
        if term.eq_ignore_ascii_case("all") {
            return Some(true);
        }
        if term.eq_ignore_ascii_case("screen") {
            return Some(!page.is_print);
        }
        if term.eq_ignore_ascii_case("print") {
            return Some(page.is_print);
        }
    }

    None
}

fn strip_leading_keyword<'a>(input: &'a str, kw: &str) -> Option<&'a str> {
    let trimmed = input.trim_start();
    if trimmed.len() <= kw.len() {
        return None;
    }
    if !trimmed.is_char_boundary(kw.len()) {
        return None;
    }
    if !trimmed[..kw.len()].eq_ignore_ascii_case(kw) {
        return None;
    }
    let next = trimmed.as_bytes()[kw.len()];
    if next.is_ascii_whitespace() || next == b'(' {
        Some(trimmed[kw.len()..].trim_start())
    } else {
        None
    }
}

fn split_media_and_terms(input: &str) -> Option<Vec<&str>> {
    let bytes = input.as_bytes();
    let mut terms = Vec::new();
    let mut i = 0;

    loop {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }

        let start = i;
        if bytes[i] == b'(' {
            let mut depth = 0usize;
            while i < bytes.len() {
                match bytes[i] {
                    b'(' => depth += 1,
                    b')' => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            i += 1;
                            break;
                        }
                    }
                    b'"' | b'\'' => {
                        i = skip_string(bytes, i)?;
                        continue;
                    }
                    _ => {}
                }
                i += 1;
            }
            if depth != 0 {
                return None;
            }
            terms.push(&input[start..i]);
        } else {
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'(' {
                i += 1;
            }
            terms.push(&input[start..i]);
        }

        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }

        let rest = &input[i..];
        if let Some(after_and) = strip_leading_keyword(rest, "and") {
            let consumed = rest.len() - after_and.len();
            i += consumed;
            if i >= bytes.len() {
                return None;
            }
        } else {
            return None;
        }
    }

    Some(terms)
}

/// Replaces `:root` pseudo-classes with `svg` (or drops `:root` when already
/// attached to an element name such as `svg:root`).
fn rewrite_root_selector(selector: &str) -> String {
    let bytes = selector.as_bytes();
    let mut out = String::with_capacity(selector.len());
    let mut i = 0;
    while i < bytes.len() {
        if matches!(bytes[i], b'"' | b'\'') {
            let start = i;
            i = skip_string(bytes, i).unwrap_or(bytes.len());
            out.push_str(&selector[start..i]);
            continue;
        }
        if bytes[i] == b':'
            && i + 5 <= bytes.len()
            && selector[i..i + 5].eq_ignore_ascii_case(":root")
        {
            let after_ok = i + 5 == bytes.len() || !is_ident_char(bytes[i + 5]);
            if after_ok {
                let preceded_by_ident = i > 0 && is_ident_char(bytes[i - 1]);
                if !preceded_by_ident {
                    out.push_str("svg");
                }
                i += 5;
                continue;
            }
        }
        let ch = selector[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn is_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

fn scan_ident_end(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && is_ident_char(bytes[i]) {
        i += 1;
    }
    i
}

fn skip_ws_and_comments(input: &str, mut i: usize) -> usize {
    let bytes = input.as_bytes();
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
        } else if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i = skip_comment(bytes, i);
        } else {
            break;
        }
    }
    i
}

fn skip_comment(bytes: &[u8], start: usize) -> usize {
    let mut i = start + 2;
    while i + 1 < bytes.len() {
        if bytes[i] == b'*' && bytes[i + 1] == b'/' {
            return i + 2;
        }
        i += 1;
    }
    bytes.len()
}

fn skip_string(bytes: &[u8], start: usize) -> Option<usize> {
    let quote = bytes[start];
    let mut i = start + 1;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i = (i + 2).min(bytes.len());
            continue;
        }
        if bytes[i] == quote {
            return Some(i + 1);
        }
        i += 1;
    }
    None
}

fn strip_comments(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    let mut last = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' => {
                i = skip_string(bytes, i).unwrap_or(bytes.len());
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'*' => {
                out.push_str(&input[last..i]);
                i = skip_comment(bytes, i);
                last = i;
            }
            _ => i += 1,
        }
    }
    out.push_str(&input[last..]);
    out
}

fn scan_until_top_level(
    input: &str,
    start: usize,
    stop_a: u8,
    stop_b: Option<u8>,
) -> (usize, Option<u8>) {
    let bytes = input.as_bytes();
    let mut i = start;
    let mut paren = 0usize;
    let mut bracket = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        match b {
            b'"' | b'\'' => {
                i = skip_string(bytes, i).unwrap_or(bytes.len());
                continue;
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'*' => {
                i = skip_comment(bytes, i);
                continue;
            }
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            _ if paren == 0 && bracket == 0 => {
                if b == stop_a {
                    return (i, Some(stop_a));
                }
                if Some(b) == stop_b {
                    return (i, stop_b);
                }
            }
            _ => {}
        }
        i += 1;
    }

    (bytes.len(), None)
}

/// Reads the inside of `{ ... }` starting at `open_brace`, returning `(inner, next_index)`.
fn read_balanced_block(input: &str, open_brace: usize) -> (&str, usize) {
    let bytes = input.as_bytes();
    let mut depth = 0usize;
    let mut i = open_brace;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' => {
                i = skip_string(bytes, i).unwrap_or(bytes.len());
                continue;
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'*' => {
                i = skip_comment(bytes, i);
                continue;
            }
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return (&input[open_brace + 1..i], i + 1);
                }
            }
            _ => {}
        }
        i += 1;
    }
    (&input[open_brace + 1..], bytes.len())
}

fn split_top_level(input: &str, sep: u8) -> Vec<&str> {
    let bytes = input.as_bytes();
    let mut parts = Vec::new();
    let mut start = 0;
    let mut i = 0;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        match b {
            b'"' | b'\'' => {
                i = skip_string(bytes, i).unwrap_or(bytes.len());
                continue;
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'*' => {
                i = skip_comment(bytes, i);
                continue;
            }
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b'{' => brace += 1,
            b'}' => brace = brace.saturating_sub(1),
            _ if b == sep && paren == 0 && bracket == 0 && brace == 0 => {
                parts.push(&input[start..i]);
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    parts.push(&input[start..]);
    parts
}

fn find_top_level_byte(input: &str, needle: u8) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut i = 0;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        match b {
            b'"' | b'\'' => {
                i = skip_string(bytes, i).unwrap_or(bytes.len());
                continue;
            }
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b'{' => brace += 1,
            b'}' => brace = brace.saturating_sub(1),
            _ if b == needle && paren == 0 && bracket == 0 && brace == 0 => {
                return Some(i);
            }
            _ => {}
        }
        i += 1;
    }
    None
}
