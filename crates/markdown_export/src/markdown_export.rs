//! Exporting a note to a document other people can open.
//!
//! Suzuri's notes are markdown with a research vault's extensions layered on
//! top, and until now nothing could turn one into a file that leaves the
//! editor. A paper could cite a hundred sources and still not reach a
//! co-author or a journal. This crate closes that, by rewriting the note into
//! the dialect Pandoc reads (see [`preprocess`]) and handing it over.
//!
//! Citations are the reason the work is shaped this way. A vault that keeps a
//! BibLaTeX library and cites with Pandoc's own `[@key]` syntax gets a
//! formatted bibliography from Pandoc's citeproc, in whatever CSL style the
//! note's frontmatter names. Nothing about that had to be invented here; the
//! three pieces only had to be handed over.

use std::path::{Path, PathBuf};

use db::kvp::KeyValueStore;
use editor::Editor;
use gpui::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, PromptLevel, TaskExt as _,
    Window, actions,
};
use project::Project;
use settings::{RegisterSetting, Settings as _};
use util::ResultExt as _;
use workspace::notifications::NotificationId;
use workspace::{Toast, Workspace};

mod note;
mod output;
mod page;
mod pandoc;
mod preprocess;

pub use page::{Page, PageFile, PageText, page_needs, typeset_page};
pub use pandoc::Format;
pub use pandoc::{not_fetched, offer};

use output::Place;
use pandoc::CslInput;
use preprocess::{Drawing, MissingEmbed, Picture, Preprocessed, Vault};

/// Typst rather than a LaTeX engine: the live preview already provisions it,
/// so a PDF export on a machine with no TeX costs one small download instead
/// of a TeX Live installation.
pub const DEFAULT_PDF_ENGINE: &str = "typst";

/// Settings for markdown export.
#[derive(Clone, Debug, PartialEq, RegisterSetting)]
pub struct MarkdownExportSettings {
    /// The program Pandoc typesets PDFs with.
    pub pdf_engine: String,
}

impl settings::Settings for MarkdownExportSettings {
    fn from_settings(content: &settings::SettingsContent) -> Self {
        let content = content.markdown_export.clone().unwrap_or_default();
        Self {
            pdf_engine: content
                .pdf_engine
                .filter(|engine| !engine.trim().is_empty())
                .unwrap_or_else(|| DEFAULT_PDF_ENGINE.to_string()),
        }
    }
}

/// The CSL Pandoc should format with, following the preview's own rules: a
/// `.csl` file the note names is used as it is when it exists, a bundled
/// style is serialized by name, and anything unresolvable falls back to the
/// default so the exported references never come out in a style the note
/// did not ask for.
fn citation_style(text: &str, search_directories: &[PathBuf]) -> Option<CslInput> {
    use citations::StyleSource;
    match citations::document_style_source(text) {
        Some(StyleSource::File(relative)) => {
            let existing = citations::style_file_candidates(&relative, search_directories)
                .into_iter()
                .find(|candidate| candidate.exists());
            if let Some(path) = existing {
                return Some(CslInput::File(path));
            }
            // A missing file means the bundled style of the same name, as in
            // the preview, so `styles/ieee.csl` still means IEEE.
            let stem = citations::document_style(text)?;
            bundled_or_default(&stem)
        }
        Some(StyleSource::Bundled(name)) => bundled_or_default(&name),
        None => citations::style_xml(citations::DEFAULT_STYLE).map(CslInput::Xml),
    }
}

fn bundled_or_default(name: &str) -> Option<CslInput> {
    citations::style_xml(name)
        .or_else(|| citations::style_xml(citations::DEFAULT_STYLE))
        .map(CslInput::Xml)
}

actions!(
    markdown_export,
    [
        /// Exports the current markdown note to a PDF beside it, to print or to send.
        ExportToPdf,
        /// Exports the current markdown note to a Word document beside it.
        ExportToDocx,
        /// Exports the current markdown note to a self-contained HTML file.
        ExportToHtml,
        /// Exports the current markdown note to a LaTeX source file.
        ExportToLatex,
        /// Exports the current markdown note to an EPUB beside it.
        ExportToEpub,
    ]
);

struct ExportToast;

pub fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, _window, _cx| {
        // Attached per render, and only while the active item is a saved
        // markdown note, so the Export menus grey out when there is nothing
        // to export instead of answering with a toast.
        workspace.register_action_renderer(|div, workspace, _window, cx| {
            if !can_export(workspace, cx) {
                return div;
            }
            div.on_action(cx.listener(|workspace, _: &ExportToPdf, window, cx| {
                export(workspace, Format::Pdf, window, cx);
            }))
            .on_action(cx.listener(|workspace, _: &ExportToDocx, window, cx| {
                export(workspace, Format::Docx, window, cx);
            }))
            .on_action(cx.listener(|workspace, _: &ExportToHtml, window, cx| {
                export(workspace, Format::Html, window, cx);
            }))
            .on_action(cx.listener(|workspace, _: &ExportToLatex, window, cx| {
                export(workspace, Format::Latex, window, cx);
            }))
            .on_action(cx.listener(|workspace, _: &ExportToEpub, window, cx| {
                export(workspace, Format::Epub, window, cx);
            }))
        });
    })
    .detach();
}

/// Runs on every render, so it only resolves the path; `read_editor` is
/// what copies the note's text once an export actually starts.
fn can_export(workspace: &Workspace, cx: &App) -> bool {
    workspace
        .active_item_as::<Editor>(cx)
        .and_then(|editor| markdown_path(editor.read(cx), cx))
        .is_some()
}

fn markdown_path(editor: &Editor, cx: &App) -> Option<PathBuf> {
    let buffer = editor.buffer().read(cx).as_singleton()?;
    let path = buffer.read(cx).file()?.as_local()?.abs_path(cx);
    has_export_command(&path).then_some(path)
}

/// Everything one export needs, gathered while the main thread still has the
/// project to read it from.
#[derive(Clone)]
struct Request {
    note: PathBuf,
    format: Format,
    source: String,
    drawings: Vec<Drawing>,
    pictures: Vec<Picture>,
    output: PathBuf,
    resource_directory: PathBuf,
    bibliography: Option<PathBuf>,
    csl: Option<CslInput>,
    pdf_engine: String,
    missing_embeds: Vec<MissingEmbed>,
}

