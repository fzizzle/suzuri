//! Notes inside a note.

use crate::{
    LivePreviewAddon, PageClick as _,
    callout_block::{CalloutBodyEditor, note_editor},
    links::{open_wikilink, resolve_embed_target},
    note_files::{self, OpenIn},
    reading, recompute, sections,
};
use collections::HashMap;
use editor::{Editor, display_map::RenderBlock};
use gpui::{App, AppContext as _, Entity, SharedString, WeakEntity, Window};
use project::Project;
use std::{path::Path, path::PathBuf, sync::Arc};
use suzuri_note_text::WikilinkTarget;
use ui::prelude::*;

/// Identity of a rendered formula. Two formulas that agree on every field
/// rasterize identically, so the cache is shared across editors: the same
/// equation in two panes is typeset once.
/// Drops the cached transclusions a set of changed notes invalidates, and
/// reports whether anything was dropped. Creating a note also drops every
/// `Missing` entry: that creation may be exactly what an unresolved target
/// was waiting for. The name of an embed can lead to the new note as well, in
/// place of one of that name in another folder.
pub(super) fn evict_embeds(changed: &[PathBuf], note_created: bool, cx: &mut App) -> bool {
    let cache = cx.default_global::<EmbedCache>();
    let before = cache.entries.len();
    cache.entries.retain(|key, entry| match entry {
        EmbedEntry::Ready { absolute, .. }
        | EmbedEntry::MissingSection { absolute }
        | EmbedEntry::MissingBlock { absolute }
        | EmbedEntry::Unreadable { absolute } => {
            let target = WikilinkTarget::new(&key.target).filter(|_| note_created);
            !changed.iter().any(|path| {
                path == absolute || target.as_ref().is_some_and(|name| name.can_lead_to(path))
            })
        }
        EmbedEntry::Missing => !note_created,
        EmbedEntry::Pending(_) => true,
    });
    cache.entries.len() != before
}

/// Identifies one note transclusion's content. The embedding note's folder
/// takes part in the key so that two vaults open at once, each with their own
/// `Index.md`, do not share an entry.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct EmbedKey {
    pub(super) source_directory: Option<PathBuf>,
    pub(super) target: String,
    pub(super) section: Option<String>,
}

pub(super) enum EmbedEntry {
    /// Holds every editor showing the embed, since all of them have to redraw
    /// when the load lands, not just the one that started it.
    Pending(Vec<WeakEntity<Editor>>),
    /// The target resolved and loaded. `absolute` is kept so a change on disk
    /// can evict exactly this entry, and so the card's header can open the
    /// note it is showing.
    Ready {
        body: SharedString,
        /// The whole note, when `body` embeds a section of it.
        note_text: SharedString,
        absolute: PathBuf,
    },
    /// The target resolved, but has no such heading.
    MissingSection { absolute: PathBuf },
    /// The target resolved, but has no such block.
    MissingBlock { absolute: PathBuf },
    /// The target resolved, but could not be read.
    Unreadable { absolute: PathBuf },
    /// No note in the project answers to this target.
    Missing,
}

/// Loaded transclusions, shared across editors: the same note embedded from
/// two places is read once. Entries are evicted when their file changes on
/// disk, and every `Missing` entry is dropped whenever a markdown file is
/// created, since that creation may be what the target was waiting for.
#[derive(Default)]
pub(super) struct EmbedCache {
    pub(super) entries: HashMap<EmbedKey, EmbedEntry>,
    pub(super) readers: HashMap<EmbedKey, usize>,
}

impl EmbedCache {
    pub(super) fn release(&mut self, key: &EmbedKey) {
        if let Some(count) = self.readers.get_mut(key) {
            *count -= 1;
            if *count == 0 {
                self.readers.remove(key);
                // Keep one in-flight request if the note is reopened immediately.
                if !matches!(self.entries.get(key), Some(EmbedEntry::Pending(_))) {
                    self.entries.remove(key);
                }
            }
        }
    }
}

impl gpui::Global for EmbedCache {}

/// Cap on nested transclusions so non-cyclic chains cannot nest editors
/// arbitrarily deep.
pub(super) const MAX_EMBED_DEPTH: usize = 6;

