//! Rewrites Suzuri's markdown into the dialect Pandoc reads.
//!
//! The preview understands a set of Obsidian extensions Pandoc has never heard
//! of, and handed the source unchanged Pandoc does not merely ignore them: a
//! wikilink survives as literal bracket text, a callout flattens into an
//! unmarked quote, and a tag sitting at the start of a line can be read as a
//! heading. This module is the translation pass that runs before the converter
//! sees the document.
//!
//! Two syntaxes are deliberately left alone. Pandoc citations (`[@key]`) are
//! Pandoc's own, which is the reason Suzuri writes them in the first place, and
//! `==highlights==` are handled by enabling Pandoc's `mark` extension rather
//! than by rewriting them here.
//!
//! Transclusions are the one transform that reads other files: `![[Note]]` is
//! replaced by that note's text, recursively, so a paper assembled from section
//! notes exports as one document. Everything else is a local rewrite.
//!
//! What the preview hides, comments and block ids, is gone before any of this
//! runs (see [`Note`]), so nothing in a comment is embedded, cited or reported.
//!
//! No rewrite changes code or a formula, because none sees one: [`set_aside`]
//! takes them out of the text first.

mod embeds;
mod inline;
mod literals;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};

use markdown_live_preview::ExportedPage;

use crate::note::Note;

pub(crate) use embeds::note_embed_alone;
use embeds::{expand_embed, place_drawing};
pub use inline::bibliography_keys;
use inline::convert_inline;
pub(crate) use inline::{escape_text, split_destination};
pub(crate) use literals::{STAND_INS, bracket_math, closes_fence, opens_fence};
use literals::{put_back, set_aside};

/// The notes an export can resolve `[[...]]` and `![[...]]` against.
///
/// This is a trait rather than a concrete index so the pass can be tested
/// against notes held in memory: the real implementation walks the project's
/// worktrees, which needs an `App` the transform itself has no business
/// holding.
pub trait Vault {
    /// The note `target` names, resolved the way the preview resolves it.
    /// `source_directory` is the folder of the note doing the linking, which
    /// breaks ties in favor of a sibling.
    fn resolve(&self, target: &str, source_directory: Option<&Path>) -> Option<PathBuf>;

    /// The contents of a note previously returned by [`Vault::resolve`].
    fn read(&self, path: &Path) -> Option<String>;
}

/// Why a Quarto note is neither exported nor taken into an export.
pub const QUARTO_WAITS: &str = "Quarto notes can’t be exported yet";

#[derive(Clone, Debug, PartialEq)]
pub struct MissingEmbed {
    pub label: String,
    pub part: Option<&'static str>,
}

/// The result of rewriting one document.
pub struct Preprocessed {
    /// Markdown in Pandoc's dialect.
    pub text: String,
    /// Embed targets that are not in the output, a Quarto note with the reason, in the order
    /// they appeared. The export still succeeds; these are reported so the
    /// user learns which sections are missing from the output rather than
    /// discovering the hole themselves.
    pub missing_embeds: Vec<MissingEmbed>,
    pub drawings: Vec<Drawing>,
    pub pictures: Vec<Picture>,
}

/// A local SVG picture named in the text, adapted for white paper when staged.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    /// The folder of the note that shows it.
    pub directory: Option<PathBuf>,
    /// The destination inside `(...)` as written in markdown.
    pub destination: String,
    /// What the text holds there until the picture is staged.
    pub stands_in: String,
}

/// Stands in the text for the drawing of a page with a slider. The page is
/// only read once the export runs in the background.
#[derive(Clone, Debug, PartialEq)]
pub struct Drawing {
    pub page: ExportedPage,
    /// The folder of the note that shows it.
    pub directory: Option<PathBuf>,
    /// What the SVG has to be called.
    pub file_name: String,
    /// The image in the text, for when the page has no drawing.
    pub image: String,
}