fn export(
    workspace: &mut Workspace,
    format: Format,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let request = match build_request(workspace, format, cx) {
        Ok(request) => request,
        Err(message) => {
            show_toast(workspace, &message, cx);
            return;
        }
    };

    // Offer the download rather than starting it: an export should not pull
    // tens of megabytes because someone opened a menu.
    if let Some(what) = pandoc::pending_download(format, &request.pdf_engine) {
        let handle = cx.entity().downgrade();
        let message = pandoc::offer(&format!("Exporting to {}", format.label()), what);
        workspace.show_toast(
            Toast::new(NotificationId::unique::<ExportToast>(), message).on_click(
                "Install",
                move |window, cx| {
                    let request = request.clone();
                    handle
                        .update(cx, |_, cx| {
                            run(request, window, cx);
                        })
                        .ok();
                },
            ),
            cx,
        );
        return;
    }
    run(request, window, cx);
}

fn build_request(
    workspace: &Workspace,
    format: Format,
    cx: &mut Context<Workspace>,
) -> Result<Request, String> {
    let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
        return Err("Open a markdown note to export it.".to_string());
    };
    let project = workspace.project().clone();

    let Some((path, text, worktree_root, style_search_directories)) =
        read_editor(&editor, &project, cx)
    else {
        return Err("Save the note first — export works on the file on disk.".to_string());
    };
    if suzuri_note_text::is_quarto(&path) {
        return Err(format!("{}.", preprocess::QUARTO_WAITS));
    }
    if !has_export_command(&path) {
        return Err("Export works on markdown notes.".to_string());
    }

    let settings = MarkdownExportSettings::get_global(cx).clone();
    let bibliography = worktree_root.as_deref().and_then(|root| {
        // Opening a lone file gives it a worktree whose root is the file
        // itself; the vault it belongs to is that file's folder.
        let root = if root.is_file() { root.parent()? } else { root };
        let library = root.join(&citations::CitationsSettings::get_global(cx).library);
        library.exists().then_some(library)
    });
    // Read here rather than in Pandoc's own pass so a key the library lacks
    // can stay text, as it does in the preview.
    let citation_keys = bibliography
        .as_ref()
        .and_then(|library| std::fs::read_to_string(library).log_err())
        .map(|library| preprocess::bibliography_keys(&library))
        .unwrap_or_default();

    let source_directory = path.parent().map(Path::to_path_buf);
    let vault = ProjectVault::from_project(&project, cx);
    let Preprocessed {
        text: source,
        missing_embeds,
        drawings,
        pictures,
    } = preprocess::preprocess(&text, source_directory.as_deref(), &vault, &citation_keys);
    // Only worth resolving when there is a bibliography to format against.
    let csl = bibliography
        .as_ref()
        .and_then(|_| citation_style(&text, &style_search_directories));

    Ok(Request {
        format,
        source,
        drawings,
        pictures,
        output: path.with_extension(format.extension()),
        note: path,
        resource_directory: source_directory.unwrap_or_else(|| PathBuf::from(".")),
        bibliography,
        csl,
        pdf_engine: settings.pdf_engine,
        missing_embeds,
    })
}

fn read_editor(
    editor: &Entity<Editor>,
    project: &Entity<Project>,
    cx: &App,
) -> Option<(PathBuf, String, Option<PathBuf>, Vec<PathBuf>)> {
    let editor = editor.read(cx);
    let buffer = editor.buffer().read(cx).as_singleton()?;
    let buffer = buffer.read(cx);
    let file = buffer.file()?;
    let path = file.as_local()?.abs_path(cx);
    let worktree_root = project
        .read(cx)
        .worktree_for_id(file.worktree_id(cx), cx)
        .map(|worktree| worktree.read(cx).abs_path().to_path_buf());
    // The same folders the preview searches for a `.csl` file, so an export
    // never formats in a different style than the note shows on screen.
    let style_search_directories = citations::style_search_dirs(buffer, cx);
    Some((path, buffer.text(), worktree_root, style_search_directories))
}

fn has_export_command(path: &Path) -> bool {
    suzuri_note_text::is_markdown(path)
        || path
            .extension()
            .is_some_and(|ending| ending.eq_ignore_ascii_case("mdx"))
}

/// Exports to where nothing is lost: what is there and was not made by exporting
/// this note is only replaced when the user says so.
fn run(request: Request, window: &mut Window, cx: &mut Context<Workspace>) {
    let records = KeyValueStore::global(cx);
    cx.spawn_in(window, async move |workspace, cx| {
        let find_place = |cx: &gpui::AsyncApp| {
            let (format, output) = (request.format, request.output.clone());
            let (drawings, note) = (request.drawings.clone(), request.note.clone());
            let records = records.clone();
            cx.background_spawn(async move {
                let there = output::as_it_is(format, &output, &drawings, &note);
                let place = output::place(format, &output, &drawings, &note, &records);
                (place, there)
            })
        };
        // What the user chose to replace, as it was when they were asked.
        let mut replaced = Vec::new();
        let (place, there) = find_place(cx).await;
        let output = match place {
            Place::Ours(output) => Some(output),
            Place::Taken { name, .. } => {
                let answer = cx.update(|window, cx| {
                    window.prompt(
                        PromptLevel::Warning,
                        &format!("“{name}” is there already."),
                        Some(
                            "It was not made by exporting this note, or it was changed since. \
                             Keep both puts the new document beside it, with a number in its name.",
                        ),
                        &["Keep both", "Replace", "Cancel"],
                        cx,
                    )
                })?;
                match answer.await {
                    // Something may have come there while the question was open.
                    Ok(0) => match find_place(cx).await.0 {
                        Place::Ours(output) | Place::Taken { beside: output, .. } => Some(output),
                        Place::Nowhere => None,
                    },
                    Ok(1) => {
                        replaced = there;
                        Some(request.output.clone())
                    }
                    _ => return Ok(()),
                }
            }
            Place::Nowhere => None,
        };
        let Some(output) = output else {
            let name = request.output.file_name().unwrap_or_default();
            let message = format!(
                "Export failed. There is no free name beside “{}”. Is its folder still there?",
                name.to_string_lossy()
            );
            return workspace.update(cx, |workspace, cx| show_toast(workspace, &message, cx));
        };
        workspace.update_in(cx, |workspace, window, cx| {
            write(
                workspace,
                Request { output, ..request },
                replaced,
                records,
                window,
                cx,
            );
        })
    })
    .detach_and_log_err(cx);
}