/// What `apply_decorations` found in the cache for one embed, carried to the
/// render closure. Distinct from [`EmbedEntry`] because the widget needs an
/// owned snapshot, not a borrow of the global.
#[derive(Clone, PartialEq)]
pub(super) enum EmbedState {
    Covered {
        absolute: Option<PathBuf>,
    },
    Loading,
    Missing,
    /// `absolute` is the note to open, or `None` for a section of the same note.
    Recursive {
        absolute: Option<PathBuf>,
    },
    Ready {
        body: SharedString,
        note_text: SharedString,
        absolute: PathBuf,
    },
    /// A section of the note the embed is written in.
    OwnSection {
        body: SharedString,
    },
    MissingSection,
    MissingBlock,
    Unreadable,
}

impl EmbedState {
    /// The folder an embedded note's relative image paths resolve against:
    /// the embedded note's own, since that is where its author wrote them,
    /// not the folder of the note embedding it.
    pub(super) fn image_base_directory(
        &self,
        embedding_directory: Option<&Path>,
    ) -> Option<PathBuf> {
        match self {
            Self::Ready { absolute, .. } => absolute.parent().map(Path::to_path_buf),
            Self::Covered { .. }
            | Self::Loading
            | Self::Missing
            | Self::Recursive { .. }
            | Self::OwnSection { .. }
            | Self::MissingSection
            | Self::MissingBlock
            | Self::Unreadable => embedding_directory.map(Path::to_path_buf),
        }
    }
}

/// Reads an embed's state, starting the load if this is the first time it has
/// been asked for. The editor is recomputed when the load lands, which is what
/// gets the loaded body onto the screen.
pub(super) fn embed_state(
    key: EmbedKey,
    project: Option<Entity<Project>>,
    editor: WeakEntity<Editor>,
    cx: &mut App,
) -> EmbedState {
    let entry = cx.default_global::<EmbedCache>().entries.get_mut(&key);
    let known_missing = matches!(entry, Some(EmbedEntry::Missing));
    if let Some(entry) = entry
        && !known_missing
    {
        return match entry {
            EmbedEntry::Pending(waiting) => {
                if !waiting.contains(&editor) {
                    waiting.push(editor);
                }
                EmbedState::Loading
            }
            EmbedEntry::Missing => EmbedState::Missing,
            EmbedEntry::MissingSection { .. } => EmbedState::MissingSection,
            EmbedEntry::MissingBlock { .. } => EmbedState::MissingBlock,
            EmbedEntry::Unreadable { .. } => EmbedState::Unreadable,
            EmbedEntry::Ready {
                body,
                note_text,
                absolute,
            } => EmbedState::Ready {
                body: body.clone(),
                note_text: note_text.clone(),
                absolute: absolute.clone(),
            },
        };
    }
    // Without a project there is no vault to resolve a note name against.
    let Some(project) = project else {
        return EmbedState::Missing;
    };

    let source_directory = key.source_directory.as_deref();
    let resolved = if known_missing {
        None
    } else {
        resolve_embed_target(&project, source_directory, &key.target, cx)
    };
    let absolute = match resolved {
        Some((_, absolute)) => absolute,
        None => {
            let lookup = note_files::find_note(
                &key.target,
                source_directory,
                Some(&project),
                editor.clone(),
                cx,
            );
            if !known_missing {
                cx.global_mut::<EmbedCache>()
                    .entries
                    .insert(key.clone(), EmbedEntry::Missing);
            }
            match lookup {
                note_files::Lookup::Found(absolute) => absolute,
                note_files::Lookup::Searching => return EmbedState::Loading,
                note_files::Lookup::Missing => return EmbedState::Missing,
            }
        }
    };

    cx.global_mut::<EmbedCache>()
        .entries
        .insert(key.clone(), EmbedEntry::Pending(vec![editor]));
    let fs = project.read(cx).fs().clone();
    cx.spawn(async move |cx| {
        let loaded = cx
            .background_spawn({
                let absolute = absolute.clone();
                async move { fs.load(&absolute).await }
            })
            .await;
        cx.update(|cx| {
            let cache = cx.global_mut::<EmbedCache>();
            if !cache.readers.contains_key(&key) {
                cache.entries.remove(&key);
                return;
            }
            let entry = match loaded {
                Ok(text) => {
                    let body = match &key.section {
                        Some(section) => embed_section(&text, section),
                        None => Some(without_properties(&text).to_string()),
                    };
                    match body {
                        Some(body) => EmbedEntry::Ready {
                            note_text: if sections::embeds_own_section(&body) {
                                SharedString::from(text)
                            } else {
                                SharedString::default()
                            },
                            body: SharedString::from(body),
                            absolute,
                        },
                        None if key
                            .section
                            .as_deref()
                            .and_then(sections::block_id)
                            .is_some() =>
                        {
                            EmbedEntry::MissingBlock { absolute }
                        }
                        None => EmbedEntry::MissingSection { absolute },
                    }
                }
                Err(_) => EmbedEntry::Unreadable { absolute },
            };
            let previous = cache.entries.insert(key, entry);
            if let Some(EmbedEntry::Pending(waiting)) = previous {
                for editor in waiting.iter().filter_map(WeakEntity::upgrade) {
                    editor.update(cx, recompute);
                }
            }
        });
    })
    .detach();

    EmbedState::Loading
}

