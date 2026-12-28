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

use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};

use markdown_live_preview::{ExportedPage, brackets_on_paper, words_on_paper};

use crate::note::{Note, is_blank_or_quoted_blank, literal_ranges};

/// How deep `![[Note]]` embeds may nest before the pass stops descending.
/// Cycles are caught separately and exactly; this only bounds a legitimately
/// deep tree, where the remaining levels are far more likely to be a mistake
/// than an intent.
const MAX_EMBED_DEPTH: usize = 8;

/// Around the number that stands in the text for what was set aside, and around that of a
/// picture that is not yet staged. Unicode keeps these for a program's own use, so no note holds
/// them.
const ASIDE: (char, char) = ('\u{fdd0}', '\u{fdd1}');
const PICTURE: (char, char) = ('\u{fdd2}', '\u{fdd3}');
/// All of them. None may be left in what Pandoc is given.
pub(crate) const STAND_INS: [char; 4] = [ASIDE.0, ASIDE.1, PICTURE.0, PICTURE.1];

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

/// The result of rewriting one document.
pub struct Preprocessed {
    /// Markdown in Pandoc's dialect.
    pub text: String,
    /// Embed targets that are not in the output, a Quarto note with the reason, in the order
    /// they appeared. The export still succeeds; these are reported so the
    /// user learns which sections are missing from the output rather than
    /// discovering the hole themselves.
    pub missing_embeds: Vec<String>,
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
    missing_embeds: Vec<String>,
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
        *label = put_back(label, &aside);
    }
    put_back(&output, &aside)
}

/// Keeps `piece` out of the text that is rewritten, and gives what stands for it there.
fn stand_in(piece: String, aside: &mut Vec<String>) -> String {
    let stands_in = format!("{}{}{}", ASIDE.0, aside.len(), ASIDE.1);
    aside.push(piece);
    stands_in
}