fn write(
    workspace: &mut Workspace,
    request: Request,
    replaced: Vec<(PathBuf, String)>,
    records: KeyValueStore,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let format = request.format;
    let output = request.output.clone();
    let note = request.note;
    let missing_embeds = request.missing_embeds.clone();
    let pdf_engine = request.pdf_engine.clone();

    match pandoc::pending_download(format, &pdf_engine) {
        Some(what) => show_toast(
            workspace,
            &format!("Installing {what}. This runs once and may take a minute…"),
            cx,
        ),
        None => show_toast(workspace, &format!("Exporting to {}…", format.label()), cx),
    }

    let engine = pdf_engine.clone();
    let http = typeset_preview::Downloader::new(cx);
    let conversion = pandoc::Conversion {
        format,
        source: request.source,
        drawings: request.drawings,
        pictures: request.pictures,
        svg_renderer: cx.svg_renderer(),
        output: request.output,
        resource_directory: request.resource_directory,
        bibliography: request.bibliography,
        csl: request.csl,
        pdf_engine: request.pdf_engine,
    };
    let task = cx.background_spawn(async move {
        let tools = pandoc::ensure_tools(format, &pdf_engine, http).await?;
        let may_write = |file: &Path| output::may_write(file, &note, &records, &replaced);
        let written = pandoc::convert(conversion, tools, may_write).await?;
        // The document is there. Without this the next export only asks again.
        output::remember(&written, &note, &records).await.log_err();
        anyhow::Ok(())
    });

    cx.spawn_in(window, async move |workspace, cx| match task.await {
        Ok(()) => {
            workspace
                .update_in(cx, |workspace, window, cx| {
                    dismiss_toast(workspace, cx);
                    announce_success(workspace, format, &output, &missing_embeds, window, cx);
                })
                .ok();
        }
        Err(error) => {
            // A toast is gone in seconds and cannot be copied; the log is
            // where a failed export can still be diagnosed afterwards.
            log::warn!("markdown export to {} failed: {error:#}", format.label());
            let message = match pandoc::pending_download(format, &engine) {
                Some(programs) => pandoc::not_fetched(programs),
                None => format!("Export failed. {error:#}"),
            };
            workspace
                .update(cx, |workspace, cx| {
                    show_toast(workspace, &message, cx);
                })
                .ok();
        }
    })
    .detach();
}

fn announce_success(
    workspace: &mut Workspace,
    format: Format,
    output: &Path,
    missing_embeds: &[MissingEmbed],
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    // A PDF has a viewer right here, so show it rather than describing it.
    if format == Format::Pdf {
        open_pdf_in_split(workspace, output, window, cx);
    }

    let name = output
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("the document");
    let message = if missing_embeds.is_empty() {
        format!("Exported {name}.")
    } else {
        // Silence here would mean a section is simply absent from the paper
        // with nothing to indicate it ever existed.
        format!(
            "Exported {name}, without {}: {}.",
            plural(
                missing_embeds.len(),
                if missing_embeds.iter().any(|embed| embed.part.is_some()) {
                    "one embedded item"
                } else {
                    "one embedded note"
                },
                if missing_embeds.iter().any(|embed| embed.part.is_some()) {
                    "some embedded items"
                } else {
                    "some embedded notes"
                }
            ),
            summarize(
                &missing_embeds
                    .iter()
                    .map(|embed| match embed.part {
                        Some(reason) => format!("{} ({reason})", embed.label),
                        None => embed.label.clone(),
                    })
                    .collect::<Vec<_>>()
            )
        )
    };
    #[cfg(test)]
    cx.default_global::<tests::Said>().0.push(message.clone());
    let reveal = output.to_path_buf();
    workspace.show_toast(
        Toast::new(NotificationId::unique::<ExportToast>(), message)
            .on_click("Show in Folder", move |_window, cx| cx.reveal_path(&reveal)),
        cx,
    );
}

fn plural(count: usize, one: &str, many: &str) -> String {
    if count == 1 { one } else { many }.to_string()
}

/// Names the first few missing embeds; a document that lost twenty sections
/// has a different problem than a toast can help with.
fn summarize(missing: &[String]) -> String {
    const SHOWN: usize = 3;
    let listed = missing
        .iter()
        .take(SHOWN)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if missing.len() > SHOWN {
        format!("{listed} and {} more", missing.len() - SHOWN)
    } else {
        listed
    }
}

fn open_pdf_in_split(
    workspace: &mut Workspace,
    output: &Path,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let already_open = workspace.panes().iter().any(|pane| {
        pane.read(cx).items().any(|item| {
            item.project_path(cx).is_some_and(|project_path| {
                workspace
                    .project()
                    .read(cx)
                    .absolute_path(&project_path, cx)
                    .is_some_and(|absolute| absolute == output)
            })
        })
    });
    if already_open {
        return;
    }
    let Some(project_path) = workspace.project().read(cx).find_project_path(output, cx) else {
        return;
    };
    let pane = workspace.split_pane(
        workspace.active_pane().clone(),
        workspace::SplitDirection::Right,
        window,
        cx,
    );
    workspace
        .open_path(project_path, Some(pane.downgrade()), false, window, cx)
        .detach_and_log_err(cx);
}

fn show_toast(workspace: &mut Workspace, message: &str, cx: &mut Context<Workspace>) {
    #[cfg(test)]
    cx.default_global::<tests::Said>()
        .0
        .push(message.to_string());
    workspace.show_toast(
        Toast::new(NotificationId::unique::<ExportToast>(), message.to_string()),
        cx,
    );
}