/// A lowercase heading title as a GitHub-style anchor slug: punctuation
/// dropped, whitespace and hyphens collapsed to single hyphens.
pub(super) fn heading_slug(title: &str) -> String {
    let mut slug = String::with_capacity(title.len());
    let mut pending_hyphen = false;
    for character in title.chars() {
        if character.is_alphanumeric() || character == '_' {
            if pending_hyphen && !slug.is_empty() {
                slug.push('-');
            }
            pending_hyphen = false;
            slug.push(character);
        } else if character.is_whitespace() || character == '-' {
            pending_hyphen = true;
        }
    }
    slug
}

/// An ATX heading's level and trimmed title, or `None` for any other line.
pub(super) fn heading_title(line: &str) -> Option<(usize, &str)> {
    let hashes = line
        .chars()
        .take_while(|character| *character == '#')
        .count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    line.get(hashes..)
        .map(str::trim)
        .map(|title| (hashes, title))
}

/// An embed shows a note's text, without the properties at its top.
pub(super) fn without_properties(text: &str) -> &str {
    suzuri_note_text::without_properties(text)
}

/// The part of a note an embed's `#section` names, ready to be drawn as a note
/// of its own. Returns `None` when the note has no such section, which the card
/// reports rather than silently embedding everything.
pub(super) fn embed_section(text: &str, section: &str) -> Option<String> {
    let range = sections::section_range(text, section)?;
    Some(sections::section_body(text, range))
}

/// Opens the note a transclusion is showing, in the workspace the embedding
/// editor belongs to.
fn open_embedded_note(
    editor: &WeakEntity<Editor>,
    path: PathBuf,
    window: &mut Window,
    cx: &mut App,
) {
    let editor = &note_editor(editor, cx);
    let Some(workspace) = editor
        .read_with(cx, |editor, _| editor.workspace())
        .ok()
        .flatten()
    else {
        return;
    };
    workspace.update(cx, |workspace, cx| {
        note_files::open_file(workspace, path, OpenIn::Place, window, cx).detach_and_log_err(cx);
    });
}

