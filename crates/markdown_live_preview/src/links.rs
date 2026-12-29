//! Links in a note: what they name, and opening them.

use crate::{
    LivePreviewAddon,
    callout_block::{callout_parent, editor_source_note, note_editor},
    is_note_extension,
    markdown_block::code_span_ranges,
    markers::LinkDestination,
    missing_links::say_missing,
    note_files::{self, OpenIn},
    pdf_page, reading, sections,
    tables::cell_math_ranges,
};
use editor::Editor;
use gpui::{App, Context, Entity, WeakEntity, Window};
use multi_buffer::MultiBufferOffset;
use project::{Project, ProjectPath};
use std::{borrow::Cow, path::Path, path::PathBuf};
use ui::prelude::*;
use util::ResultExt as _;

/// Resolves a wikilink target to a note, the way Obsidian does: a target that
/// spells out a path is matched against the whole relative path first, and a
/// bare name is matched by file stem, preferring a note beside the embedding
/// one and then the shallowest match. The `.md` extension is implied.
pub(super) fn resolve_embed_target(
    project: &Entity<Project>,
    source_directory: Option<&Path>,
    target: &str,
    cx: &App,
) -> Option<(ProjectPath, PathBuf)> {
    let target = WikilinkTarget::new(target)?;

    let mut best: Option<(u32, usize, ProjectPath, PathBuf)> = None;
    for worktree in project.read(cx).worktrees(cx) {
        let worktree_id = worktree.read(cx).id();
        let worktree = worktree.read(cx);
        for entry in worktree.entries(false, 0) {
            if !entry.is_file() || !entry.path.extension().is_some_and(is_note_extension) {
                continue;
            }
            let Some(rank) = target.rank(entry.path.as_unix_str(), entry.path.file_stem(), || {
                source_directory.is_some_and(|directory| {
                    worktree.absolutize(&entry.path).parent() == Some(directory)
                })
            }) else {
                continue;
            };
            let depth = entry.path.components().count();
            let better = best.as_ref().is_none_or(|(best_rank, best_depth, ..)| {
                (rank, depth) < (*best_rank, *best_depth)
            });
            if better {
                let absolute = worktree.absolutize(&entry.path);
                let path = ProjectPath {
                    worktree_id,
                    path: entry.path.clone(),
                };
                best = Some((rank, depth, path, absolute));
            }
        }
    }
    best.map(|(_, _, path, absolute)| (path, absolute))
}

/// A wikilink's note name, prepared for matching against the project's
/// notes. The note graph resolves links through this too, so the note a
/// link opens and the note the graph draws it to are always the same one.
pub struct WikilinkTarget {
    path: String,
    stem: String,
}

impl WikilinkTarget {
    /// `target` is what precedes any `#heading` or `|alias`.
    pub fn new(target: &str) -> Option<Self> {
        let path = Self::key(target.trim());
        Some(Self {
            stem: Path::new(&path).file_stem()?.to_str()?.to_string(),
            path,
        })
    }

    /// A link or the path of a note, in small letters and without `.md`, to be compared.
    pub fn key(path: &str) -> String {
        path.to_lowercase().trim_end_matches(".md").to_string()
    }

    /// The lowercase path a note must have, without `.md`, to match in full.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The lowercase file stem a note must have to match by name.
    pub fn stem(&self) -> &str {
        &self.stem
    }

    /// How well the note at `relative_path` (a note's path in its
    /// worktree, with `/` separators) answers to this target; lower is
    /// better and `None` is no match. Among equal ranks the note fewest
    /// folders deep wins, then the first one found.
    pub fn rank(
        &self,
        relative_path: &str,
        stem: Option<&str>,
        beside: impl FnOnce() -> bool,
    ) -> Option<u32> {
        if Self::key(relative_path) == self.path {
            Some(0)
        } else if stem.map(str::to_lowercase).as_deref() == Some(self.stem.as_str()) {
            Some(if beside() { 1 } else { 2 })
        } else {
            None
        }
    }

    /// Whether this target can lead to the note at this path from the root of the disk.
    pub(crate) fn can_lead_to(&self, absolute: &Path) -> bool {
        let path = absolute.to_string_lossy();
        let stem = absolute.file_stem().and_then(|stem| stem.to_str());
        self.rank(&path, stem, || false).is_some()
            || Path::new(&Self::key(&path)).ends_with(&self.path)
    }
}