fn dismiss_toast(workspace: &mut Workspace, cx: &mut Context<Workspace>) {
    workspace.dismiss_toast(&NotificationId::unique::<ExportToast>(), cx);
}

/// The project's markdown notes, snapshotted so the rewrite can run off the
/// main thread.
#[derive(Default)]
struct ProjectVault {
    notes: Vec<VaultNote>,
}

struct VaultNote {
    /// Lowercase path within the worktree, including the ending.
    relative: String,
    absolute: PathBuf,
}

impl ProjectVault {
    fn from_project(project: &Entity<Project>, cx: &App) -> Self {
        let mut vault = Self::default();
        for worktree in project.read(cx).worktrees(cx) {
            let worktree = worktree.read(cx);
            for entry in worktree.files(false, 0) {
                vault.add(entry.path.as_unix_str(), || {
                    worktree.absolutize(&entry.path)
                });
            }
        }
        vault
    }

    fn add(&mut self, relative: &str, absolute: impl FnOnce() -> PathBuf) {
        let path = Path::new(relative);
        if suzuri_note_text::is_markdown(path) {
            self.notes.push(VaultNote {
                relative: relative.to_lowercase(),
                absolute: absolute(),
            });
        }
    }

    #[cfg(test)]
    fn for_directory(directory: &Path) -> Self {
        let mut vault = Self::default();
        let Ok(entries) = std::fs::read_dir(directory) else {
            return vault;
        };
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                vault.add(name, || entry.path());
            }
        }
        vault
    }
}

impl Vault for ProjectVault {
    /// With no ending, keep existing links to .md ahead of .markdown. Within
    /// one ending prefer an exact path, then a neighbour, then a shallow path.
    fn resolve(&self, target: &str, source_directory: Option<&Path>) -> Option<PathBuf> {
        let target = target.trim().to_lowercase();
        let wanted = Path::new(&target);
        let name = wanted.file_name()?.to_str()?;
        let explicit = has_export_command(wanted);
        self.notes
            .iter()
            .filter_map(|note| {
                let (stem, ending) = note.relative.rsplit_once('.')?;
                let path = if explicit {
                    note.relative.as_str()
                } else {
                    stem
                };
                let rank = if path == target {
                    0
                } else if path.rsplit('/').next() == Some(name) {
                    let beside = source_directory
                        .is_some_and(|directory| note.absolute.parent() == Some(directory));
                    if beside { 1 } else { 2 }
                } else {
                    return None;
                };
                let depth = path.matches('/').count();
                Some(((ending != "md", rank, depth), &note.absolute))
            })
            .min_by_key(|(rank, _)| *rank)
            .map(|(_, path)| path.clone())
    }

    fn read(&self, path: &Path) -> Option<String> {
        std::fs::read_to_string(path).log_err()
    }
}

#[cfg(any(test, feature = "test-support"))]
pub mod test_support {
    use std::path::PathBuf;