/// Renders a note transclusion as a card: a header naming the note, which
/// opens it, over the note's own markdown.
///
/// The body is loaded asynchronously, so the card also has to draw the two
/// states that are not content — still loading, and no such note — rather
/// than collapsing to nothing and leaving the reader with a blank line where
/// they wrote an embed.
pub(super) fn render_embed_block(
    state: EmbedState,
    label: SharedString,
    body: Option<CalloutBodyEditor>,
    editor: WeakEntity<Editor>,
    indent_columns: u32,
) -> RenderBlock {
    Arc::new(move |block_cx| {
        let colors = block_cx.app.theme().colors();
        let border_color = reading::page::embed_line_color(&editor, block_cx.app);
        let muted_color = colors.text_muted;
        let accent_color = colors.text_accent;
        let gutter_width =
            block_cx.margins.gutter.full_width() + block_cx.em_width * indent_columns as f32;
        let header_id = block_cx.block_id;
        let width = crate::column::prose_width(block_cx);
        let body_element = body.as_ref().map(|body| {
            let inset = block_cx.window.rem_size() * 0.75;
            let insets = [gutter_width, inset, inset, gpui::px(1.), gpui::px(1.)];
            let width = crate::column::body_width(width, &insets, block_cx.window);
            body.render(width, block_cx.window, block_cx.app)
        });
        let open_editor = editor.clone();
        let open_path = match &state {
            EmbedState::Ready { absolute, .. } => Some(absolute.clone()),
            EmbedState::Covered { absolute } | EmbedState::Recursive { absolute } => {
                absolute.clone()
            }
            EmbedState::Loading
            | EmbedState::Missing
            | EmbedState::OwnSection { .. }
            | EmbedState::MissingSection
            | EmbedState::MissingBlock
            | EmbedState::Unreadable => None,
        };
        // The label of a section of the same note is the section's name.
        let own_section = matches!(
            &state,
            EmbedState::OwnSection { .. } | EmbedState::Recursive { absolute: None }
        )
        .then(|| SharedString::from(format!("#{label}")));
        // Accent color promises a click. A target that has not resolved has
        // nothing to open, so its header recedes instead of lying.
        let label_color = if open_path.is_some() || own_section.is_some() {
            accent_color
        } else {
            muted_color
        };

        div()
            .pl(gutter_width)
            .w(width)
            .cursor(reading::widget_cursor(&editor, block_cx.app))
            .child(
                v_flex()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .border_1()
                    .border_color(border_color)
                    .rounded_md()
                    .child(
                        h_flex()
                            .id(header_id)
                            .debug_selector({
                                let label = label.clone();
                                move || format!("mdlp-embed-header-{label}")
                            })
                            .gap_1p5()
                            .items_center()
                            .when_some(open_path, |this, path| {
                                // Opening the note is the header's job, so it
                                // claims the click before the editor
                                // reveals the embed's source.
                                this.on_page_click(move |_, window, cx| {
                                    open_embedded_note(&open_editor, path.clone(), window, cx);
                                })
                            })
                            .when_some(own_section, |this, target| {
                                let editor = editor.clone();
                                this.on_page_click(move |_, window, cx| {
                                    open_wikilink(&editor, &target, window, cx);
                                })
                            })
                            .child(
                                Icon::new(IconName::Link)
                                    .size(IconSize::XSmall)
                                    .color(Color::Custom(muted_color)),
                            )
                            .child(
                                div()
                                    .text_size(
                                        block_cx
                                            .window
                                            .text_style()
                                            .font_size
                                            .to_pixels(block_cx.window.rem_size())
                                            * 0.9,
                                    )
                                    .text_color(label_color)
                                    .child(label.clone()),
                            ),
                    )
                    .map(|this| match (&state, body_element) {
                        (EmbedState::Ready { .. } | EmbedState::OwnSection { .. }, element) => {
                            this.children(element)
                        }
                        (state, _) => {
                            let message = match state {
                                EmbedState::Covered { .. } => "Part of this note is covered.",
                                EmbedState::Recursive { .. } => "Recursive embed.",
                                EmbedState::Missing => {
                                    "No note in this project answers to that name."
                                }
                                EmbedState::MissingSection => "This note has no such section.",
                                EmbedState::MissingBlock => "This note has no such block.",
                                EmbedState::Unreadable => "This note cannot be read.",
                                _ => "Loading\u{2026}",
                            };
                            this.child(div().text_color(muted_color).child(message))
                        }
                    }),
            )
            .into_any_element()
    })
}

pub(super) fn embed_ancestors(editor: &Editor, cx: &App) -> Vec<PathBuf> {
    if let Some(parent) = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.callout.as_ref())
    {
        return parent.embed_ancestors.clone();
    }
    editor
        .buffer()
        .read(cx)
        .as_singleton()
        .and_then(|buffer| buffer.read(cx).file().cloned())
        .and_then(|file| Some(file.as_local()?.abs_path(cx)))
        .into_iter()
        .collect()
}