pub(super) fn buffer_base_directory(editor: &Editor, cx: &App) -> Option<PathBuf> {
    if let Some(callout) = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.callout.as_ref())
    {
        return callout.base_directory.clone();
    }
    if let Some(note) = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.version_of.as_deref())
    {
        return note.parent().map(Path::to_path_buf);
    }
    let buffer = editor.buffer().read(cx).as_singleton()?;
    let file = buffer.read(cx).file()?;
    let local = file.as_local()?;
    let mut path = local.abs_path(cx);
    path.pop();
    Some(path)
}

/// The destination scheme a wikilink in a block widget's markdown (a table
/// cell, a callout, an embed) is rewritten to, so the widget's link click can
/// tell it from a markdown link and open the note by name, as clicking a
/// wikilink in the body does.
pub(super) const RENDERED_WIKILINK_SCHEME: &str = "suzuri-wikilink:";

/// Wikilinks are concealed on the buffer text by `scan_wikilinks`, but a
/// table cell, callout body, or embed is rendered by the markdown crate,
/// which has no wikilink support, so the raw `[[..]]` would reach the screen.
/// Rewrite each to a markdown link labeled with the text concealment shows,
/// which the widget can open. A target or label that markdown link syntax
/// cannot carry falls back to the plain display text.
pub(super) fn wikilink_link_text(text: &str) -> Cow<'_, str> {
    replace_wikilinks(text, |inner, display| {
        let target = match inner.find('|') {
            // Inside a pipe table the alias pipe is escaped as `\|`.
            Some(pipe) => inner[..pipe].trim_end_matches('\\'),
            None => inner,
        }
        .trim();
        let carries = |text: &str, forbidden: &[char]| !text.contains(forbidden);
        if target.is_empty()
            || !carries(target, &['<', '>', '\\'])
            || !carries(display, &['[', ']'])
        {
            return display.to_string();
        }
        format!("[{display}](<{RENDERED_WIKILINK_SCHEME}{target}>)")
    })
}

/// What a wikilink without an alias shows: the names in its target, without the signs that make an
/// address of them. `Note#Part` is `Note › Part`, `#Part` in the same note is `Part`, and the mark
/// of a block (`#^id`), which nobody is meant to read, is left out.
pub(super) fn wikilink_words(target: &str) -> Cow<'_, str> {
    let target = target.trim();
    let Some((file, places)) = target.split_once('#') else {
        return Cow::Borrowed(target);
    };
    let file = file.trim();
    if let Some((_, page_index, false)) = pdf_page::pdf_embed_target(target) {
        return Cow::Owned(format!("{file}, page {}", page_index + 1));
    }
    let names = std::iter::once(file)
        .chain(places.split('#').map(str::trim))
        .filter(|name| !name.is_empty() && !name.starts_with('^'))
        .collect::<Vec<_>>();
    match names.as_slice() {
        [] if places.contains('^') => Cow::Borrowed("here"),
        [] => Cow::Borrowed(target),
        [name] => Cow::Borrowed(*name),
        names => Cow::Owned(names.join(" \u{203a} ")),
    }
}

/// Rewrites each `[[..]]` in `text` to `replacement(inner, display)`, where
/// `display` is what concealment shows for it. Embeds (`![[..]]`) and code
/// spans are left raw, matching `scan_wikilinks`.
pub(super) fn replace_wikilinks(
    text: &str,
    replacement: impl Fn(&str, &str) -> String,
) -> Cow<'_, str> {
    if !text.contains("[[") {
        return Cow::Borrowed(text);
    }
    let code_spans = code_span_ranges(text);
    let formulas = cell_math_ranges(text);
    let mut out = String::new();
    let mut copied = 0;
    let mut search_from = 0;
    while let Some(open_offset) = text[search_from..].find("[[") {
        let open = search_from + open_offset;
        let Some(close_offset) = text[open + 2..].find("]]") else {
            break;
        };
        let close = open + 2 + close_offset;
        search_from = close + 2;

        let inner = &text[open + 2..close];
        if inner.is_empty() || inner.contains('\n') || inner.contains("[[") {
            continue;
        }
        if text[..open].ends_with('!') {
            continue;
        }
        if code_spans
            .iter()
            .any(|span| span.start < close + 2 && open < span.end)
            || formulas.iter().any(|(math, _)| math.contains(&open))
        {
            continue;
        }

        // `[[target|alias]]` shows the alias.
        let display = match inner.find('|') {
            Some(pipe) => Cow::Borrowed(&inner[pipe + 1..]),
            None => wikilink_words(inner),
        };
        out.push_str(&text[copied..open]);
        out.push_str(&replacement(inner, &display));
        copied = close + 2;
    }
    if copied == 0 {
        return Cow::Borrowed(text);
    }
    out.push_str(&text[copied..]);
    Cow::Owned(out)
}