    /// Finds a test prerequisite without provisioning it. CI requires every tool.
    pub fn tool(name: &str) -> Option<PathBuf> {
        let found = which::which(name).ok().or_else(|| match name {
            "pandoc" => crate::pandoc::provisioned_pandoc(),
            "typst" => typeset_preview::provisioned_typst_path().filter(|path| path.is_file()),
            _ => None,
        });
        if found.is_none() {
            assert!(
                std::env::var_os("SUZURI_NEEDS_TOOLS").is_none(),
                "not tried: no {name}"
            );
            eprintln!("not tried: no {name}");
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::{test_support::tool, *};

    #[test]
    fn markdown_notes_and_mdx_have_export_commands() {
        assert!(has_export_command(Path::new("/notes/paper.md")));
        assert!(has_export_command(Path::new("/notes/paper.MARKDOWN")));
        assert!(has_export_command(Path::new("/notes/paper.MDX")));
        assert!(has_export_command(Path::new("/notes/paper.qmd")));
        assert!(!has_export_command(Path::new("/notes/paper.txt")));
        assert!(!has_export_command(Path::new("/notes/paper.typ")));
        assert!(!has_export_command(Path::new("/notes/paper")));
    }

    #[test]
    fn an_export_embeds_the_note_named_even_with_another_ending_beside_it() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        for name in [
            "Both.MD",
            "Both.markdown",
            "Only.Markdown",
            "Part.one.md",
            "Part.md",
            "Other.mdx",
            "Code.QMD",
        ] {
            std::fs::write(root.join(name), name).expect("a file");
        }
        let vault = ProjectVault::for_directory(root);
        for (link, found) in [
            ("Both", Some("Both.MD")),
            ("Both.md", Some("Both.MD")),
            ("Both.MARKDOWN", Some("Both.markdown")),
            ("Both.qmd", None),
            ("Only", Some("Only.Markdown")),
            ("Only.md", None),
            ("Part.one", Some("Part.one.md")),
            ("Part.one.md", Some("Part.one.md")),
            ("Other", None),
            // Found as the page finds it; the export then says why it leaves it out.
            ("Code", Some("Code.QMD")),
            ("Code.qmd", Some("Code.QMD")),
        ] {
            assert_eq!(
                vault.resolve(link, Some(root)),
                found.map(|name| root.join(name)),
                "{link}"
            );
        }
    }

    #[test]
    fn output_sits_beside_the_note() {
        let note = Path::new("/vault/papers/draft.md");
        assert_eq!(
            note.with_extension(Format::Docx.extension()),
            Path::new("/vault/papers/draft.docx")
        );
    }

    #[test]
    fn summary_lists_a_few_and_counts_the_rest() {
        let missing: Vec<String> = ["a", "b", "c", "d", "e"]
            .iter()
            .map(|name| (*name).to_string())
            .collect();
        assert_eq!(summarize(&missing), "a, b, c and 2 more");
        assert_eq!(summarize(&missing[..2]), "a, b");
    }

    #[test]
    fn plural_agrees_with_its_count() {
        assert_eq!(plural(1, "one note", "some notes"), "one note");
        assert_eq!(plural(3, "one note", "some notes"), "some notes");
    }

    /// The settings chain runs through four files and the compiler checks only
    /// part of it: `from_settings` falls back silently, so a section missing
    /// from `default.json` or from the deserializer's list would leave the
    /// default in place and look entirely correct until someone tried to
    /// change it.
    #[gpui::test]
    fn settings_are_registered_and_default_to_typst(cx: &mut gpui::App) {
        let defaults = settings::default_settings();
        // `from_settings` falls back to the same constants when the section
        // is missing, so reading the store alone cannot tell a registered
        // section from an absent one. The raw text can: the section must be
        // a top-level key, at this file's two-space indent, or a merge that
        // slid it inside a neighbor would leave every value silently unread.
        assert!(
            defaults.contains("\n  \"markdown_export\": {"),
            "default.json has no top-level markdown_export section"
        );
        let store = settings::SettingsStore::new(cx, &defaults);
        cx.set_global(store);
        assert_eq!(
            MarkdownExportSettings::get_global(cx).pdf_engine,
            DEFAULT_PDF_ENGINE
        );
    }

    /// What the export has said on screen, in order.
    #[derive(Default)]
    pub struct Said(pub Vec<String>);

    impl gpui::Global for Said {}

    fn dispatch(format: Format, cx: &mut gpui::VisualTestContext) {
        match format {
            Format::Pdf => cx.dispatch_action(ExportToPdf),
            Format::Docx => cx.dispatch_action(ExportToDocx),
            Format::Html => cx.dispatch_action(ExportToHtml),
            Format::Latex => cx.dispatch_action(ExportToLatex),
            Format::Epub => cx.dispatch_action(ExportToEpub),
        }
    }

    fn last_said(cx: &gpui::VisualTestContext) -> String {
        cx.read(|cx| {
            cx.try_global::<Said>()
                .and_then(|said| said.0.last().cloned())
        })
        .unwrap_or_default()
    }

    /// Pandoc takes its time, which the clock of a test knows nothing of.
    fn wait(cx: &mut gpui::VisualTestContext, done: impl Fn(&gpui::VisualTestContext) -> bool) {
        for _ in 0..1500 {
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("nothing happened, last said: {:?}", last_said(cx));
    }

    /// Waits for what an export says when it is over.
    fn ended(cx: &mut gpui::VisualTestContext) -> String {
        wait(cx, |cx| {
            let said = last_said(cx);
            !said.is_empty() && !said.starts_with("Exporting")
        });
        last_said(cx)
    }

    /// Starts an export and forgets what the one before it said.
    fn start(format: Format, cx: &mut gpui::VisualTestContext) {
        cx.update(|_, cx| cx.set_global(Said::default()));
        dispatch(format, cx);
    }

    /// What a reader of the exported document finds in it, and the drawings it holds.
    fn read_back(document: &Path, pandoc: &Path) -> (String, String) {
        if document.extension() != Some("docx".as_ref()) {
            let text = std::fs::read_to_string(document).unwrap_or_default();
            return (text, String::new());
        }
        let media = tempfile::tempdir().expect("a folder");
        let mut pandoc = util::command::new_command(pandoc);
        pandoc
            .arg(document)
            .args(["--to", "markdown", "--extract-media"])
            .arg(media.path());
        let output = smol::block_on(pandoc.output()).expect("Pandoc reads it");
        let drawings = std::fs::read_dir(media.path().join("media"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| std::fs::read_to_string(entry.path()).ok())
            .collect();
        (
            String::from_utf8_lossy(&output.stdout).into_owned(),
            drawings,
        )
    }

    const DARK_PAGE_SVG: &str = "<svg xmlns='http://www.w3.org/2000/svg' width='160' height='80'>\
        <line x1='10' y1='30' x2='150' y2='30' stroke='#e4e3ec' stroke-width='4'/></svg>";

    /// The notes beside the one that is exported: one to embed, and pictures and a page whose
    /// names hold dollar signs.
    fn files_beside_the_note(folder: &Path) {
        for (name, content) in [
            ("Other.md", "## The $z$ case\n\n$$\nw\n- v\n$$\n"),
            ("fig.svg", DARK_PAGE_SVG),
            ("the $k$ case.svg", DARK_PAGE_SVG),
            (
                "the $k$ case.html",
                "<script id=\"frames\" type=\"application/json\">{\"label\": \"a\", \"values\": [0], \
                 \"start\": 0, \"svgs\": [\"<svg viewBox='0 0 2 1'/>\"]}</script>",
            ),
        ] {
            std::fs::write(folder.join(name), content).expect("a file beside the note");
        }
    }

    /// Formulas, code and the names of files reach Pandoc as they are written. Looks at the very
    /// text that Pandoc gets, so it needs no Pandoc.
    fn formulas_and_code_are_handed_over_as_written() {
        let folder = tempfile::tempdir().expect("a folder");
        files_beside_the_note(folder.path());
        let vault = ProjectVault::for_directory(folder.path());
        let renderer = gpui::SvgRenderer::new(std::sync::Arc::new(assets::Assets));

        // A note, and what Pandoc is given holds word for word.
        let notes: &[(&str, &[&str])] = &[
            ("$$\na\n- b\n+ c\n$$\n", &["$$\na\n- b\n+ c\n$$"]),
            ("As follows\n\\[\nx\n- y\n\\]\n", &["$$\nx\n- y\n$$"]),
            ("> $$\n> p\n> - q\n> $$\n", &["> $$\n> p\n> - q\n> $$"]),
            ("$$\nm\n$$\n- one\n", &["$$\nm\n$$\n\n- one"]),
            (
                "$[[1,2],[3,4]]$ and $a~b~c$\n",
                &["$[[1,2],[3,4]]$", "$a~b~c$"],
            ),
            ("Costs $5 and [[x]] is $6\n", &["Costs $5 and x is $6"]),
            (
                "> [!note] The $x_1$ case\n\n[[Elsewhere|$y_2$]]\n",
                &["**The $x_1$ case**", "$y_2$"],
            ),
            (
                "![[Other#The $z$ case]]\n",
                &["## The $z$ case\n\n$$\nw\n- v\n$$"],
            ),
            (
                "`[[w]] #t ~x~ @k`\n\n> [!tip] About `a_b`\n\n[[n|`c_d`]]\n\n\
                 ~~~\n> [!note] ![[Other]]\n~~~\n",
                &[
                    "`[[w]] #t ~x~ @k`",
                    "`a_b`",
                    "`c_d`",
                    "~~~\n> [!note] ![[Other]]\n~~~",
                ],
            ),
            // Between HTML tags Pandoc reads markdown.
            (
                "<br>\n$u~v~w$\n`[[h]] #i @j`\n",
                &["$u~v~w$", "`[[h]] #i @j`"],
            ),
            ("<br>\n```\n[[a]] ~b~\n```\n", &["```\n[[a]] ~b~\n```"]),
            (
                "<details>\n<summary>Answer</summary>\n```python\nx = [[1, 2]]\na ~b~ @c\n\n\
                 - [[y]] #z\n```\n</details>\n\n[[after]]\n",
                &[
                    "```python\nx = [[1, 2]]\na ~b~ @c\n\n- [[y]] #z\n```",
                    "</details>\n\nafter",
                ],
            ),
            (
                "<div>\nTry\n```\n#tag [[x]]\n- y\n```\n</div>\n",
                &["```\n#tag [[x]]\n- y\n```"],
            ),
            (
                "<table>\n  <tr>\n    <td>See [[Gauss points|the note]] $a~b~c$</td>\n  </tr>\n\
                 </table>\n",
                &["<td>See the note $a~b~c$</td>"],
            ),
            (
                "<!-- `[[v]]`\n```\n-->\n<!-- c --> $a~b~c$\n\n<pre>\n[[y]] $a~b~\n</pre>\n\n\
                 See [[z]]\n",
                &[
                    "<!-- `[[v]]`\n```\n-->",
                    "<!-- c --> $a~b~c$",
                    "<pre>\n[[y]] $a~b~\n</pre>",
                    "See z",
                ],
            ),
            (
                "<div>\n    x = [[1]] ~b~\n</div>\n\n- <div>\n  ```\n  [[a]]\n\n  [[b]]\n  ```\n  \
                 </div>\n",
                &["\n    x = [[1]] ~b~\n", "  ```\n  [[a]]\n\n  [[b]]\n  ```"],
            ),
            // The picture is fitted, not the examples of it.
            (
                "`![a](fig.svg)`\n\n```\n![a](fig.svg)\n- [[x]]\n```\n\n![a](fig.svg)\n",
                &[
                    "`![a](fig.svg)`",
                    "```\n![a](fig.svg)\n- [[x]]\n```\n\n![a](suzuri-picture-1.svg)",
                ],
            ),
            // Dollar signs in the name of a file are part of the name.
            ("![[the $k$ case.svg]]\n", &["![](suzuri-picture-1.svg)"]),
            ("![[the $k$ case.html]]\n", &["![](suzuri-drawing-1.svg)"]),
            (
                "![[the $a~b$ case.png|300]]\n\n![[the $a b$ talk.mp4|as $x_1$]]\n",
                &[
                    "![](the%20$a~b$%20case.png){width=300}",
                    "[as $x_1$](the%20$a%20b$%20talk.mp4)",
                ],
            ),
        ];
        let mut wrong = Vec::new();
        for (note, expected) in notes {
            let processed =
                preprocess::preprocess(note, Some(folder.path()), &vault, &Default::default());
            let staging = tempfile::tempdir().expect("a staging folder");
            let handed = pandoc::stage_drawings(
                &processed.text,
                &processed.drawings,
                folder.path(),
                staging.path(),
                None,
            )
            .and_then(|text| {
                pandoc::stage_pictures(
                    &text,
                    &processed.pictures,
                    folder.path(),
                    staging.path(),
                    Some(&renderer),
                )
            });
            match handed {
                Ok((handed, _)) => wrong.extend(
                    expected
                        .iter()
                        .filter(|expected| !handed.contains(**expected))
                        .map(|expected| format!("{note:?} lost {expected:?}:\n{handed}")),
                ),
                Err(error) => wrong.push(format!("{note:?}: {error:#}")),
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
    }

    /// The last good export stays whole whatever goes wrong afterwards, and a new one takes its
    /// place as a whole.
    fn the_last_good_export_is_kept() {
        let folder = tempfile::tempdir().expect("a folder");
        let week = folder.path().join("week");
        std::fs::create_dir(&week).expect("a folder in it");
        let exported = week.join("L05.html");
        std::fs::write(&exported, "the last good one").expect("an export");
        let made = folder.path().join("made");
        std::fs::write(&made, "the new one").expect("a document");
        let held = |file: &Path| std::fs::read_to_string(file).unwrap_or_default();
        let names = || {
            std::fs::read_dir(&week)
                .expect("the folder")
                .map(|entry| entry.expect("a file").file_name())
                .collect::<Vec<_>>()
        };

        // Pandoc stops in the middle of the document.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;

            let pandoc = folder.path().join("pandoc");
            std::fs::write(
                &pandoc,
                "#!/bin/sh\nwhile [ $# -gt 0 ]; do\n\
                 [ \"$1\" = --output ] && printf half > \"$2\"\nshift\ndone\nexit 1\n",
            )
            .expect("a made-up Pandoc");
            std::fs::set_permissions(&pandoc, std::fs::Permissions::from_mode(0o755))
                .expect("it can be run");
            let conversion = pandoc::Conversion {
                format: Format::Html,
                source: "# New\n".to_string(),
                drawings: Vec::new(),
                pictures: Vec::new(),
                svg_renderer: gpui::SvgRenderer::new(std::sync::Arc::new(assets::Assets)),
                output: exported.clone(),
                resource_directory: week.clone(),
                bibliography: None,
                csl: None,
                pdf_engine: DEFAULT_PDF_ENGINE.to_string(),
            };
            let tools = pandoc::Tools {
                pandoc,
                pdf_engine: None,
            };
            let converted = smol::block_on(pandoc::convert(conversion, tools, |_| true));
            assert!(converted.is_err());
            assert_eq!(held(&exported), "the last good one");
            assert_eq!(names(), ["L05.html"]);
        }

        // Putting it in place fails: where the folder of a drawing should be there is a file.
        let in_the_way = folder.path().join("L05-drawings");
        std::fs::write(&in_the_way, "no folder").expect("a file");
        let finished = [
            (made.clone(), in_the_way.join("drawing.svg")),
            (made.clone(), exported.clone()),
        ];
        assert!(output::put(&finished, &week, |_| true).is_err());
        assert_eq!(held(&exported), "the last good one");
        assert_eq!(names(), ["L05.html"]);

        // The old file is replaced, never written into: its other name still holds all of it.
        let other_name = folder.path().join("kept");
        std::fs::hard_link(&exported, &other_name).expect("a second name");
        let finished = [(made.clone(), exported.clone())];
        output::put(&finished, &week, |_| true).expect("it is put");
        assert_eq!(held(&exported), "the new one");
        assert_eq!(held(&other_name), "the last good one");

        // A link stays, and the file it leads to is written, which keeps its rights.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;

            let shared = folder.path().join("shared.pdf");
            std::fs::write(&shared, "of last week").expect("a file");
            std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o640))
                .expect("its rights");
            let link = week.join("L05.pdf");
            std::os::unix::fs::symlink(&shared, &link).expect("a link");
            let finished = [(made.clone(), link.clone())];
            let written = output::put(&finished, &week, |_| true).expect("it is put");
            assert_eq!(written, [link.clone()]);
            assert!(link.is_symlink(), "the link stays");
            assert_eq!(held(&shared), "the new one");
            let rights = std::fs::metadata(&shared).expect("there").permissions();
            assert_eq!(rights.mode() & 0o777, 0o640);

            // What is no file, and a link that leads to none, stays, and the export says why.
            let of_somebody = week.join("a folder.pdf");
            std::fs::create_dir(&of_somebody).expect("a folder");
            let no_file = "it is a link that leads to no file";
            for (name, leads_to, why) in [
                ("a folder.pdf", None, "a folder is there"),
                ("to a folder.pdf", Some("a folder.pdf"), "a folder is there"),
                ("to nothing.pdf", Some("gone.pdf"), no_file),
                ("in a circle.pdf", Some("in a circle.pdf"), no_file),
            ] {
                let place = week.join(name);
                if let Some(leads_to) = leads_to {
                    std::os::unix::fs::symlink(leads_to, &place).expect("a link");
                }
                let before = names();
                let finished = [(made.clone(), place.clone())];
                let error = output::put(&finished, &week, |_| true).expect_err(name);
                let expected = format!("“{name}” cannot be written over: {why}");
                assert_eq!(format!("{error:#}"), expected);
                let link = std::fs::read_link(&place).ok();
                assert_eq!(link.as_deref(), leads_to.map(Path::new), "{name}");
                assert!(of_somebody.is_dir(), "{name}");
                assert_eq!(names(), before, "{name}: nothing is made or left");
            }
        }
    }

    /// An export writes no file that was not agreed to, keeps the last good one when it fails,
    /// and changes no formula and no code. What needs no program comes first; the export actions
    /// themselves go through Pandoc.
    #[gpui::test]
    async fn an_export_writes_what_was_agreed_to_with_formulas_and_code_as_written(
        cx: &mut gpui::TestAppContext,
    ) {
        formulas_and_code_are_handed_over_as_written();
        the_last_good_export_is_kept();
        let Some(pandoc) = tool("pandoc") else {
            return;
        };
        cx.executor().allow_parking();
        cx.update(|cx| {
            let store = settings::SettingsStore::test(cx);
            cx.set_global(store);
            cx.set_global(db::AppDatabase::test_new());
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
            init(cx);
        });
        let folder = tempfile::tempdir().expect("a folder");
        // The project knows the folder by the name it has without links.
        let root = folder.path().canonicalize().expect("its name");
        let week = root.join("week");
        std::fs::create_dir(&week).expect("a folder in it");
        std::fs::write(week.join("L05.md"), "# Gauss points\n").expect("a note");
        files_beside_the_note(&week);
        std::fs::write(root.join("Other.Markdown"), "A separate note.").expect("a note");
        std::fs::write(root.join("Part.MD"), "The last step.").expect("a note");
        std::fs::write(root.join("Method.md"), "# A\nPresent.\n").expect("a note");
        let quarto = root.join("Code.QMD");
        std::fs::write(
            &quarto,
            r#"::: {.callout-note}
Read the answer.
:::

```{python}
answer = [[42]]
print(answer)
```
"#,
        )
        .expect("a Quarto note");

        let fs = fs::RealFs::new(None, cx.executor());
        let project = Project::test(fs, [root.as_path()], cx).await;
        let (multi_workspace, cx) = cx
            .add_window_view(|window, cx| workspace::MultiWorkspace::test_new(project, window, cx));
        let workspace = multi_workspace.read_with(cx, |multi, _| multi.workspace().clone());
        workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.open_abs_path(week.join("L05.md"), Default::default(), window, cx)
            })
            .await
            .expect("the note opens");
        cx.run_until_parked();
        let write_note = |text: &str, cx: &mut gpui::VisualTestContext| {
            workspace.update_in(cx, |workspace, window, cx| {
                let editor = workspace.active_item_as::<Editor>(cx).expect("the note");
                editor.update(cx, |editor, cx| editor.set_text(text, window, cx));
            });
        };
        let mut wrong = Vec::new();