/// Rewrites `text` for Pandoc. `source_directory` is the folder holding the
/// document, used to resolve relative embeds, and `citation_keys` the keys
/// Pandoc can cite.
pub fn preprocess(
    text: &str,
    source_directory: Option<&Path>,
    vault: &dyn Vault,
    citation_keys: &HashSet<String>,
) -> Preprocessed {
    let mut state = State {
        vault,
        citation_keys,
        missing_embeds: Vec::new(),
        drawings: Vec::new(),
        pictures: Vec::new(),
        open: Vec::new(),
        depth: 0,
    };
    let (frontmatter, body) = split_frontmatter(text);
    let mut output = String::with_capacity(text.len());
    if let Some(frontmatter) = frontmatter {
        output.push_str(frontmatter);
        if !frontmatter.ends_with('\n') {
            output.push('\n');
        }
    }
    let note = Note::new(body);
    let source = Source {
        note: &note,
        directory: source_directory,
        sections: Vec::new(),
    };
    output.push_str(&convert_body(&note.shown(), &source, &mut state));
    Preprocessed {
        text: output,
        missing_embeds: state.missing_embeds,
        drawings: state.drawings,
        pictures: state.pictures,
    }
}

struct State<'a> {
    vault: &'a dyn Vault,
    /// The keys of the library Pandoc formats citations from; empty when
    /// there is none.
    citation_keys: &'a HashSet<String>,
    missing_embeds: Vec<MissingEmbed>,
    drawings: Vec<Drawing>,
    pictures: Vec<Picture>,
    /// Notes currently being expanded, innermost last. A target already in
    /// here would embed itself.
    open: Vec<PathBuf>,
    /// How many embeds the text being converted is in.
    depth: usize,
}

/// The note that the text being converted comes from.
struct Source<'a> {
    note: &'a Note<'a>,
    /// The folder its links are relative to.
    directory: Option<&'a Path>,
    /// The sections of it that the text is in, outermost first. One of these
    /// embedded again would never end.
    sections: Vec<Range<usize>>,
}

/// Splits a leading YAML or TOML frontmatter block off the document.
///
/// Frontmatter is passed through untouched because Pandoc reads it natively
/// for the title, author, and date, and because rewriting inside it would
/// corrupt values that merely look like markdown. Only the document's own
/// block survives: an embedded note's frontmatter is metadata about that note
/// and has no meaning in the middle of another document.
fn split_frontmatter(text: &str) -> (Option<&str>, &str) {
    // Pandoc also takes `...` for the line that closes a `---` block, which the page does not.
    match suzuri_note_text::properties(&text.replace("\n...", "\n---")) {
        Some(range) => (Some(&text[range.clone()]), &text[range.end..]),
        None => (None, text),
    }
}

fn convert_body(body: &str, source: &Source, state: &mut State) -> String {
    let (body, mut aside) = set_aside(body);
    let missing = state.missing_embeds.len();
    let mut output = String::with_capacity(body.len());
    let mut after_heading = false;
    let mut after_blank = true;
    // The quote prefix of the paragraph the previous line belongs to, if it
    // was paragraph text.
    let mut paragraph_quote: Option<&str> = None;
    let lines: Vec<&str> = body.lines().collect();

    for (index, &line) in lines.iter().enumerate() {
        // Pandoc tries a setext heading before an ATX one, so `# Title`
        // directly above `---` becomes a heading that reads "# Title". The
        // preview reads it as a heading and a rule; a blank line makes
        // Pandoc agree.
        if after_heading && is_setext_underline(line) {
            output.push('\n');
            after_blank = true;
        }
        // The preview lets a list, heading, quote, table, or rule start on
        // the line right after a paragraph, also inside a quote, where Pandoc
        // reads it as more of the paragraph: "Strengths: - one - two".
        let (quote, content) = split_quote_prefix(line).unwrap_or(("", line));
        if let Some(paragraph_quote) = paragraph_quote {
            let depth = quote_depth(quote);
            let paragraph_depth = quote_depth(paragraph_quote);
            let next_content = lines
                .get(index + 1)
                .map(|next| split_quote_prefix(next).map_or(*next, |(_, content)| content));
            let interrupts = depth > paragraph_depth
                || (depth == paragraph_depth
                    && (interrupts_paragraph(content)
                        || next_content.is_some_and(|next| starts_table(content, next))));
            if interrupts {
                output.push_str(paragraph_quote.trim_end());
                output.push('\n');
                after_blank = true;
            }
        }
        paragraph_quote = is_paragraph_text(content).then_some(quote);
        // Pandoc also reads `---` after a blank line as the start of a YAML
        // metadata block, and fails the export on the prose that follows,
        // unless a blank line comes next. The preview reads a rule.
        let opens_metadata = after_blank && line.trim_end() == "---";
        after_heading = heading_title(line).is_some();
        after_blank = line.trim().is_empty();

        // Whether the line names a page shows as it stands, where code is out of sight. The name
        // is read with everything in its place.
        if let Some(page) = ExportedPage::alone_on(content)
            .and_then(|_| ExportedPage::alone_on(&put_back(content, &aside)))
        {
            output.push_str(quote);
            output.push_str(&content[..content.len() - content.trim_start().len()]);
            output.push_str(&place_drawing(page, source, state));
            output.push('\n');
            continue;
        }
        match note_embed_alone(line) {
            Some((prefix, target, section)) => {
                let target = put_back(target, &aside);
                let section = section.map(|section| put_back(section, &aside));
                let section = section.as_deref();
                expand_embed(&mut output, prefix, &target, section, source, state);
            }
            None => {
                output.push_str(&convert_line(line, source.directory, &mut aside, state));
                output.push('\n');
            }
        }
        if opens_metadata {
            output.push('\n');
        }
    }
    for label in &mut state.missing_embeds[missing..] {
        label.label = put_back(&label.label, &aside);
    }
    put_back(&output, &aside)
}