/// Opens a link clicked in markdown that a block widget renders: a table
/// cell, a callout body, or an embedded note. `source_note` is the absolute
/// path of the note that markdown came from when it is not the editor's own,
/// as for an embed, so its relative links resolve where its author wrote them.
pub(super) fn open_rendered_link(
    editor: &WeakEntity<Editor>,
    destination: &str,
    source_note: Option<&Path>,
    window: &mut Window,
    cx: &mut App,
) {
    if let Some(target) = destination.strip_prefix(RENDERED_WIKILINK_SCHEME) {
        open_wikilink(editor, target, window, cx);
        return;
    }
    let Some(source_note) = source_note else {
        open_markdown_link(editor, destination, window, cx);
        return;
    };
    // `[text](#heading)` in an embed names a heading of the embedded note,
    // not of the note embedding it.
    let destination = destination.trim();
    let destination = match (destination.starts_with('#'), source_note.file_name()) {
        (true, Some(file_name)) => format!(
            "{}{destination}",
            urlencoding::encode(&file_name.to_string_lossy())
        ),
        _ => destination.to_string(),
    };
    open_markdown_link_from(
        OpenIn::Place,
        editor,
        &destination,
        source_note.parent().map(Path::to_path_buf),
        window,
        cx,
    );
}

pub(super) fn open_link(
    editor: &WeakEntity<Editor>,
    destination: &LinkDestination,
    window: &mut Window,
    cx: &mut App,
) {
    open_link_in(OpenIn::Place, editor, destination, window, cx);
}

pub(super) fn open_link_in(
    place: OpenIn,
    editor: &WeakEntity<Editor>,
    destination: &LinkDestination,
    window: &mut Window,
    cx: &mut App,
) {
    match destination {
        LinkDestination::Wikilink(target) => open_wikilink_in(place, editor, target, window, cx),
        LinkDestination::Markdown(destination) => {
            open_markdown_link_from(place, editor, destination, None, window, cx)
        }
    }
}

/// Opens a markdown link's destination: a URL goes to the browser, anything
/// else is a file path relative to the note (absolute paths are taken as
/// they are), opened in the workspace. A `#fragment` on a file puts the
/// cursor on the heading it names. A path with no file behind it is reported
/// in a toast rather than silently doing nothing.
pub(super) fn open_markdown_link(
    editor: &WeakEntity<Editor>,
    destination: &str,
    window: &mut Window,
    cx: &mut App,
) {
    open_markdown_link_from(OpenIn::Place, editor, destination, None, window, cx);
}

pub(super) fn has_scheme(destination: &str) -> bool {
    destination.split_once(':').is_some_and(|(scheme, _)| {
        !scheme.is_empty()
            && scheme
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || "+-.".contains(character))
    })
}