        // A note, what it is exported to, and what the document holds word for word. Only that
        // Pandoc reads what it is handed as it was meant.
        let notes: &[(&str, Format, &[&str])] = &[
            (
                "$$\na\n- b\n+ c\n$$\n\n$a~b~c$\n\n> [!note] The $x_1$ case\n",
                Format::Latex,
                &["a\n- b\n+ c", "\\(a~b~c\\)", "\\(x_1\\)"],
            ),
            (
                "`![a](fig.svg)`\n\n<details>\n```\n[[x]]\n```\n</details>\n\n![a](fig.svg)\n",
                Format::Docx,
                &["`![a](fig.svg)`", "    [[x]]", ".svg)"],
            ),
            ("![[the $k$ case.svg]]\n", Format::Docx, &[".svg)"]),
        ];
        for (note, format, expected) in notes {
            write_note(note, cx);
            start(*format, cx);
            let said = ended(cx);
            let (document, drawings) = read_back(
                &week.join("L05").with_extension(format.extension()),
                &pandoc,
            );
            for expected in *expected {
                if !document.contains(expected) {
                    wrong.push(format!("{note:?} lost {expected:?} ({said}):\n{document}"));
                }
            }
            if drawings.contains("#e4e3ec") {
                wrong.push(format!("{note:?} shows the drawing for a dark page"));
            }
        }

