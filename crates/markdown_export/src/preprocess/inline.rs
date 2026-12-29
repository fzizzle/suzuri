//! Rewrites inline syntax for Pandoc: citations, strikethrough, media embeds, wikilinks,
//! image widths, tags, and escaping.

use std::collections::HashSet;
use std::ops::Range;
use std::path::Path;

use markdown_live_preview::{brackets_on_paper, words_on_paper};

use super::literals::{ASIDE, PICTURE, put_back, stand_in};
use super::{Picture, State};

/// Rewrites the inline constructs Pandoc would misread.
pub(super) fn convert_inline(
    segment: &str,
    directory: Option<&Path>,
    aside: &mut Vec<String>,
    state: &mut State,
) -> String {
    let with_embeds = convert_media_embeds(segment, aside, state);
    let with_links = convert_wikilinks(&with_embeds);
    let with_images = convert_image_widths(&with_links, directory, aside, state);
    let with_strikes = double_single_tildes(&with_images);
    let with_citations = escape_unknown_citations(&with_strikes, state.citation_keys);
    escape_tags(&with_citations)
}

/// Escapes the `@` of every citation key the library does not hold. Pandoc
/// would render one as "(key?)", or with no library at all hand Typst a
/// reference to a missing label, which fails the PDF. The preview leaves an
/// unresolved key as the text it is. The boundaries are the preview's: a key
/// starts at the line's start or after whitespace, `;`, `-`, `[`, code or a
/// formula, which leaves an email's `@` alone.
fn escape_unknown_citations(segment: &str, citation_keys: &HashSet<String>) -> String {
    if !segment.contains('@') {
        return segment.to_string();
    }
    let urls = bare_urls(segment);
    let mut output = String::with_capacity(segment.len());
    let mut copied = 0;
    for (at, _) in segment.match_indices('@') {
        let boundary = segment[..at].chars().last().is_none_or(|character| {
            character.is_whitespace()
                || matches!(character, ';' | '-' | '[')
                || character == ASIDE.1
        });
        if !boundary || urls.iter().any(|span| span.contains(&at)) {
            continue;
        }
        let key = citation_key(&segment[at + 1..]);
        if key.is_empty() || citation_keys.contains(key) {
            continue;
        }
        output.push_str(&segment[copied..at]);
        output.push('\\');
        copied = at;
    }
    output.push_str(&segment[copied..]);
    output
}

/// The citation key at the start of `text`, by the preview's rules: internal
/// punctuation is allowed, but a key starts and ends with a letter, digit,
/// or underscore.
fn citation_key(text: &str) -> &str {
    let is_word = |character: char| character.is_ascii_alphanumeric() || character == '_';
    if !text.chars().next().is_some_and(is_word) {
        return "";
    }
    let length = text
        .find(|character: char| !(is_word(character) || ":.#$%&-+?<>~/".contains(character)))
        .unwrap_or(text.len());
    text[..length].trim_end_matches(|character: char| !is_word(character))
}

/// The keys of a BibTeX library, from each `@type{key,` entry head.
pub fn bibliography_keys(library: &str) -> HashSet<String> {
    library
        .split('@')
        .skip(1)
        .filter_map(|entry| {
            let (entry_type, rest) = entry.split_once('{')?;
            let entry_type = entry_type.trim().to_ascii_lowercase();
            if matches!(entry_type.as_str(), "comment" | "string" | "preamble")
                || !entry_type
                    .chars()
                    .all(|character| character.is_ascii_alphabetic())
            {
                return None;
            }
            let (key, _) = rest.split_once(',')?;
            let key = key.trim();
            (!key.is_empty() && !key.contains(char::is_whitespace)).then(|| key.to_string())
        })
        .collect()
}