/// An ATX heading's level and title.
pub(crate) fn is_setext_underline(line: &str) -> bool {
    let trimmed = line.trim();
    !trimmed.is_empty()
        && (trimmed.chars().all(|character| character == '-')
            || trimmed.chars().all(|character| character == '='))
}

/// Whether `line` starts a block that CommonMark, and so the preview, lets cut
/// a paragraph short without a blank line in between.
fn interrupts_paragraph(line: &str) -> bool {
    let indent = line.len() - line.trim_start().len();
    if indent > 3 {
        return false;
    }
    let trimmed = line.trim();
    // `---` under a paragraph underlines it as a heading, in the preview and
    // Pandoc alike.
    if heading_title(line).is_some()
        || trimmed.starts_with('>')
        || (is_thematic_break(trimmed) && !is_setext_underline(line))
    {
        return true;
    }
    // A nested item already sits inside a list, where Pandoc needs no blank
    // line. CommonMark lets only an ordered list that starts at 1 interrupt a
    // paragraph, so a wrapped line beginning "1984." stays prose.
    indent == 0
        && list_item_content(trimmed)
            .is_some_and(|(ordinal, content)| ordinal.is_none_or(|n| n == 1) && !content.is_empty())
}

fn quote_depth(prefix: &str) -> usize {
    prefix.matches('>').count()
}

/// Whether `line` is a table's header row, which it is when the next line
/// is the delimiter row under it.
pub(crate) fn starts_table(line: &str, next: &str) -> bool {
    let next = next.trim();
    line.contains('|')
        && next.contains('-')
        && next.contains('|')
        && next
            .chars()
            .all(|character| matches!(character, '|' | ':' | '-' | ' ' | '\t'))
}

/// A line that continues a paragraph, as opposed to one that starts or
/// belongs to some other block.
fn is_paragraph_text(line: &str) -> bool {
    let trimmed = line.trim();
    !trimmed.is_empty()
        && heading_title(line).is_none()
        && list_item_content(trimmed).is_none()
        && !is_thematic_break(trimmed)
        && !is_setext_underline(line)
        && !trimmed.starts_with(['>', '|', '<'])
        && opens_fence(line).is_none()
}

/// A list item's ordinal (`None` for a bullet) and content.
pub(crate) fn list_item_content(trimmed: &str) -> Option<(Option<u64>, &str)> {
    if let Some(rest) = trimmed.strip_prefix(['-', '*', '+']) {
        return (rest.is_empty() || rest.starts_with([' ', '\t'])).then(|| (None, rest.trim()));
    }
    let digits = trimmed
        .find(|character: char| !character.is_ascii_digit())
        .unwrap_or(trimmed.len());
    if digits == 0 || digits > 9 {
        return None;
    }
    let rest = trimmed[digits..].strip_prefix(['.', ')'])?;
    if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
        return None;
    }
    Some((trimmed[..digits].parse().ok(), rest.trim()))
}

fn is_thematic_break(trimmed: &str) -> bool {
    let Some(first) = trimmed.chars().next() else {
        return false;
    };
    matches!(first, '*' | '_' | '-')
        && trimmed
            .chars()
            .filter(|character| !character.is_whitespace())
            .all(|character| character == first)
        && trimmed
            .chars()
            .filter(|&character| character == first)
            .count()
            >= 3
}