        write_note("![[Other.markdown]]\n\n![[Part]]\n\n![[Code.qmd]]\n", cx);
        start(Format::Latex, cx);
        let said = ended(cx);
        let (document, _) = read_back(&week.join("L05.tex"), &pandoc);
        if !document.contains("A separate note.")
            || !document.contains("The last step.")
            || document.contains("print(answer)")
            || !said.contains("Code.qmd (Quarto notes can’t be exported yet)")
        {
            wrong.push(format!("embedded notes: {said}\n{document}"));
        }

        for (note, expected, unexpected) in [
            (
                "![[Other#Absent]]\n\n![[Other#^absent]]\n\n![[Missing#Absent]]\n",
                &[
                    "Other#Absent (This note has no such section.)",
                    "Other#^absent (This note has no such block.)",
                    "Missing#Absent",
                ][..],
                "Missing#Absent (This note has no such section.)",
            ),
            (
                "![[Method#A#^gone]]\n",
                &["Method#A#^gone (This note has no such block.)"][..],
                "This note has no such section.",
            ),
            (
                "![[#Absent]]\n",
                &["#Absent (This note has no such section.)"][..],
                "This note has no such block.",
            ),
        ] {
            write_note(note, cx);
            start(Format::Latex, cx);
            let said = ended(cx);
            if expected.iter().any(|part| !said.contains(part))
                || said.contains(unexpected)
                || said.contains("embedded note")
            {
                wrong.push(format!("missing embeds for {note:?}: {said}"));
            }
        }

