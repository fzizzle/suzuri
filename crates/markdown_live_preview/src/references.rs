//! Sources that are quoted, and their list.

use crate::{
    column::TextRoom,
    markers::{BlockRenderKind, InlineKind, InlineMarker, MarkerSet, ReferencesNote},
    reading,
    reading::{measures::Measures, page::Look},
    reveal_source_on_mouse_down,
};
use citations::Bibliography;
use editor::{Editor, display_map::RenderBlock};
use gpui::{App, FontWeight, MouseButton, SharedString, WeakEntity};
use multi_buffer::{Anchor, MultiBufferOffset, ToOffset as _};
use std::{ops::Range, sync::Arc};
use ui::prelude::*;

/// Of the headings these lists are written under, as a rule.
pub(super) const REFERENCES_LEVEL: u8 = 2;

pub(super) fn render_references_block(
    editor: WeakEntity<Editor>,
    range: Range<Anchor>,
    heading: String,
    items: Vec<(SharedString, SharedString)>,
    note: Option<ReferencesNote>,
    indent_columns: u32,
) -> RenderBlock {
    let heading = SharedString::from(heading);
    Arc::new(move |block_cx| {
        let editor = editor.clone();
        let start = range.start;
        let note = note.clone();
        let text_color = block_cx.app.theme().colors().text;
        let link_color = block_cx.app.theme().colors().text_accent;
        let warning_color = block_cx.app.theme().status().warning;
        let look = Look::of_weak(&editor, block_cx.app);
        let entry_gap = match look {
            Look::Writing => look.text_size(block_cx.app) * 1.2,
            Look::Reading => Measures::new(block_cx.app).between_paragraphs(),
        };
        let heading_metrics = look.heading(REFERENCES_LEVEL, block_cx.app);
        let heading_color = look.heading_color(REFERENCES_LEVEL, block_cx.app);
        let room = TextRoom::of(&editor, indent_columns, block_cx);
        let text_width = room.width;
        div()
            .pl(room.left)
            .w(block_cx.max_width)
            .flex()
            .flex_col()
            .cursor(reading::widget_cursor(&editor, block_cx.app))
            .text_color(text_color)
            .on_mouse_down(
                MouseButton::Left,
                reveal_source_on_mouse_down(editor, start),
            )
            .child(
                div()
                    .w(text_width)
                    .map(|this| match look {
                        Look::Writing => this.text_xl().font_weight(FontWeight::BOLD).pb_2(),
                        Look::Reading => this
                            .text_size(heading_metrics.font_size)
                            .line_height(heading_metrics.content_line_height)
                            .font_weight(heading_metrics.text.font_weight)
                            .text_color(heading_color)
                            .pb(Measures::new(block_cx.app).below_heading()),
                    })
                    .child(heading.clone()),
            )
            // Entries wrap at the body's line height and sit Typst's
            // paragraph spacing (1.2em) apart: enough that the next work
            // starts visibly after a long author list, less than the blank
            // line between body paragraphs.
            .children(items.iter().enumerate().map(|(index, (_, text))| {
                div()
                    .w(text_width)
                    .line_height(block_cx.line_height)
                    .when(index + 1 < items.len(), |this| this.pb(entry_gap))
                    .child(text.clone())
            }))
            .when_some(note, |this, note| {
                let url = note.url.clone();
                this.child(
                    div()
                        .w(text_width)
                        .pt_1()
                        .flex()
                        .flex_col()
                        .items_start()
                        .text_color(warning_color)
                        .child(note.text)
                        .child(
                            div()
                                .id("mdlp-references-note-link")
                                .cursor_pointer()
                                .text_color(link_color)
                                .underline()
                                .child(note.link_label)
                                // The block above reveals the heading's source
                                // on mouse down; the link must not.
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(move |_, _, cx| cx.open_url(&url)),
                        ),
                )
            })
            .into_any_element()
    })
}

/// Quarto's cross-reference kinds (`@fig-plot`, `@tbl-results`, …), whose
/// keys share the citation syntax: <https://quarto.org/docs/authoring/cross-references.html>.
pub(super) fn is_quarto_cross_reference(key: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "fig", "tbl", "lst", "sec", "eq", "tip", "nte", "wrn", "imp", "cau", "thm", "lem", "cor",
        "prp", "cnj", "def", "exm", "exr", "sol", "rem", "alg",
    ];
    // Quarto capitalizes the label for a reference that opens a sentence:
    // `@Fig-plot` renders as "Figure 1".
    key.split_once('-').is_some_and(|(prefix, rest)| {
        !rest.is_empty() && PREFIXES.contains(&prefix.to_ascii_lowercase().as_str())
    })
}