pub(crate) fn heading_title(line: &str) -> Option<(usize, &str)> {
    let trimmed = line.trim_start();
    let level = trimmed
        .chars()
        .take_while(|&character| character == '#')
        .count();
    if level == 0 || level > 6 {
        return None;
    }
    let rest = &trimmed[level..];
    if !rest.starts_with([' ', '\t']) && !rest.is_empty() {
        return None;
    }
    Some((level, rest.trim()))
}

fn convert_line(
    line: &str,
    directory: Option<&Path>,
    aside: &mut Vec<String>,
    state: &mut State,
) -> String {
    let line = convert_callout_header(line);
    let line = escape_list_lookalike(&line);
    convert_inline(&line, directory, aside, state)
}

/// Pandoc starts a list at `(1)`, `a.`, `iv.`, `B)`, and `#.`, where the
/// preview, like CommonMark, only knows `-`, `*`, `+`, `1.`, and `1)`.
/// Escaping the delimiter keeps the line as the text the preview shows.
fn escape_list_lookalike(line: &str) -> String {
    let (quote, content) = split_quote_prefix(line).unwrap_or(("", line));
    let indent = content.len() - content.trim_start().len();
    // Four spaces in is an indented code block, where a backslash would show.
    if indent > 3 {
        return line.to_string();
    }
    let (leading, marked) = content.split_at(indent);
    let followed_by_space = |rest: &str| rest.is_empty() || rest.starts_with([' ', '\t']);
    let is_ordinal = |label: &str| {
        !label.is_empty()
            && (label.chars().all(|character| character.is_ascii_digit())
                || label.chars().count() == 1
                    && label
                        .chars()
                        .all(|character| character.is_ascii_alphabetic())
                || label
                    .chars()
                    .all(|character| "ivxlcdmIVXLCDM".contains(character)))
    };
    if let Some(inner) = marked.strip_prefix('(')
        && let Some((label, rest)) = inner.split_once(')')
        && is_ordinal(label)
        && followed_by_space(rest)
    {
        return format!("{quote}{leading}\\{marked}");
    }
    let Some(delimiter) = marked.find(['.', ')']) else {
        return line.to_string();
    };
    let label = &marked[..delimiter];
    let numeric = label.chars().all(|character| character.is_ascii_digit());
    if (label == "#" || (is_ordinal(label) && !numeric))
        && followed_by_space(&marked[delimiter + 1..])
    {
        return format!("{quote}{leading}{label}\\{}", &marked[delimiter..]);
    }
    line.to_string()
}

/// Turns a callout header into a quote whose first line is its title.
///
/// Pandoc has no callout syntax, and the alternatives that survive every
/// output format are worse: a fenced div needs a template to mean anything,
/// and dropping the marker loses the fact that a block was set apart at all.
/// A bold title inside the quote Pandoc already understands carries the intent
/// into Word, PDF, and HTML alike.
fn convert_callout_header(line: &str) -> String {
    let Some((prefix, rest)) = split_quote_prefix(line) else {
        return line.to_string();
    };
    let rest = rest.trim();
    let Some(inner) = rest.strip_prefix("[!") else {
        return line.to_string();
    };
    let Some((kind, after)) = inner.split_once(']') else {
        return line.to_string();
    };
    if kind.is_empty() || !kind.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return line.to_string();
    }
    // The `+`/`-` suffix asks the preview to start expanded or collapsed. A
    // printed document has no such state, so it is simply dropped.
    let title = after.trim_start_matches(['+', '-']).trim();
    let heading = if title.is_empty() {
        title_case(kind)
    } else {
        title.to_string()
    };
    format!("{prefix}**{}**", escape_text(&heading))
}

/// Splits a line's `>` quote markers from its content.
pub(crate) fn split_quote_prefix(line: &str) -> Option<(&str, &str)> {
    let mut end = 0;
    let mut seen_marker = false;
    for (index, character) in line.char_indices() {
        match character {
            '>' => {
                seen_marker = true;
                end = index + character.len_utf8();
            }
            ' ' | '\t' => end = index + character.len_utf8(),
            _ => break,
        }
    }
    seen_marker.then(|| line.split_at(end))
}

fn title_case(word: &str) -> String {
    let mut characters = word.chars();
    match characters.next() {
        Some(first) => first.to_uppercase().collect::<String>() + characters.as_str(),
        None => String::new(),
    }
}