/// Takes the code and the formulas out of `body`, leaving a number for each,
/// which [`put_back`] puts back as it was. Only `\(...\)` and `\[...\]` come
/// back as the `$...$` and `$$...$$` that Pandoc reads.
fn set_aside(body: &str) -> (String, Vec<String>) {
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

fn put_back(text: &str, aside: &[String]) -> String {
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

/// A line that is nothing but a note transclusion, as `(prefix, target,
/// section)`, where the prefix is its indentation and quote markers. Only a
/// whole-line embed is spliced: one sitting inside a sentence is a reference
/// to a note rather than a request to inline a document, and is rewritten as
/// text instead. So is one right after a list marker, which the preview does
/// not draw either.
pub(crate) fn note_embed_alone(line: &str) -> Option<(&str, &str, Option<&str>)> {
    let content = split_quote_prefix(line).map_or(line, |(_, content)| content);
    let (prefix, rest) = line.split_at(line.len() - content.trim_start().len());
    let rest = rest.trim_end();
    let inner = rest.strip_prefix("![[")?.strip_suffix("]]")?;
    if inner.contains("[[") || inner.contains("]]") {
        return None;
    }
    // `![[photo.png]]` is an image embed and stays an image; only a note is
    // spliced.
    let (target, _) = split_embed_alias(inner);
    if is_media(target) {
        return None;
    }
    let (target, section) = split_section(target);
    // `![[#Heading]]` names a section of the note it is in.
    let names_own_section = section.is_some_and(|section| !section.is_empty());
    (!target.is_empty() || names_own_section).then_some((prefix, target, section))
}

/// The image that stands for the drawing of a page.
fn place_drawing(page: ExportedPage, source: &Source, state: &mut State) -> String {
    let file_name = format!("suzuri-drawing-{}.svg", state.drawings.len() + 1);
    let image = match page.display_width() {
        Some(width) => format!("![]({file_name}){{width={width}}}"),
        None => format!("![]({file_name})"),
    };
    state.drawings.push(Drawing {
        page,
        directory: source.directory.map(Path::to_path_buf),
        file_name,
        image: image.clone(),
    });
    image
}

/// What an embed stands for.
enum Embedded {
    Text(String),
    Missing,
    Quarto,
    /// It is inside itself, or too deep.
    Endless,
}

fn expand_embed(
    output: &mut String,
    prefix: &str,
    target: &str,
    section: Option<&str>,
    source: &Source,
    state: &mut State,
) {
    let embedded = match section {
        Some(section) if target.is_empty() => embed_own_section(section, source, state),
        _ => embed_note(target, section, source.directory, state),
    };
    let converted = match embedded {
        Embedded::Text(converted) => converted,
        Embedded::Missing | Embedded::Quarto | Embedded::Endless => {
            let label = match section {
                Some(section) => format!("{target}#{section}"),
                None => target.to_string(),
            };
            output.push_str(prefix);
            output.push_str(&escape_text(&label));
            output.push('\n');
            match embedded {
                Embedded::Missing => state.missing_embeds.push(label),
                Embedded::Quarto => state
                    .missing_embeds
                    .push(format!("{label} ({QUARTO_WAITS})")),
                _ => {}
            }
            return;
        }
    };

    // A spliced note is a block, and without blank lines around it its first
    // line would be absorbed into the paragraph above. In a quote the blank
    // lines carry its markers, or they would end it.
    let blank_line = prefix.trim_end();
    let above = output.lines().next_back().unwrap_or("");
    let continues_quote = !blank_line.is_empty() && split_quote_prefix(above).is_some();
    if continues_quote {
        if !is_blank_or_quoted_blank(above) {
            output.push_str(blank_line);
            output.push('\n');
        }
    } else if !above.trim().is_empty() {
        output.push('\n');
    }
    for converted_line in converted.lines() {
        if converted_line.is_empty() {
            output.push_str(blank_line);
        } else {
            output.push_str(prefix);
            output.push_str(converted_line);
        }
        output.push('\n');
    }
    output.push_str(blank_line);
    output.push('\n');
}

fn embed_note(
    target: &str,
    section: Option<&str>,
    source_directory: Option<&Path>,
    state: &mut State,
) -> Embedded {
    let Some(path) = state.vault.resolve(target, source_directory) else {
        return Embedded::Missing;
    };
    if suzuri_note_text::is_quarto(&path) {
        return Embedded::Quarto;
    }
    if state.open.contains(&path) || state.depth >= MAX_EMBED_DEPTH {
        return Embedded::Endless;
    }
    let Some(contents) = state.vault.read(&path) else {
        return Embedded::Missing;
    };
    let (_, body) = split_frontmatter(&contents);
    let note = Note::new(body);
    let (body, sections) = match section {
        Some(section) => match note.section(section) {
            Some(section) => (note.shown_section(section.clone()), vec![section]),
            None => return Embedded::Missing,
        },
        None => (note.shown(), Vec::new()),
    };

    let source = Source {
        note: &note,
        directory: path.parent(),
        sections,
    };
    state.open.push(path.clone());
    let converted = convert_embedded(&body, &source, state);
    state.open.pop();
    Embedded::Text(converted)
}

/// `![[#Heading]]` and `![[#^id]]`.
fn embed_own_section(section: &str, source: &Source, state: &mut State) -> Embedded {
    let Some(section) = source.note.section(section) else {
        return Embedded::Missing;
    };
    if source.sections.contains(&section) || state.depth >= MAX_EMBED_DEPTH {
        return Embedded::Endless;
    }
    let body = source.note.shown_section(section.clone());
    let mut sections = source.sections.clone();
    sections.push(section);
    let source = Source {
        note: source.note,
        directory: source.directory,
        sections,
    };
    Embedded::Text(convert_embedded(&body, &source, state))
}

fn convert_embedded(body: &str, source: &Source, state: &mut State) -> String {
    state.depth += 1;
    let converted = convert_body(body, source, state);
    state.depth -= 1;
    converted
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

/// Rewrites the inline constructs Pandoc would misread.
fn convert_inline(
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
            state.missing_embeds.push(target.to_string());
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

fn split_embed_alias(inner: &str) -> (&str, Option<&str>) {
    match inner.split_once('|') {
        Some((target, alias)) => (target.trim(), Some(alias)),
        None => (inner.trim(), None),
    }
}

fn split_section(target: &str) -> (&str, Option<&str>) {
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

fn is_media(target: &str) -> bool {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// A vault with nothing in it, for a document that stands alone.
    struct EmptyVault;

    impl Vault for EmptyVault {
        fn resolve(&self, _target: &str, _source_directory: Option<&Path>) -> Option<PathBuf> {
            None
        }

        fn read(&self, _path: &Path) -> Option<String> {
            None
        }
    }

    #[derive(Default)]
    struct MapVault {
        notes: HashMap<String, String>,
    }

    impl MapVault {
        fn with(notes: &[(&str, &str)]) -> Self {
            Self {
                notes: notes
                    .iter()
                    .map(|(name, body)| ((*name).to_string(), (*body).to_string()))
                    .collect(),
            }
        }
    }

    impl Vault for MapVault {
        fn resolve(&self, target: &str, _source_directory: Option<&Path>) -> Option<PathBuf> {
            let wanted = target.trim().trim_end_matches(".md").to_lowercase();
            self.notes
                .keys()
                .find(|name| name.to_lowercase() == wanted)
                .map(|name| PathBuf::from(format!("/vault/{name}.md")))
        }

        fn read(&self, path: &Path) -> Option<String> {
            let stem = path.file_stem()?.to_str()?;
            self.notes.get(stem).cloned()
        }
    }

    fn run(text: &str) -> String {
        preprocess(text, None, &EmptyVault, &HashSet::new()).text
    }

    #[test]
    fn a_page_of_drawings_becomes_a_picture() {
        let note = "Above\n\n<iframe src=\"file:///a/b%20c.html\" style=\"border:0\"></iframe>\n\n\
            > ![[d.html|300]]\n\n![alt|200](e.html)\n\n```\n![[code.html]]\n```\n\n\
            <iframe src=\"https://example.com/v\"></iframe>\n";
        let output = preprocess(
            note,
            Some(Path::new("/vault")),
            &EmptyVault,
            &HashSet::new(),
        );
        assert_eq!(
            output.text,
            "Above\n\n![](suzuri-drawing-1.svg)\n\n\
             > ![](suzuri-drawing-2.svg){width=300}\n\n\
             ![](suzuri-drawing-3.svg){width=200}\n\n```\n![[code.html]]\n```\n\n\
             <iframe src=\"https://example.com/v\"></iframe>\n"
        );
        assert_eq!(output.missing_embeds, Vec::<String>::new());
        let names = output
            .drawings
            .iter()
            .map(|drawing| drawing.page.file_name())
            .collect::<Vec<_>>();
        assert_eq!(names, ["b c.html", "d.html", "e.html"]);
        assert_eq!(
            output.drawings[0].directory.as_deref(),
            Some(Path::new("/vault"))
        );
    }

    #[test]
    fn bracket_math_becomes_dollar_math() {
        assert_eq!(
            run("energy \\(E = mc^2\\) here\n"),
            "energy $E = mc^2$ here\n"
        );
        // Pandoc's `$` must hug its formula.
        assert_eq!(run("padded \\( a + b \\) too\n"), "padded $a + b$ too\n");
        // And must not close right before a digit.
        assert_eq!(run("pay \\(x\\)5\n"), "pay $x$<!-- -->5\n");
        assert_eq!(run("\\[\na = b\n\\]\n"), "$$\na = b\n$$\n");
        assert_eq!(run("text\n\n  \\[ a = b \\]\n"), "text\n\n  $$ a = b $$\n");
        // A `\\[2pt]` line break is an escaped backslash, not a delimiter.
        assert_eq!(run("\\[\na \\\\[2pt] b\n\\]\n"), "$$\na \\\\[2pt] b\n$$\n");
    }

    #[test]
    fn escapes_the_preview_shows_as_text_stay_escapes() {
        for text in [
            "see \\[1\\] and \\[citation needed\\]\n",
            "a \\\\(x\\\\) b\n",
            "write `\\(x\\)` for math\n",
            "```\n\\(x\\)\n```\n",
            "open \\( here\n\nclosed \\) there\n",
            "empty \\(  \\) formula\n",
            "[Foo](https://en.wikipedia.org/wiki/Foo_\\(bar\\)) and ![x](a_\\(b\\).png)\n",
            "text\n\n    sed 's/\\(a\\)/\\1/'\n",
        ] {
            assert_eq!(run(text), text);
        }
    }

    #[test]
    fn stray_bracket_escapes_do_not_swallow_later_math() {
        assert_eq!(run("a \\[x] then \\(y\\)\n"), "a \\[x] then $y$\n");
        assert_eq!(run("\\(1) see \\(x\\)\n"), "\\(1) see $x$\n");
        assert_eq!(run("## Solving \\(ax^2\\)\n"), "## Solving $ax^2$\n");
    }

    fn run_in(text: &str, vault: &dyn Vault) -> Preprocessed {
        preprocess(text, None, vault, &HashSet::new())
    }

    fn run_with_keys(text: &str, keys: &[&str]) -> String {
        let keys = keys.iter().map(|key| key.to_string()).collect();
        preprocess(text, None, &EmptyVault, &keys).text
    }

    #[test]
    fn blocks_right_under_a_paragraph_inside_a_quote_and_tables() {
        assert_eq!(run("> Strengths:\n> - one\n"), "> Strengths:\n>\n> - one\n");
        assert_eq!(
            run("Data:\n| a | b |\n|---|---|\n| 1 | 2 |\n"),
            "Data:\n\n| a | b |\n|---|---|\n| 1 | 2 |\n"
        );
        // A pipe in prose with no delimiter row under it is not a table.
        assert_eq!(run("Text\na | b\n"), "Text\na | b\n");
    }

    #[test]
    fn list_markers_only_pandoc_knows_are_escaped() {
        assert_eq!(run("(1) The first claim\n"), "\\(1) The first claim\n");
        assert_eq!(run("a. apple\n"), "a\\. apple\n");
        assert_eq!(run("iv. four\n"), "iv\\. four\n");
        assert_eq!(run("B) b\n"), "B\\) b\n");
        assert_eq!(run("#. item\n"), "#\\. item\n");
        assert_eq!(run("> (a) quoted\n"), "> \\(a) quoted\n");
        // Lists the preview shows as lists, and ordinary sentences, stay.
        assert_eq!(run("1. one\n2) two\n"), "1. one\n2) two\n");
        assert_eq!(run("Hello. World\n"), "Hello. World\n");
        assert_eq!(run("a.b.c is a path\n"), "a.b.c is a path\n");
        assert_eq!(run("Code:\n\n    a. x\n"), "Code:\n\n    a. x\n");
    }

    #[test]
    fn citations_the_library_lacks_are_escaped() {
        assert_eq!(
            run_with_keys(
                "Ping @harry, per @knuth1984 and [@knuth1984; @nope].\n",
                &["knuth1984"]
            ),
            "Ping \\@harry, per @knuth1984 and [@knuth1984; \\@nope].\n"
        );
        assert_eq!(run("See [@knuth1984].\n"), "See [\\@knuth1984].\n");
        assert_eq!(
            run("Mail me@example.com or https://x.org/@user.\n"),
            "Mail me@example.com or https://x.org/@user.\n"
        );
        assert_eq!(run("Code `@harry` here.\n"), "Code `@harry` here.\n");
        // Code ends a word as far as a key is concerned.
        assert_eq!(run("`user`@host\n"), "`user`\\@host\n");
    }

    #[test]
    fn library_keys_are_read_from_entry_heads() {
        let keys = bibliography_keys(
            "@comment{x}\n@string{s = \"y\"}\n@book{knuth1984,\n  title={T}}\n\
             @Article{ hayashi-2003 ,\n author={me@example.com}}\n",
        );
        let mut keys: Vec<_> = keys.into_iter().collect();
        keys.sort();
        assert_eq!(keys, ["hayashi-2003", "knuth1984"]);
    }

    #[test]
    fn wikilinks_become_their_display_text() {
        assert_eq!(run("See [[Attention]].\n"), "See Attention.\n");
        assert_eq!(run("See [[Attention|the paper]].\n"), "See the paper.\n");
        assert_eq!(
            run("See [[Attention#Method]].\n"),
            "See Attention.\n",
            "the section is navigation, not content"
        );
    }

    #[test]
    fn citations_are_left_for_pandoc() {
        let source = "Shown before [@doe2020, p. 3; also @roe2021].\n";
        assert_eq!(run_with_keys(source, &["doe2020", "roe2021"]), source);
    }

    #[test]
    fn highlights_are_left_for_the_mark_extension() {
        assert_eq!(run("A ==claim== here.\n"), "A ==claim== here.\n");
    }

    #[test]
    fn tags_are_escaped_so_they_do_not_become_headings() {
        assert_eq!(run("#method/qualitative\n"), "\\#method/qualitative\n");
        assert_eq!(
            run("Filed under #method today.\n"),
            "Filed under \\#method today.\n"
        );
    }

    #[test]
    fn headings_and_issue_numbers_are_not_tags() {
        assert_eq!(run("# A Heading\n"), "# A Heading\n");
        assert_eq!(run("### Deeper\n"), "### Deeper\n");
        assert_eq!(run("Closes #42 today.\n"), "Closes #42 today.\n");
    }

    #[test]
    fn a_rule_under_a_heading_does_not_make_it_a_setext_heading() {
        assert_eq!(
            run("# Title\n---\n## Next\n"),
            "# Title\n\n---\n\n## Next\n"
        );
        assert_eq!(run("Title\n---\n"), "Title\n---\n");
        assert_eq!(
            run("```\n# comment\n---\n```\n"),
            "```\n# comment\n---\n```\n"
        );
    }

    #[test]
    fn a_rule_after_a_blank_line_cannot_open_a_metadata_block() {
        assert_eq!(run("Para\n\n---\n* item\n"), "Para\n\n---\n\n* item\n");
        assert_eq!(run("Para\n---\n"), "Para\n---\n");
        assert_eq!(run("Para\n\n----\nText\n"), "Para\n\n----\nText\n");
    }

    #[test]
    fn a_block_right_under_a_paragraph_gets_its_own_blank_line() {
        assert_eq!(
            run("Strengths:\n- one\n- two\n"),
            "Strengths:\n\n- one\n- two\n"
        );
        assert_eq!(run("Steps:\n1. first\n"), "Steps:\n\n1. first\n");
        assert_eq!(run("Text\n## Heading\n"), "Text\n\n## Heading\n");
        assert_eq!(run("He said:\n> quoted\n"), "He said:\n\n> quoted\n");
        assert_eq!(run("Text\n***\nMore\n"), "Text\n\n***\nMore\n");
    }

    #[test]
    fn lines_the_preview_keeps_in_the_paragraph_are_left_alone() {
        // Only an ordered list starting at 1 may interrupt a paragraph.
        assert_eq!(
            run("The year was\n1984. A good year.\n"),
            "The year was\n1984. A good year.\n"
        );
        // A setext underline, an empty bullet, a nested item, a tag.
        assert_eq!(run("Title\n---\n"), "Title\n---\n");
        assert_eq!(run("Text\n-\n"), "Text\n-\n");
        assert_eq!(
            run("- parent\n  text\n  - child\n"),
            "- parent\n  text\n  - child\n"
        );
        assert_eq!(run("Text\n#tag here\n"), "Text\n\\#tag here\n");
        // Consecutive list items and code are not paragraphs.
        assert_eq!(run("- a\n- b\n"), "- a\n- b\n");
        assert_eq!(
            run("```\ntext\n- not a list\n```\n"),
            "```\ntext\n- not a list\n```\n"
        );
    }

    #[test]
    fn single_tilde_strikethrough_is_doubled_for_pandoc() {
        assert_eq!(run("~gone~ and ~~gone~~\n"), "~~gone~~ and ~~gone~~\n");
        assert_eq!(run("Costs ~5 to ~10.\n"), "Costs ~5 to ~10.\n");
        assert_eq!(
            run("See https://example.com/~a~b now.\n"),
            "See https://example.com/~a~b now.\n"
        );
        assert_eq!(run("Math $a~b~c$ here.\n"), "Math $a~b~c$ here.\n");
        assert_eq!(run("Code `~x~` here.\n"), "Code `~x~` here.\n");
    }

    #[test]
    fn callout_headers_become_quoted_titles() {
        assert_eq!(
            run("> [!warning] Mind the gap\n> Body text\n"),
            "> **Mind the gap**\n> Body text\n"
        );
    }

    #[test]
    fn callout_without_a_title_uses_its_kind() {
        assert_eq!(run("> [!note]\n> Body\n"), "> **Note**\n> Body\n");
    }

    #[test]
    fn collapse_suffix_is_dropped() {
        assert_eq!(run("> [!tip]- Later\n"), "> **Later**\n");
        assert_eq!(run("> [!tip]+ Now\n"), "> **Now**\n");
    }

    #[test]
    fn ordinary_quotes_are_untouched() {
        assert_eq!(run("> Just a quote\n"), "> Just a quote\n");
        assert_eq!(run("> [not a callout] text\n"), "> [not a callout] text\n");
    }

    #[test]
    fn image_embeds_become_image_syntax() {
        assert_eq!(run("![[figure.png]]\n"), "![](figure.png)\n");
        assert_eq!(run("![[figure.png|320]]\n"), "![](figure.png){width=320}\n");
    }

    #[test]
    fn non_image_attachments_become_links() {
        assert_eq!(run("![[paper.pdf]]\n"), "[paper.pdf](paper.pdf)\n");
    }

    #[test]
    fn obsidian_image_widths_become_pandoc_attributes() {
        assert_eq!(
            run("![A figure|640](figure.png)\n"),
            "![A figure](figure.png){width=640}\n"
        );
        assert_eq!(
            run("![Plain alt](figure.png)\n"),
            "![Plain alt](figure.png)\n"
        );
        assert_eq!(
            run("![autoplay|400|0.5x](beam.svg)\n\n![[beam.svg|autoplay|400]]\n"),
            // A drawing's name is put in when it is staged.
            "![](\u{fdd2}1\u{fdd3}){width=400}\n\n![](\u{fdd2}2\u{fdd3}){width=400}\n"
        );
    }

    #[test]
    fn spaces_in_embed_targets_are_encoded() {
        assert_eq!(run("![[my figure.png]]\n"), "![](my%20figure.png)\n");
    }

    #[test]
    fn frontmatter_passes_through_untouched() {
        let source = "---\ntitle: A #hash and [[brackets]]\ncsl: ieee\n---\n\nBody [[Note]].\n";
        let output = run(source);
        assert!(output.starts_with("---\ntitle: A #hash and [[brackets]]\ncsl: ieee\n---\n"));
        assert!(output.ends_with("Body Note.\n"));

        let block = "---\ntitle: A #hash and [[brackets]]\n...\n";
        assert!(run(&format!("{block}\nBody [[Note]].\n")).starts_with(block));
    }

    #[test]
    fn transclusion_splices_the_target_note() {
        let vault = MapVault::with(&[("Method", "## Method\n\nWe did the thing.\n")]);
        let output = run_in("# Paper\n\n![[Method]]\n", &vault);
        assert!(output.text.contains("## Method"));
        assert!(output.text.contains("We did the thing."));
        assert!(!output.text.contains("![["));
        assert!(output.missing_embeds.is_empty());
    }

    #[test]
    fn transclusion_can_take_one_section() {
        let vault = MapVault::with(&[(
            "Notes",
            "## Keep\n\nKept text.\n\n## Drop\n\nDropped text.\n",
        )]);
        let output = run_in("![[Notes#Keep]]\n", &vault);
        assert!(output.text.contains("Kept text."));
        assert!(!output.text.contains("Dropped text."));
    }

    #[test]
    fn transclusion_drops_the_embedded_notes_frontmatter() {
        let vault = MapVault::with(&[("Method", "---\ntitle: Method\n---\n\nBody.\n")]);
        let output = run_in("![[Method]]\n", &vault);
        assert!(!output.text.contains("title: Method"));
        assert!(output.text.contains("Body."));
    }

    #[test]
    fn transclusion_is_recursive() {
        let vault = MapVault::with(&[("Outer", "![[Inner]]\n"), ("Inner", "Deepest text.\n")]);
        let output = run_in("![[Outer]]\n", &vault);
        assert!(output.text.contains("Deepest text."));
    }

    #[test]
    fn a_cycle_does_not_recurse_forever() {
        let vault = MapVault::with(&[("A", "![[B]]\n"), ("B", "![[A]]\n")]);
        let output = run_in("![[A]]\n", &vault);
        assert!(output.text.contains('A'));
    }

    #[test]
    fn a_note_embedding_itself_does_not_recurse_forever() {
        let vault = MapVault::with(&[("Self", "Before\n\n![[Self]]\n\nAfter\n")]);
        let output = run_in("![[Self]]\n", &vault);
        assert!(output.text.contains("Before"));
        assert!(output.text.contains("After"));
    }

    #[test]
    fn a_missing_embed_is_reported_rather_than_silently_dropped() {
        let output = run_in("![[Nowhere]]\n", &EmptyVault);
        assert_eq!(output.missing_embeds, vec!["Nowhere".to_string()]);
        assert!(output.text.contains("Nowhere"));
    }

    #[test]
    fn a_missing_section_is_reported() {
        let vault = MapVault::with(&[("Notes", "## Present\n\nText.\n")]);
        let output = run_in("![[Notes#Absent]]\n", &vault);
        assert_eq!(output.missing_embeds, vec!["Notes#Absent".to_string()]);
    }

    #[test]
    fn comments_are_left_out() {
        for (source, exported) in [
            ("one %%check this%% two\n", "one  two\n"),
            ("# Title %%rename%%\n", "# Title\n"),
            ("a %%first\nsecond%% b\n", "a  b\n"),
            ("- one %%x%%\n- two\n", "- one\n- two\n"),
            (
                "> [!tip] Look %%x%%\n> body %%y%% end\n",
                "> **Look**\n> body  end\n",
            ),
            (
                "| a %%x%% | b |\n|---|---|\n| 12 %%y%% mm | 2 |\n",
                "| a  | b |\n|---|---|\n| 12  mm | 2 |\n",
            ),
            ("<div>\n%%note%%\n</div>\n", "<div>\n</div>\n"),
            ("$$\nx\n$$ %%todo%%\n", "$$\nx\n$$\n"),
            // A blank before a comment is not a hard line break after it.
            ("one  %%x%%\ntwo\n", "one\ntwo\n"),
        ] {
            assert_eq!(run(source), exported, "{source:?}");
        }
    }

    #[test]
    fn a_comment_on_its_own_lines_neither_joins_nor_splits_paragraphs() {
        for (source, exported) in [
            ("above\n%%note%%\nbelow\n", "above\nbelow\n"),
            (
                "above\n%%one%%\n%%two%% %%three%%\nbelow\n",
                "above\nbelow\n",
            ),
            ("above\n\n%%note%%\n\nbelow\n", "above\n\n\nbelow\n"),
            ("above\n%%\nold\n\n# Old\n%%\nbelow\n", "above\n\nbelow\n"),
            ("above %%\n\nold%%\nbelow\n", "above\n\nbelow\n"),
            ("above\n%%\n\nold%% below\n", "above\n\n below\n"),
            ("> a\n> %%x%%\n> b\n", "> a\n> b\n"),
            ("> a\n> %%\n>\n> x\n> %%\n> b\n", "> a\n>\n> b\n"),
            ("- a\n  %%x%%\n  more\n", "- a\n  more\n"),
            // A blank line here would space the items apart.
            ("- a\n%%\n\nx\n%%\n- b\n", "- a\n- b\n"),
            (
                "above\n\n%%\n\ntodo\n%%\n---\n\nbelow\n",
                "above\n\n---\n\n\nbelow\n",
            ),
            ("above\n%%note%%", "above\n"),
        ] {
            assert_eq!(run(source), exported, "{source:?}");
        }
    }

    // Pandoc reads a bare `-` under text as the underline of a heading.
    #[test]
    fn hiding_the_rest_of_a_line_does_not_leave_a_heading_underline() {
        for (source, exported) in [
            (
                "- task\n  - %%ask%%\n- next\n",
                "- task\n  - <!-- -->\n- next\n",
            ),
            ("Text\n- %%secret%%\n- b\n", "Text\n\n- <!-- -->\n- b\n"),
            (
                "> Text\n> - %%a%% ^id\n> - b\n",
                "> Text\n>\n> - <!-- -->\n> - b\n",
            ),
            ("Text\n1. ^id\n", "Text\n\n1. <!-- -->\n"),
            ("- a\n  - - %%x%%\n", "- a\n  - - <!-- -->\n"),
            ("- %%a\n\nb%%\n- next\n", "- <!-- -->\n\n- next\n"),
            ("Text\n--- %%end%%\n", "Text\n--- <!-- -->\n"),
            ("- %%x%% b\n", "-  b\n"),
        ] {
            assert_eq!(run(source), exported, "{source:?}");
        }
    }

    #[test]
    fn comments_in_later_paragraphs_of_a_footnote_are_left_out() {
        for (source, exported) in [
            (
                "a[^1]\n\n[^1]: note\n\n    more %%secret%% text ^id\n",
                "a[^1]\n\n[^1]: note\n\n    more  text\n",
            ),
            (
                "a[^1]\n\n[^1]: note %%one\n\n    two%% text\n",
                "a[^1]\n\n[^1]: note  text\n",
            ),
            (
                "a[^1]\n\n[^1]: note\n\n        %%code%%\n",
                "a[^1]\n\n[^1]: note\n\n        %%code%%\n",
            ),
        ] {
            assert_eq!(run(source), exported, "{source:?}");
        }
    }

    #[test]
    fn a_comment_over_many_blocks_is_left_out() {
        let source = "above\n\n%%\n# Old title\n\n- a **point** with $x$\n\n\
             | a | b |\n| - | - |\n| 1 | 2 |\n\n> a quote\n>\n> ```\n> %%\n> ```\n%%\n\nbelow\n";
        assert_eq!(run(source), "above\n\n\nbelow\n");
        // A quote holds a comment with code in it together.
        assert_eq!(
            run("> a\n> %%\n> ```\n> secret\n> ```\n> %%\n> b\n"),
            "> a\n> b\n"
        );
    }

    #[test]
    fn percent_signs_in_code_and_formulas_stay() {
        for source in [
            "`a %%b%% c`\n",
            "`a %%b\nc%% d`\n",
            "```\n%%b%%\n```\n",
            "text\n\n    %%indented%%\n",
            "$a %%b%% c$\n",
            "$$\na %%b%% c\n$$\n",
        ] {
            assert_eq!(run(source), source);
        }
        assert_eq!(run("\\(a %%b%% c\\)\n"), "$a %%b%% c$\n");
        assert_eq!(run("\\[\na %%b%% c\n\\] ^eq\n"), "$$\na %%b%% c\n$$\n");
        // A mark in code does not end a comment that began before it.
        assert_eq!(run("a %%b `%%` c%% d\n"), "a  d\n");
        assert_eq!(run("x\n\n%%\n```\n%% in code\n```\n%%\ny\n"), "x\n\ny\n");
        let frontmatter = "---\ntitle: a %%b%% c\n---\n";
        assert_eq!(run(frontmatter), frontmatter);
    }

    #[test]
    fn an_unclosed_comment_hides_nothing() {
        for source in [
            "a %%b c\n\nd\n",
            "%%\nnot closed\n",
            "| a |\n| - |\n| 50%% |\n\nkept 40%% of it\n",
            "| a | b |\n| - | - |\n| 50%% | 60%% |\n| 70%% | 80%% |\n",
            "> 40%% of it\n\nkept 30%% of it\n",
        ] {
            assert_eq!(run(source), source);
        }
    }

    #[test]
    fn block_ids_are_left_out() {
        for (source, exported) in [
            ("a paragraph ^first-1\nmore\n", "a paragraph\nmore\n"),
            ("# Title ^name\n", "# Title\n"),
            ("- item ^one\n- two\n", "- item\n- two\n"),
            ("> quoted ^q\n", "> quoted\n"),
            ("text\n\n^third\n\nbelow\n", "text\n\n\nbelow\n"),
            ("$$\nx\n$$ ^eq\n", "$$\nx\n$$\n"),
            ("\\[\nx\n\\] ^eq\n", "$$\nx\n$$\n"),
            ("![[figure.png]] %%crop%% ^fig\n", "![](figure.png)\n"),
        ] {
            assert_eq!(run(source), exported, "{source:?}");
        }
        for source in [
            "x^2\n",
            "so does a ^caret in a line\n",
            "`code ^two`\n",
            "```\ncode ^nope\n```\n",
            "$$\nE = m c ^2\n$$\n",
        ] {
            assert_eq!(run(source), source);
        }
    }

    #[test]
    fn nothing_in_a_comment_is_embedded_or_cited() {
        let vault = MapVault::with(&[("Method", "secret\n")]);
        let output = run_in("a\n\n%%\n![[Method]]\n\n![[Nowhere]]\n%%\n", &vault);
        assert_eq!(output.text, "a\n\n");
        assert!(output.missing_embeds.is_empty());
        assert_eq!(
            run_with_keys("a [@doe2020] %%see @roe2021%%\n", &["doe2020", "roe2021"]),
            "a [@doe2020]\n"
        );
    }

    #[test]
    fn embedded_notes_leave_out_comments_and_block_ids() {
        let vault = MapVault::with(&[(
            "Method",
            "# Setup\nfixed %%secret%% rate ^rate\n%%\nsecret\n\n# Setup\n%%\nend\n\n# Other\nx\n",
        )]);
        for (embed, exported) in [
            ("![[Method#Setup]]", "# Setup\nfixed  rate\n\nend\n\n"),
            ("![[Method#^rate]]", "fixed  rate\n\n"),
            ("![[Method#^rate]] %%check%%", "fixed  rate\n\n"),
        ] {
            assert_eq!(run_in(embed, &vault).text, exported, "{embed}");
        }
        assert!(!run_in("![[Method]]\n", &vault).text.contains("secret"));
    }

    #[test]
    fn a_comment_that_leaves_an_embedded_block_stays_out() {
        let vault = MapVault::with(&[("Method", "a %%secret\n\nsecret%% b ^b\n")]);
        assert_eq!(run_in("![[Method#^b]]\n", &vault).text, " b\n\n");
    }

    #[test]
    fn embeds_find_nested_headings_and_blocks() {
        let vault = MapVault::with(&[(
            "Method",
            "# B\nfirst\n\n# A\n## B\nsecond\n\n- outer\n    - inner ^in\n        - child\n",
        )]);
        for (embed, exported) in [
            ("![[Method#B]]", "# B\nfirst\n\n"),
            (
                "![[Method#A#B]]",
                "## B\nsecond\n\n- outer\n    - inner\n        - child\n\n",
            ),
            ("![[Method#^in]]", "- inner\n    - child\n\n"),
        ] {
            let output = run_in(embed, &vault);
            assert_eq!(output.text, exported, "{embed}");
            assert!(output.missing_embeds.is_empty());
        }
        let output = run_in("![[Method#^nowhere]]\n", &vault);
        assert_eq!(output.missing_embeds, ["Method#^nowhere"]);
    }

    #[test]
    fn a_section_of_the_same_note_is_embedded() {
        assert_eq!(
            run("![[#Rule]]\n\n![[#^why]]\n\n# Rule\n\nNever guess.\n\n# Why\n\nIt fails. ^why\n"),
            "# Rule\n\nNever guess.\n\n\nIt fails.\n\n\n# Rule\n\nNever guess.\n\n# Why\n\nIt fails.\n"
        );
        let output = run_in("![[#Nowhere]]\n", &EmptyVault);
        assert_eq!(output.text, "\\#Nowhere\n");
        assert_eq!(output.missing_embeds, ["#Nowhere"]);

        // In an embedded note it is that note's section.
        let vault = MapVault::with(&[(
            "Method",
            "# Short\n\n![[#Rule]]\n\n# Rule\n\nof the method\n",
        )]);
        let output = run_in("![[Method#Short]]\n\n# Rule\n\nof the host\n", &vault);
        assert!(
            output
                .text
                .starts_with("# Short\n\n# Rule\n\nof the method\n")
        );
        assert!(output.missing_embeds.is_empty());
    }

    #[test]
    fn embeds_in_quotes_and_callouts_are_embedded() {
        let vault = MapVault::with(&[("Method", "We sampled.\n\n> twice\n")]);
        for (source, exported) in [
            (
                "> [!note] T\n> ![[#Rule]]\n> after\n\n# Rule\n\nbody\n",
                "> **T**\n>\n> # Rule\n>\n> body\n>\n> after\n\n# Rule\n\nbody\n",
            ),
            (
                "> ![[Method]]\n\nafter\n",
                "> We sampled.\n>\n> > twice\n>\n\nafter\n",
            ),
            (
                "> a\n> > ![[#^b]]\n\nbody ^b\n",
                "> a\n>\n> > body\n> >\n\nbody\n",
            ),
            // Inside the section it names.
            ("# Loop\n\n> ![[#Loop]]\n", "# Loop\n\n> \\#Loop\n"),
            (
                "> ```\n> ![[Method]]\n> ```\n> ![[Method]]\n",
                "> ```\n> ![[Method]]\n> ```\n>\n> We sampled.\n>\n> > twice\n>\n",
            ),
            // The end of the quote ends the code in it.
            (
                "> ```\n> ![[Method]]\n\n#tag\n",
                "> ```\n> ![[Method]]\n\n\\#tag\n",
            ),
            ("```\n> ```\n#tag\n```\n", "```\n> ```\n#tag\n```\n"),
            ("> ```a``` b\n> #tag\n", "> ```a``` b\n> \\#tag\n"),
        ] {
            let output = run_in(source, &vault);
            assert_eq!(output.text, exported, "{source:?}");
            assert!(output.missing_embeds.is_empty(), "{source:?}");
        }
        let output = run_in("> ![[#Nowhere]]\n", &vault);
        assert_eq!(output.text, "> \\#Nowhere\n");
        assert_eq!(output.missing_embeds, ["#Nowhere"]);
    }

    #[test]
    fn a_section_embedding_itself_stops() {
        for (source, exported) in [
            ("# Loop\n\n![[#loop]]\n", "# Loop\n\n\\#loop\n"),
            (
                "# Loop\n\n```\n![[#loop]]\n```\n",
                "# Loop\n\n```\n![[#loop]]\n```\n",
            ),
            (
                "![[#Loop]]\n\n# Loop\n\n![[#Loop]]\n",
                "# Loop\n\n\\#Loop\n\n\n# Loop\n\n\\#Loop\n",
            ),
            (
                "# One\n![[#Two]]\n# Two\n![[#One]]\n",
                "# One\n\n# Two\n\n# One\n\\#Two\n\n\n\n\
                 # Two\n\n# One\n\n# Two\n\\#One\n\n\n",
            ),
        ] {
            let output = run_in(source, &EmptyVault);
            assert_eq!(output.text, exported, "{source:?}");
            assert!(output.missing_embeds.is_empty());
        }
    }

    #[test]
    fn note_names_with_markdown_punctuation_are_escaped() {
        assert_eq!(run("[[A *starred* note]]\n"), "A \\*starred\\* note\n");
    }

    #[test]
    fn an_unmatched_backtick_does_not_hang() {
        assert_eq!(
            run("A ` stray tick and [[Note]].\n"),
            "A ` stray tick and Note.\n"
        );
    }

    #[test]
    fn empty_input_is_empty_output() {
        assert_eq!(run(""), "");
    }
}