/// Byte ranges (relative to a citation group's inner text, `@` included) of
/// the valid pandoc citation keys it contains. An `@` only starts a key at an
/// item boundary — the group start, after whitespace, `;`, or a `-` (author
/// suppression) — so an email address in brackets does not read as a
/// citation. Key syntax follows pandoc: a leading alphanumeric or `_`, then
/// alphanumerics with internal punctuation.
pub(super) fn citation_keys(inner: &str) -> Vec<Range<usize>> {
    let mut keys = Vec::new();
    for (at, _) in inner.match_indices('@') {
        let boundary = match inner[..at].chars().last() {
            None => true,
            Some(character) => character.is_whitespace() || character == ';' || character == '-',
        };
        if !boundary {
            continue;
        }
        let after = &inner[at + 1..];
        let mut length = 0;
        for character in after.chars() {
            let internal_punctuation = matches!(
                character,
                ':' | '.' | '#' | '$' | '%' | '&' | '-' | '+' | '?' | '<' | '>' | '~' | '/'
            );
            if character.is_ascii_alphanumeric() || character == '_' || internal_punctuation {
                length += character.len_utf8();
            } else {
                break;
            }
        }
        // Punctuation is only valid inside a key, not at its edges.
        let key = after[..length].trim_end_matches(|character: char| {
            !(character.is_ascii_alphanumeric() || character == '_')
        });
        if key.is_empty()
            || !key
                .chars()
                .next()
                .is_some_and(|character| character.is_ascii_alphanumeric() || character == '_')
        {
            continue;
        }
        keys.push(at..at + 1 + key.len());
    }
    keys
}

pub(super) fn is_references_heading(title: &str) -> bool {
    matches!(
        title.trim().to_ascii_lowercase().as_str(),
        "references" | "bibliography" | "works cited" | "reference list"
    )
}

/// Renders the note's citations in its CSL style (the frontmatter `csl:`
/// key, else APA): every group whose keys all resolve becomes a concealed
/// span drawn as the in-text form, and the reference-list heading, when the
/// note has one, becomes a block that also lists the cited works. One pass
/// renders both so numbered styles agree between marks and list.
pub(super) fn attach_citation_rendering(markers: &mut MarkerSet, editor: &Editor, cx: &mut App) {
    if markers.citation_groups.is_empty() && markers.bare_citations.is_empty() {
        return;
    }
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let head_end = MultiBufferOffset(snapshot.len().0.min(FRONTMATTER_SCAN_BYTES));
    let head: String = snapshot
        .text_for_range(MultiBufferOffset(0)..head_end)
        .collect();
    let source = citations::document_style_source(&head);
    let search_dirs = editor
        .buffer()
        .read(cx)
        .as_singleton()
        .map(|buffer| citations::style_search_dirs(buffer.read(cx), cx))
        .unwrap_or_default();
    let Some(fs) = editor
        .project()
        .map(|project| project.read(cx).fs().clone())
    else {
        return;
    };
    let Some(resolved) = citations::resolve_style(source.as_ref(), &search_dirs, fs, cx) else {
        return;
    };
    let style = resolved.style;
    let style_problem = resolved.problem;
    let bibliography = Bibliography::global(cx);
    let bibliography = bibliography.read(cx);

    // Every group in document order, bracketed and bare alike.
    let mut groups: Vec<(Range<Anchor>, bool)> = markers
        .citation_groups
        .iter()
        .map(|range| (range.clone(), true))
        .chain(
            markers
                .bare_citations
                .iter()
                .map(|range| (range.clone(), false)),
        )
        .collect();
    groups.sort_by_key(|(range, _)| range.start.to_offset(&snapshot));

    // A group renders when its keys all resolve and its syntax has a slot in
    // the renderer; otherwise its chips stay as they are.
    let parsed: Vec<(Range<Anchor>, Option<Vec<citation_group::Item>>)> = groups
        .into_iter()
        .map(|(range, bracketed)| {
            let text: String = snapshot.text_for_range(range.clone()).collect();
            let items = citation_group::parse(&text, bracketed).filter(|items| {
                items
                    .iter()
                    .all(|item| bibliography.entry_for_rendering(&item.key).is_some())
            });
            (range, items)
        })
        .collect();
    let cite_groups: Vec<Vec<citations::CiteItem<'_>>> = parsed
        .iter()
        .filter_map(|(_, items)| items.as_ref())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    Some(citations::CiteItem {
                        entry: bibliography.entry_for_rendering(&item.key)?,
                        locator: item.locator.clone(),
                        form: item.form,
                    })
                })
                .collect()
        })
        .collect();
    if cite_groups.is_empty() {
        return;
    }
    let rendered = citations::render_document(&cite_groups, &style);

    let mut rendered_citations = rendered.citations.into_iter();
    for (range, items) in &parsed {
        if items.is_none() {
            continue;
        }
        let Some(text) = rendered_citations.next() else {
            break;
        };
        let start = range.start.to_offset(&snapshot);
        let end = range.end.to_offset(&snapshot);
        // The group's own bracket concealments would nest inside this one.
        markers.inline.retain(|marker| {
            let marker_start = marker.range.start.to_offset(&snapshot);
            let marker_end = marker.range.end.to_offset(&snapshot);
            !(start <= marker_start && marker_end <= end)
        });
        markers.inline.push(InlineMarker {
            range: range.clone(),
            kind: InlineKind::Citation {
                rendered: SharedString::from(text),
            },
        });
    }

    let Some(heading) = markers.references_heading.clone() else {
        return;
    };
    if rendered.bibliography.is_empty() {
        return;
    }
    let items = rendered
        .bibliography
        .into_iter()
        .map(|(key, text)| (SharedString::from(key), SharedString::from(text)))
        .collect::<Vec<_>>();
    let note = style_problem.map(|problem| ReferencesNote {
        text: SharedString::from(problem.message),
        link_label: SharedString::from(problem.link_label),
        url: SharedString::from(problem.url),
    });
    if let Some(marker) = markers
        .blocks
        .iter_mut()
        .find(|block| block.range == heading)
    {
        marker.height_estimate = 2 + items.len() as u32 * 3 + u32::from(note.is_some());
        marker.kind = BlockRenderKind::References { items, note };
    }
}