        // A file of somebody else has the name an export takes.
        let html = week.join("L05.html");
        let beside = week.join("L05 2.html");
        let written = |file: &Path| std::fs::read_to_string(file).unwrap_or_default();
        let mut expect = |situation: &str, file: &Path, holds: &str| {
            let found = written(file);
            if !found.contains(holds) {
                wrong.push(format!(
                    "{situation}: {} holds {found:.200}",
                    file.display()
                ));
            }
        };
        let answer = |answer: &str, cx: &mut gpui::VisualTestContext| {
            wait(cx, |cx| cx.has_pending_prompt());
            cx.simulate_prompt_answer(answer);
        };
        write_note("# Gauss points\n", cx);
        std::fs::write(&html, "of the teacher").expect("a file");
        start(Format::Html, cx);
        answer("Cancel", cx);
        cx.run_until_parked();
        expect("cancelled", &html, "of the teacher");

        start(Format::Html, cx);
        answer("Keep both", cx);
        ended(cx);
        expect("keep both", &html, "of the teacher");
        expect("keep both", &beside, "Gauss points");

        write_note("# Shape functions\n", cx);
        start(Format::Html, cx);
        ended(cx);
        assert!(
            !cx.has_pending_prompt(),
            "its own export is not asked about"
        );
        expect("exported again", &beside, "Shape functions");

        std::fs::remove_file(&beside).expect("removed");
        start(Format::Html, cx);
        wait(cx, |cx| cx.has_pending_prompt());
        std::fs::write(&html, "of the teacher, mended").expect("a file");
        cx.simulate_prompt_answer("Replace");
        ended(cx);
        expect("changed while asked", &html, "of the teacher, mended");

        std::fs::write(&html, "of the teacher again").expect("a file");
        start(Format::Html, cx);
        answer("Replace", cx);
        ended(cx);
        expect("replaced", &html, "Shape functions");

        // Something comes there while Pandoc is at work: onto a free name, and onto the note's
        // own export.
        for (situation, has_own_export) in [("came meanwhile", false), ("changed meanwhile", true)]
        {
            std::fs::remove_file(&html).expect("removed");
            if has_own_export {
                start(Format::Html, cx);
                ended(cx);
            }
            start(Format::Html, cx);
            wait(cx, |cx| last_said(cx).starts_with("Exporting"));
            std::fs::write(&html, "by hand").expect("a file");
            let said = ended(cx);
            assert!(said.contains("L05.html"), "{situation}: {said}");
            expect(situation, &html, "by hand");
        }

        let mut names = std::fs::read_dir(&week)
            .expect("the folder")
            .map(|entry| {
                entry
                    .expect("a file")
                    .file_name()
                    .into_string()
                    .expect("a name")
            })
            .collect::<Vec<_>>();
        names.sort();
        assert_eq!(
            names,
            [
                "L05.docx",
                "L05.html",
                "L05.md",
                "L05.tex",
                "Other.md",
                "fig.svg",
                "the $k$ case.html",
                "the $k$ case.svg",
            ]
        );
        // The folder of the note has become a file.
        std::fs::rename(&week, root.join("moved")).expect("moved away");
        std::fs::write(&week, "no folder").expect("a file");
        write_note("# Gauss points\n", cx);
        start(Format::Html, cx);
        let said = ended(cx);
        assert!(said.contains("L05"), "{said}");
        assert_eq!(written(&week), "no folder");

        workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.open_abs_path(quarto.clone(), Default::default(), window, cx)
            })
            .await
            .expect("the Quarto note opens");
        cx.run_until_parked();
        start(Format::Html, cx);
        cx.run_until_parked();
        let said = last_said(cx);
        if said != "Quarto notes can’t be exported yet." || quarto.with_extension("html").exists()
        {
            wrong.push(format!("Quarto export: {said:?}"));
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
    }
}