/// The preview strikes through `~text~` as well as `~~text~~`, but Pandoc
/// strikes only the double form and reads the single one as a subscript.
/// Doubling a single tilde only where it pairs up leaves a lone `~5` and a
/// URL's `/~user` alone.
fn double_single_tildes(segment: &str) -> String {
    if !segment.contains('~') {
        return segment.to_string();
    }
    let characters: Vec<(usize, char)> = segment.char_indices().collect();
    let character_at = |index: usize| characters.get(index).map(|&(_, character)| character);
    let urls = bare_urls(segment);
    let is_single_tilde = |index: usize| {
        character_at(index) == Some('~')
            && index
                .checked_sub(1)
                .is_none_or(|previous| character_at(previous) != Some('~'))
            && character_at(index + 1) != Some('~')
            && !urls.iter().any(|span| span.contains(&characters[index].0))
    };

    let mut doubled = Vec::new();
    let mut opener: Option<usize> = None;
    for index in 0..characters.len() {
        if !is_single_tilde(index) {
            continue;
        }
        let before = index
            .checked_sub(1)
            .and_then(|previous| character_at(previous));
        let after = character_at(index + 1);
        match opener {
            Some(open) if before.is_some_and(|character| !character.is_whitespace()) => {
                doubled.push(open);
                doubled.push(index);
                opener = None;
            }
            _ => {
                if after.is_some_and(|character| !character.is_whitespace()) && before != Some('/')
                {
                    opener = Some(index);
                }
            }
        }
    }

    let mut output = String::with_capacity(segment.len() + doubled.len());
    for (index, &(_, character)) in characters.iter().enumerate() {
        output.push(character);
        if doubled.contains(&index) {
            output.push('~');
        }
    }
    output
}

/// The web addresses, which a rewrite of tildes and citations must not touch.
fn bare_urls(segment: &str) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    let mut word_start = 0;
    for (index, character) in segment.char_indices().chain([(segment.len(), ' ')]) {
        if character.is_whitespace() {
            let word = &segment[word_start..index];
            if word.contains("://") || word.starts_with("www.") {
                spans.push(word_start..index);
            }
            word_start = index + character.len_utf8();
        }
    }
    spans
}

/// `![[photo.png]]` and `![[photo.png|320]]` become ordinary image syntax.
/// Non-image attachments become links, because Pandoc would otherwise emit an
/// image element pointing at a video.
fn convert_media_embeds(segment: &str, aside: &mut Vec<String>, state: &mut State) -> String {
    rewrite_brackets(segment, "![[", |inner| {
        let (target, alias) = split_embed_alias(inner);
        if target.is_empty() {
            return None;
        }
        if !is_media(target) {
            // A note embedded mid-sentence is a reference, not a splice.
            state.missing_embeds.push(super::MissingEmbed {
                label: target.to_string(),
                part: None,
            });
            return Some(escape_text(target));
        }
        // Dollar signs in the name of a file are no formula. The name is then kept from the
        // rewrites that follow.
        let encoded = stand_in(encode_target(&put_back(target, aside)), aside);
        if is_image(target) {
            Some(
                match alias.and_then(|words| parse_width(&words_on_paper(words))) {
                    Some(width) => format!("![]({encoded}){{width={width}}}"),
                    None => format!("![]({encoded})"),
                },
            )
        } else {
            let label = alias.unwrap_or(target);
            Some(format!("[{}]({encoded})", escape_text(label)))
        }
    })
}

/// `[[Note]]`, `[[Note|alias]]`, and `[[Note#Heading]]` become plain text.
///
/// A wikilink points at a note in the vault, and the vault does not travel
/// with the exported file. Emitting a link to a `.md` that will not be beside
/// the output produces a reference that is dead everywhere it is opened, so
/// the display text alone is the honest rendering.
fn convert_wikilinks(segment: &str) -> String {
    rewrite_brackets(segment, "[[", |inner| {
        let (target, alias) = split_embed_alias(inner);
        let text = match alias {
            Some(alias) if !alias.trim().is_empty() => alias.trim(),
            _ => split_section(target).0,
        };
        let text = if text.is_empty() { target } else { text };
        (!text.is_empty()).then(|| escape_text(text))
    })
}