/// Reading a pandoc citation group into its items.
mod citation_group {
    pub struct Item {
        pub key: String,
        pub locator: Option<(citations::Locator, String)>,
        pub form: citations::CiteForm,
    }

    /// `[@a, p. 3; -@b]` or a bare `@a`. `None` when any part is not
    /// `[-]@key[, locator]`, e.g. a prefix like `[see @a]`, which the
    /// renderer has no slot for.
    pub fn parse(text: &str, bracketed: bool) -> Option<Vec<Item>> {
        let inner = if bracketed {
            text.strip_prefix('[')?.strip_suffix(']')?
        } else {
            text
        };
        let mut items = Vec::new();
        for part in inner.split(';') {
            let part = part.trim();
            let (form, rest) = match part.strip_prefix('-') {
                Some(rest) => (citations::CiteForm::YearOnly, rest),
                None if bracketed => (citations::CiteForm::Normal, part),
                None => (citations::CiteForm::Prose, part),
            };
            let rest = rest.strip_prefix('@')?;
            let key_end = rest
                .find(|character: char| {
                    !(character.is_ascii_alphanumeric()
                        || matches!(
                            character,
                            '_' | ':'
                                | '.'
                                | '#'
                                | '$'
                                | '%'
                                | '&'
                                | '-'
                                | '+'
                                | '?'
                                | '<'
                                | '>'
                                | '~'
                                | '/'
                        ))
                })
                .unwrap_or(rest.len());
            let key = rest[..key_end].trim_end_matches([
                ':', '.', '#', '$', '%', '&', '+', '?', '<', '>', '~', '/', '-',
            ]);
            if key.is_empty() {
                return None;
            }
            let locator = match citations::parse_cite_suffix(&rest[key.len()..]) {
                citations::CiteSuffix::None => None,
                citations::CiteSuffix::Locator(kind, value) => Some((kind, value)),
                citations::CiteSuffix::Unsupported => return None,
            };
            items.push(Item {
                key: key.to_string(),
                locator,
                form,
            });
        }
        (!items.is_empty()).then_some(items)
    }
}

/// How much of the buffer's head is scanned for a frontmatter `csl:` key.
pub(super) const FRONTMATTER_SCAN_BYTES: usize = 4096;