/// `open_markdown_link`, resolving a relative path against `base_directory`
/// instead of the editor's note when one is given.
fn open_markdown_link_from(
    place: OpenIn,
    editor: &WeakEntity<Editor>,
    destination: &str,
    base_directory: Option<PathBuf>,
    window: &mut Window,
    cx: &mut App,
) {
    let source_note = editor_source_note(editor, cx);
    let base_directory = base_directory
        .or_else(|| callout_parent(editor, cx).and_then(|parent| parent.base_directory));
    let editor = &note_editor(editor, cx);
    let destination = destination.trim();
    if destination.is_empty() {
        return;
    }
    if has_scheme(destination) {
        // Through the OS, a zed:// link would reach Zed itself, since Suzuri
        // registers suzuri:// instead. Both are Suzuri's own commands here.
        if destination.starts_with("zed://") || destination.starts_with("suzuri://") {
            window.dispatch_action(
                Box::new(zed_actions::OpenZedUrl {
                    url: destination.into(),
                }),
                cx,
            );
        } else {
            cx.open_url(destination);
        }
        return;
    }

    let (path, fragment) = match destination.split_once('#') {
        Some((path, fragment)) => (path, Some(fragment.to_string())),
        None => (destination, None),
    };
    // Markdown links percent-encode spaces; the filesystem stores them raw.
    let decoded = urlencoding::decode(path)
        .map(|decoded| decoded.into_owned())
        .unwrap_or_else(|_| path.to_string());
    let Some((workspace, project, source_directory)) = editor
        .read_with(cx, |editor, cx| {
            let project = editor.project()?.clone();
            let source_directory = if let Some(base_directory) = base_directory {
                Some(base_directory)
            } else if project.read(cx).is_via_remote_server() {
                editor.buffer().read(cx).as_singleton().and_then(|buffer| {
                    let file = buffer.read(cx).file()?;
                    let source_path = file.file_system_abs_path(cx)?;
                    file.path_style(cx)
                        .parent(&source_path)
                        .map(Path::to_path_buf)
                })
            } else {
                buffer_base_directory(editor, cx)
            };
            let source_directory =
                source_directory.or_else(|| note_files::folder_of_new_notes(&project, cx));
            Some((editor.workspace()?, project, source_directory))
        })
        .ok()
        .flatten()
    else {
        return;
    };

    let origin = editor.clone();
    let missing = LinkDestination::Markdown(destination.to_string().into());
    let pdf_page_index = pdf_page::pdf_target(destination).map(|(_, page_index)| page_index);
    let path_style = project.read(cx).path_style(cx);
    let named_file = (!decoded.is_empty() && !path_style.is_absolute(Path::new(&decoded)))
        .then(|| (decoded.clone(), source_directory.clone(), editor.clone()));
    let mut has_place = true;
    let mut path = if decoded.is_empty() {
        // `[text](#heading)` stays in the current note, or opens the embedded
        // note at that heading when clicked inside a transclusion.
        let Some(source_note) = source_note else {
            if let Some(fragment) = fragment {
                editor
                    .update(cx, |editor, cx| {
                        jump_to_heading(editor, &fragment, true, window, cx)
                    })
                    .log_err();
            }
            return;
        };
        source_note
    } else {
        let path = Path::new(&decoded);
        if path_style.is_absolute(path) {
            path.to_path_buf()
        } else {
            // Nothing is there for a note that was never saved, with no folder open. That is said.
            has_place = source_directory.is_some();
            path_style.join(source_directory.unwrap_or_default(), path)
        }
    };
    let fs = project.read(cx).fs().clone();
    let is_remote = project.read(cx).is_via_remote_server();
    let resolve_remote = (has_place && is_remote).then(|| {
        project.update(cx, |project, cx| {
            project.resolve_abs_file_link(&path.to_string_lossy(), cx)
        })
    });
    window
        .spawn(cx, async move |cx| {
            let (is_file, remote_target) = if let Some(resolve_remote) = resolve_remote {
                match resolve_remote.await {
                    Ok(target) => (target.is_some(), target),
                    Err(error) => {
                        workspace.update(cx, |workspace, cx| {
                            workspace.show_error(
                                format!(
                                    "Could not resolve file link at “{}”. {error:#}",
                                    path.display()
                                ),
                                cx,
                            );
                        });
                        return Err(error);
                    }
                }
            } else {
                (has_place && fs.is_file(&path).await, None)
            };
            let found_by_name = if !is_file && let Some((name, directory, editor)) = named_file {
                let project = project.clone();
                cx.update(|_, cx| {
                    note_files::find_file_for_click(vec![name], directory, project, editor, cx)
                })?
                .await
            } else {
                None
            };
            if let Some(found) = found_by_name {
                path = found;
            } else if !is_file {
                workspace.update(cx, |workspace, cx| {
                    say_missing(workspace, &missing, cx);
                });
                return anyhow::Ok(());
            }
            let open = workspace.update_in(cx, |workspace, window, cx| {
                if let Some(target) = remote_target {
                    return workspace.open_resolved_path(target, window, cx);
                }
                note_files::open_file(workspace, path, place, window, cx)
            })?;
            let item = open.await?;
            if let Some(page_index) = pdf_page_index {
                cx.update(|window, cx| pdf_page::show_page(item.as_ref(), page_index, window, cx))?;
            }
            if let Some(fragment) = fragment
                && let Some(opened) = item.downcast::<Editor>()
            {
                let leaves_here = origin == opened;
                opened.update_in(cx, |editor, window, cx| {
                    jump_to_heading(editor, &fragment, leaves_here, window, cx)
                })?;
            }
            anyhow::Ok(())
        })
        .detach_and_log_err(cx);
}