/// Rewrites every `opener … ]]` run through `replace`, leaving the text alone
/// where `replace` declines.
fn rewrite_brackets(
    segment: &str,
    opener: &str,
    mut replace: impl FnMut(&str) -> Option<String>,
) -> String {
    let mut output = String::with_capacity(segment.len());
    let mut rest = segment;
    while let Some(start) = rest.find(opener) {
        // `![[x]]` also contains `[[x]]`; when scanning for the plain form,
        // leave the image form to its own pass.
        if opener == "[[" && rest[..start].ends_with('!') {
            let consumed = start + opener.len();
            output.push_str(&rest[..consumed]);
            rest = &rest[consumed..];
            continue;
        }
        let after = &rest[start + opener.len()..];
        let Some(end) = after.find("]]") else {
            break;
        };
        let inner = &after[..end];
        if inner.contains("[[") {
            let consumed = start + opener.len();
            output.push_str(&rest[..consumed]);
            rest = &rest[consumed..];
            continue;
        }
        match replace(inner) {
            Some(replacement) => {
                output.push_str(&rest[..start]);
                output.push_str(&replacement);
            }
            None => {
                output.push_str(&rest[..start + opener.len() + end + 2]);
            }
        }
        rest = &after[end + 2..];
    }
    output.push_str(rest);
    output
}

/// Obsidian's `![alt|640](path)` width syntax, which Pandoc reads as part of
/// the alt text, becomes Pandoc's own `{width=640}` attribute. Local `.svg`
/// pictures are also recorded so print and document exports can adapt them for
/// white paper.
fn convert_image_widths(
    segment: &str,
    directory: Option<&Path>,
    aside: &[String],
    state: &mut State,
) -> String {
    let mut output = String::with_capacity(segment.len());
    let mut rest = segment;
    while let Some(start) = rest.find("![") {
        let after = &rest[start + 2..];
        let Some(close) = after.find(']') else {
            break;
        };
        let alt = &after[..close];
        let remainder = &after[close + 1..];
        if !remainder.starts_with('(') {
            output.push_str(&rest[..start + 2]);
            rest = after;
            continue;
        }
        let Some(paren) = remainder.find(')') else {
            break;
        };
        let written = &remainder[1..paren];
        let destination = put_back(written, aside);
        let (path_part, _) = split_destination(&destination);
        let is_svg = extension_of(path_part).as_deref() == Some("svg");
        // Such a picture can stand for a diagram that plays, beside it.
        let alt = if is_svg {
            brackets_on_paper(alt)
        } else {
            alt.to_string()
        };
        output.push_str(&rest[..start]);
        let named = if is_svg && is_local_destination(path_part) {
            let stands_in = format!("{}{}{}", PICTURE.0, state.pictures.len() + 1, PICTURE.1);
            state.pictures.push(Picture {
                directory: directory.map(Path::to_path_buf),
                destination,
                stands_in: stands_in.clone(),
            });
            stands_in
        } else {
            written.to_string()
        };
        let image = match alt
            .rsplit_once('|')
            .and_then(|(text, width)| parse_width(width).map(|width| (text.to_string(), width)))
        {
            Some((text, width)) => format!("![{text}]({named}){{width={width}}}"),
            None => format!("![{alt}]({named})"),
        };
        output.push_str(&image);
        rest = &remainder[paren + 1..];
    }
    output.push_str(rest);
    output
}

/// Splits a markdown link destination into its raw path/URL part (without
/// angle brackets) and any trailing title suffix.
pub(crate) fn split_destination(destination: &str) -> (&str, &str) {
    let trimmed = destination.trim();
    if let Some(after_open) = trimmed.strip_prefix('<')
        && let Some(close) = after_open.find('>')
    {
        return (&after_open[..close], &after_open[close + 1..]);
    }
    match trimmed.find(|c: char| c.is_ascii_whitespace()) {
        Some(pos) => (&trimmed[..pos], &trimmed[pos..]),
        None => (trimmed, ""),
    }
}

