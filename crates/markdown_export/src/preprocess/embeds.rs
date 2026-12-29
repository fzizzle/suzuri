//! Expands note and section transclusions and places slider drawings for export.

use std::path::Path;

use markdown_live_preview::ExportedPage;

use crate::note::{Note, is_blank_or_quoted_blank};

use super::inline::{escape_text, is_media, split_embed_alias, split_section};
use super::{
    Drawing, QUARTO_WAITS, Source, State, convert_body, split_frontmatter, split_quote_prefix,
};

/// How deep `![[Note]]` embeds may nest before the pass stops descending.
/// Cycles are caught separately and exactly; this only bounds a legitimately
/// deep tree, where the remaining levels are far more likely to be a mistake
/// than an intent.
const MAX_EMBED_DEPTH: usize = 8;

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
pub(super) fn place_drawing(page: ExportedPage, source: &Source, state: &mut State) -> String {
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
    MissingPart(&'static str),
    Quarto,
    /// It is inside itself, or too deep.
    Endless,
}

pub(super) fn expand_embed(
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
        Embedded::Missing | Embedded::MissingPart(_) | Embedded::Quarto | Embedded::Endless => {
            let label = match section {
                Some(section) => format!("{target}#{section}"),
                None => target.to_string(),
            };
            output.push_str(prefix);
            output.push_str(&escape_text(&label));
            output.push('\n');
            match embedded {
                Embedded::Missing => state
                    .missing_embeds
                    .push(super::MissingEmbed { label, part: None }),
                Embedded::MissingPart(reason) => state.missing_embeds.push(super::MissingEmbed {
                    label,
                    part: Some(reason),
                }),
                Embedded::Quarto => state.missing_embeds.push(super::MissingEmbed {
                    label: format!("{label} ({QUARTO_WAITS})"),
                    part: None,
                }),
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
            None => return missing_part(section),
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
        return missing_part(section);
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

fn missing_part(section: &str) -> Embedded {
    Embedded::MissingPart(if crate::note::block_id(section).is_some() {
        "This note has no such block."
    } else {
        "This note has no such section."
    })
}