/// Opens the note a wikilink names, resolved like an embed's target, and
/// puts the cursor on the heading when the link carries one
/// (`[[Note#Heading]]`). `[[#Heading]]` names a heading of the current note
/// and only moves the cursor. A name no note answers to is reported in a
/// toast rather than silently doing nothing.
pub(super) fn open_wikilink(
    editor: &WeakEntity<Editor>,
    target: &str,
    window: &mut Window,
    cx: &mut App,
) {
    open_wikilink_in(OpenIn::Place, editor, target, window, cx);
}

fn open_wikilink_in(
    place: OpenIn,
    editor: &WeakEntity<Editor>,
    target: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let source_note = editor_source_note(editor, cx);
    let body_directory = callout_parent(editor, cx).and_then(|parent| parent.base_directory);
    let editor = &note_editor(editor, cx);
    let (note, section) = match target.split_once('#') {
        Some((note, section)) => (note.trim(), Some(section.trim().to_string())),
        None => (target.trim(), None),
    };
    let Some((workspace, project, source_directory)) = editor
        .read_with(cx, |editor, cx| {
            Some((
                editor.workspace()?,
                editor.project()?.clone(),
                body_directory.or_else(|| buffer_base_directory(editor, cx)),
            ))
        })
        .ok()
        .flatten()
    else {
        return;
    };

    if let Some((file, page_index)) = pdf_page::pdf_target(target) {
        pdf_page::open_wikilinked_page(
            file,
            page_index,
            place,
            source_directory,
            workspace,
            editor.clone(),
            window,
            cx,
        );
        return;
    }

    let path = if note.is_empty() {
        let Some(source_note) = source_note else {
            if let Some(section) = section {
                editor
                    .update(cx, |editor, cx| {
                        jump_to_heading(editor, &section, true, window, cx)
                    })
                    .log_err();
            }
            return;
        };
        let Some(path) = project.read(cx).find_project_path(&source_note, cx) else {
            return;
        };
        path
    } else {
        let Some((path, _)) = resolve_embed_target(&project, source_directory.as_deref(), note, cx)
        else {
            note_files::open_note_by_name(
                note,
                section,
                place,
                source_directory,
                workspace,
                editor.clone(),
                window,
                cx,
            );
            return;
        };
        path
    };

    let open = workspace.update(cx, |workspace, cx| {
        let pane = place.pane(workspace, window, cx);
        workspace.open_path(path, pane, true, window, cx)
    });
    let origin = editor.clone();
    window
        .spawn(cx, async move |cx| {
            let item = open.await?;
            if let Some(section) = section
                && let Some(opened) = item.downcast::<Editor>()
            {
                let leaves_here = origin == opened;
                opened.update_in(cx, |editor, window, cx| {
                    jump_to_heading(editor, &section, leaves_here, window, cx)
                })?;
            }
            anyhow::Ok(())
        })
        .detach_and_log_err(cx);
}

/// Moves the cursor to the heading or block `section` names, scrolling it into
/// view. Markdown fragments usually spell the heading as a slug (`#my-heading`
/// for `# My Heading`), so a slug of the title matches too. A note without that
/// section is left where it is. `leaves_here` says that the link was in this note.
pub(super) fn jump_to_heading(
    editor: &mut Editor,
    section: &str,
    leaves_here: bool,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    if let Some(range) = sections::section_range(&snapshot.text(), section) {
        let start = MultiBufferOffset(range.start);
        let heading = sections::block_id(section).is_none();
        if reading::jump_to(editor, start, leaves_here, heading, window, cx) {
            return;
        }
        let effects = if heading {
            editor::SelectionEffects::no_scroll()
        } else {
            editor::SelectionEffects::scroll(editor::scroll::Autoscroll::center())
        };
        editor.change_selections(effects, window, cx, |selections| {
            selections.select_ranges([start..start])
        });
        if heading {
            editor.show_heading(snapshot.anchor_after(start), cx);
        }
    }
}