fn is_local_destination(path_part: &str) -> bool {
    let path_part = path_part.trim();
    if path_part.is_empty() {
        return false;
    }
    // Reject URI schemes such as `http:`, `https:`, `data:`, `file:` (length >= 2
    // so Windows drive prefixes like `C:\` are not mistaken for a scheme).
    if let Some(colon) = path_part.as_bytes().iter().position(|&b| b == b':') {
        let prefix = &path_part.as_bytes()[..colon];
        if prefix.len() >= 2
            && prefix[0].is_ascii_alphabetic()
            && prefix
                .iter()
                .all(|&b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
        {
            return false;
        }
    }
    true
}

/// Escapes `#tag` so Pandoc reads it as text.
///
/// Without this a tag opening a line is a heading in every markdown dialect
/// that does not require a space after the hash, which silently promotes a
/// filing label into a section title.
fn escape_tags(segment: &str) -> String {
    let mut output = String::with_capacity(segment.len());
    let bytes = segment.as_bytes();
    let mut index = 0;
    while index < segment.len() {
        let character = segment[index..].chars().next().unwrap_or('#');
        if character != '#' {
            output.push(character);
            index += character.len_utf8();
            continue;
        }
        let preceded_by_text = index > 0
            && !matches!(
                bytes.get(index - 1),
                Some(b' ') | Some(b'\t') | Some(b'(') | Some(b'[')
            );
        let tail = &segment[index + 1..];
        if preceded_by_text || !is_tag_body(tail) {
            output.push('#');
            index += 1;
            continue;
        }
        output.push_str("\\#");
        index += 1;
    }
    output
}

/// Whether what follows a `#` reads as a tag: at least one letter, and only
/// characters a tag may contain. A bare `#1` is an issue number, not a tag.
fn is_tag_body(tail: &str) -> bool {
    let name: String = tail
        .chars()
        .take_while(|&character| {
            character.is_alphanumeric() || matches!(character, '_' | '-' | '/')
        })
        .collect();
    !name.is_empty() && name.chars().any(char::is_alphabetic)
}

pub(super) fn split_embed_alias(inner: &str) -> (&str, Option<&str>) {
    match inner.split_once('|') {
        Some((target, alias)) => (target.trim(), Some(alias)),
        None => (inner.trim(), None),
    }
}

pub(super) fn split_section(target: &str) -> (&str, Option<&str>) {
    match target.split_once('#') {
        Some((note, section)) => (note.trim(), Some(section.trim())),
        None => (target.trim(), None),
    }
}

fn parse_width(value: &str) -> Option<u32> {
    let value = value.trim();
    (!value.is_empty() && value.chars().all(|c| c.is_ascii_digit()))
        .then(|| value.parse().ok())
        .flatten()
}

const IMAGE_EXTENSIONS: &[&str] = &["avif", "bmp", "gif", "jpeg", "jpg", "png", "svg", "webp"];

const OTHER_MEDIA_EXTENSIONS: &[&str] = &[
    "3gp", "flac", "m4a", "mkv", "mov", "mp3", "mp4", "ogg", "ogv", "pdf", "wav", "webm",
];

fn extension_of(target: &str) -> Option<String> {
    Path::new(target.split('#').next().unwrap_or(target))
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
}

fn is_image(target: &str) -> bool {
    extension_of(target).is_some_and(|extension| IMAGE_EXTENSIONS.contains(&extension.as_str()))
}

pub(super) fn is_media(target: &str) -> bool {
    extension_of(target).is_some_and(|extension| {
        IMAGE_EXTENSIONS.contains(&extension.as_str())
            || OTHER_MEDIA_EXTENSIONS.contains(&extension.as_str())
    })
}

/// Percent-encodes the characters that would end a markdown destination early.
fn encode_target(target: &str) -> String {
    target
        .replace('%', "%25")
        .replace(' ', "%20")
        .replace('(', "%28")
        .replace(')', "%29")
}

/// Escapes the markdown punctuation in text that came from a link label or a
/// note name, so a note called `A *starred* idea` does not turn into emphasis.
pub(crate) fn escape_text(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for character in text.chars() {
        if matches!(
            character,
            '*' | '_' | '[' | ']' | '`' | '#' | '<' | '>' | '\\' | '~'
        ) {
            output.push('\\');
        }
        output.push(character);
    }
    output
}
