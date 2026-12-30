//! Reads the note from the editor, and what it leads to from the disk.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::Context as _;
use collections::{HashMap, HashSet};
use editor::{DisplayPoint, Editor, display_map::DisplayRow};
use fs::Fs;
use futures::{FutureExt as _, StreamExt as _, stream};
use gpui::{
    App, AppContext as _, Asset as _, Context, Entity, ImageAssetLoader, RenderImage, Resource,
    Task,
};
use markdown_live_preview::{
    LinkedFile, NoteKey, covered_files, find_linked_file, is_note_extension, note_editors,
    reading::{is_reading, selected_on_page},
};
use multi_buffer::MultiBufferRow;
use suzuri_study::outgoing;
use suzuri_voice::{
    context::{
        Figure, MAX_PICTURES, NoteSource, OtherNote, Rows, Selected, Situation, picture,
        scan::{LinkTarget, nearest_first, scan},
    },
    partner::Picture,
};
use text::{Bias, Point};
use util::ResultExt as _;

use crate::covers::Covers;

const MAX_LINKS: usize = 100;
const MAX_LINKED_NOTE_BYTES: u64 = 1024 * 1024;
const PICTURES_AT_A_TIME: usize = 4;

/// The note as it stands, with what the student has in front of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteView {
    pub text: String,
    pub situation: Situation,
}

/// Copies the whole text, so only for a question.
pub fn note_view(editor: &mut Editor, beside: Option<Rows>, cx: &mut Context<Editor>) -> NoteView {
    let covers = Covers::of(editor, cx);
    let text = editor.buffer().read(cx).snapshot(cx).text();
    let changes = covers.changes(&text);
    let row_at = |at: usize| text[..at].matches('\n').count() as u32;
    // Until the page is drawn its closed boxes are not known, so none is named then.
    let folded = markdown_live_preview::folded_on_page(editor, cx)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|range| {
            let first = row_at(range.start);
            let last = row_at(range.end)
                .saturating_sub(u32::from(text.as_bytes()[..range.end].ends_with(b"\n")));
            (first <= last).then_some(first..=last)
        })
        .collect();
    NoteView {
        text: covers.with_changes(&text, &changes),
        situation: Situation {
            on_screen: rows_on_screen(editor, covers.from, &covers.rows, cx),
            beside,
            selected: selected(editor, &text, &changes, cx)
                .filter(|selection| !covers.touch(&selection.rows)),
            covered_from: covers.from,
            kept_from_view: covers.rows,
            folded,
        },
    }
}

/// The open note with its figures and the notes it links to. Files are found the
/// way a click finds them.
pub fn gather(editor: &Entity<Editor>, cx: &mut App) -> Task<NoteSource> {
    let (text, on_screen, covers) = editor.update(cx, |editor, cx| {
        let text = editor.buffer().read(cx).snapshot(cx).text();
        let covers = Covers::of(editor, cx);
        let on_screen = rows_on_screen(editor, covers.from, &covers.rows, cx);
        (text, on_screen, covers)
    });
    let (title, own_path, fs) = {
        let editor = editor.read(cx);
        let buffer = editor.buffer().read(cx).as_singleton();
        let file = buffer.and_then(|buffer| buffer.read(cx).file().cloned());
        let title = file
            .as_ref()
            .map_or_else(|| "Untitled".to_string(), |file| title(file.file_name(cx)));
        let own_path = NoteKey::of(editor, cx).file(cx);
        let fs = editor
            .project()
            .map(|project| project.read(cx).fs().clone());
        (title, own_path, fs)
    };
    let editor = editor.downgrade();
    cx.spawn(async move |cx| {
        let (text, found) = cx
            .background_spawn(async move {
                let to_look_up = covers.leave_out(outgoing::for_local_lookup(&text), &text);
                (covers.for_talk(&text), scan(&to_look_up))
            })
            .await;

        let mut linked = Vec::new();
        let targets = nearest_first(found.links, on_screen.as_ref());
        for target in targets.into_iter().take(MAX_LINKS) {
            let link = match target {
                LinkTarget::Note(name) => LinkedFile::Note(name),
                LinkTarget::File(path) => LinkedFile::File(path),
            };
            let Some(editor) = editor.upgrade() else {
                break;
            };
            if let Some(path) = cx
                .update(|cx| find_linked_file(&editor, link.clone(), cx))
                .await
            {
                linked.push((link, path));
            }
            // A search looks through all files of the project, and there can be many.
            smol::future::yield_now().await;
        }

        let mut figures: Vec<Figure> = Vec::new();
        for link in found.figures {
            match figures
                .iter_mut()
                .find(|figure| figure.name == link.destination)
            {
                Some(figure) => figure.rows.push(link.row),
                None => figures.push(Figure {
                    rows: vec![link.row],
                    name: link.destination,
                    picture: None,
                }),
            }
        }
        figures.sort_by_key(|figure| figure.distance(on_screen.as_ref()));
        let mut found_figures: Vec<(Option<PathBuf>, Figure)> = Vec::new();
        for mut figure in figures {
            let Some(editor) = editor
                .upgrade()
                .filter(|_| found_figures.len() < MAX_PICTURES)
            else {
                found_figures.push((None, figure));
                continue;
            };
            let link = LinkedFile::File(figure.name.clone());
            let path = cx.update(|cx| find_linked_file(&editor, link, cx)).await;
            smol::future::yield_now().await;
            let same = found_figures
                .iter_mut()
                .find(|(found_path, _)| path.is_some() && *found_path == path);
            if let Some((_, same)) = same {
                same.rows.append(&mut figure.rows);
                continue;
            }
            if let Some(name) = path.as_ref().and_then(|path| path.file_name()) {
                figure.name = name.to_string_lossy().into_owned();
            }
            found_figures.push((path, figure));
        }

        let pictures = cx.update(|cx| {
            let mut loads = Vec::new();
            for (path, _) in &found_figures {
                let image = path.as_ref().map(|path| {
                    ImageAssetLoader::load(Resource::Path(path.as_path().into()), cx).boxed()
                });
                let executor = cx.background_executor().clone();
                let load = async move {
                    let image = image?.await.log_err()?;
                    as_picture(&image).log_err().map(Arc::new)
                };
                loads.push(async move { executor.spawn(load).await }.boxed());
            }
            cx.background_spawn(
                stream::iter(loads)
                    .buffered(PICTURES_AT_A_TIME)
                    .collect::<Vec<_>>(),
            )
        });
        let linked = match fs.filter(|_| !linked.is_empty()) {
            Some(fs) => {
                let edits = cx.update(|cx| unsaved_notes(cx));
                // A link must not restore a note that a sheet hides.
                let mut skip = cx.update(|cx| covered_names(cx));
                let recheck = !skip.is_empty();
                skip.extend(own_path);
                let lookup = fs.clone();
                let candidates = cx
                    .background_spawn(
                        async move { resolve_notes(linked, skip, lookup.as_ref()).await },
                    )
                    .await;
                let mut checked = Vec::new();
                for (link, note) in candidates {
                    if recheck {
                        // The file finder can already have followed an alias. Ask it
                        // about the original link again after resolving the covers.
                        let Some(editor) = editor.upgrade() else {
                            break;
                        };
                        let now = cx.update(|cx| find_linked_file(&editor, link, cx)).await;
                        smol::future::yield_now().await;
                        if now.as_ref() != Some(&note.path) {
                            continue;
                        }
                    }
                    checked.push(note);
                }
                cx.background_spawn(async move { read_notes(checked, recheck, fs, edits).await })
                    .await
            }
            None => Vec::new(),
        };
        let figures = found_figures
            .into_iter()
            .zip(pictures.await)
            .map(|((_, figure), picture)| Figure { picture, ..figure })
            .collect();
        NoteSource {
            title,
            text,
            on_screen,
            figures,
            linked,
        }
    })
}

pub(crate) fn title(file_name: &str) -> String {
    file_name
        .rsplit_once('.')
        .filter(|(_, extension)| is_note_extension(extension))
        .map_or(file_name, |(name, _)| name)
        .to_string()
}

// A linked note may be open in a different window. Take cheap snapshots
// here and only copy text for links we actually follow.
fn unsaved_notes(cx: &App) -> Vec<(PathBuf, language::BufferSnapshot)> {
    let mut seen = HashSet::default();
    note_editors(cx)
        .into_iter()
        .filter_map(|editor| {
            let editor = editor.read(cx);
            let buffer = editor.buffer().read(cx).as_singleton()?;
            if !seen.insert(buffer.entity_id()) {
                return None;
            }
            let buffer = buffer.read(cx);
            if !buffer.is_dirty() {
                return None;
            }
            Some((NoteKey::of(editor, cx).file(cx)?, buffer.snapshot()))
        })
        .collect()
}

/// The remembered files of the covered notes and the names of their open pages.
/// The remembered file stays the only key for unsaved words.
pub(crate) fn covered_names(cx: &App) -> HashSet<PathBuf> {
    let mut names = covered_files(cx);
    if names.is_empty() {
        return names;
    }
    let covered = names.clone();
    for editor in note_editors(cx) {
        let editor = editor.read(cx);
        let Some(key) = NoteKey::of(editor, cx).file(cx) else {
            continue;
        };
        if !covered.contains(&key) {
            continue;
        }
        let Some(buffer) = editor.buffer().read(cx).as_singleton() else {
            continue;
        };
        let buffer = buffer.read(cx);
        let Some(file) = buffer.file().and_then(|file| file.as_local()) else {
            continue;
        };
        names.insert(file.abs_path(cx));
    }
    names
}

struct LinkedNote {
    path: PathBuf,
    real_path: PathBuf,
    raw_key: PathBuf,
    key: PathBuf,
}

async fn resolve_notes(
    paths: Vec<(LinkedFile, PathBuf)>,
    names: HashSet<PathBuf>,
    fs: &dyn Fs,
) -> Vec<(LinkedFile, LinkedNote)> {
    let case_sensitive = fs.is_case_sensitive().await;
    let mut requested = Vec::new();
    for (link, path) in paths {
        if let Some(real_path) = fs.canonicalize(&path).await.log_err() {
            let note = LinkedNote {
                raw_key: NoteKey::path_key(path.clone(), case_sensitive),
                key: NoteKey::path_key(real_path.clone(), case_sensitive),
                path,
                real_path,
            };
            requested.push((link, note));
        }
    }
    let mut excluded = HashSet::default();
    for name in names {
        if let Ok(real) = fs.canonicalize(&name).await {
            excluded.insert(NoteKey::path_key(real, case_sensitive));
        }
        excluded.insert(NoteKey::path_key(name, case_sensitive));
    }
    requested.retain(|(_, note)| {
        !excluded.contains(&note.key)
            && !excluded.contains(&note.raw_key)
            && !is_drawing(&note.path)
    });
    requested
}

/// In the order given, each once and without the open note.
async fn read_notes(
    paths: Vec<LinkedNote>,
    recheck: bool,
    fs: Arc<dyn Fs>,
    edits: Vec<(PathBuf, language::BufferSnapshot)>,
) -> Vec<OtherNote> {
    let mut current = HashMap::default();
    for (path, snapshot) in edits {
        // Where two windows disagree there is no safe version to send.
        current
            .entry(path)
            .and_modify(|copy| *copy = None)
            .or_insert(Some(snapshot));
    }
    let mut seen = HashSet::default();
    let mut notes = Vec::new();
    for note in paths {
        let LinkedNote {
            path,
            real_path,
            key,
            raw_key,
        } = note;
        if seen.contains(&raw_key) || seen.contains(&key) {
            continue;
        }
        // A project wikilink can keep its name while the file behind it changes.
        if recheck && fs.canonicalize(&path).await.ok().as_ref() != Some(&real_path) {
            continue;
        }
        seen.insert(key.clone());
        let is_wanted = fs
            .metadata(&real_path)
            .await
            .log_err()
            .flatten()
            .is_some_and(|file| !file.is_dir && !file.is_fifo && file.len <= MAX_LINKED_NOTE_BYTES);
        if !is_wanted {
            continue;
        }
        let text = match current.remove(&key) {
            Some(Some(snapshot)) if snapshot.len() as u64 <= MAX_LINKED_NOTE_BYTES => {
                Some(snapshot.text())
            }
            Some(_) => None,
            None => fs.load(&real_path).await.log_err(),
        };
        if let Some(text) = text {
            notes.push(OtherNote {
                path,
                text: outgoing::for_talk(&text.replace("\r\n", "\n")).into(),
            });
        }
    }
    notes
}

/// An Excalidraw drawing is kept in a note as packed data, which says nothing.
fn is_drawing(path: &Path) -> bool {
    path.file_stem()
        .is_some_and(|name| name.to_string_lossy().ends_with(".excalidraw"))
}

fn as_picture(image: &RenderImage) -> anyhow::Result<Picture> {
    let size = image.size(0);
    let mut pixels = image.as_bytes(0).context("the picture is empty")?.to_vec();
    // GPUI keeps blue first.
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let pixels = image::RgbaImage::from_raw(
        u32::try_from(size.width.0)?,
        u32::try_from(size.height.0)?,
        pixels,
    )
    .context("the picture is cut off")?;
    picture::shrink(pixels)
}

/// The lines of the note that show, by how high each is drawn. `None` before the
/// first drawing, or when all are covered.
fn rows_on_screen(
    editor: &Editor,
    covered_from: Option<u32>,
    kept_from_view: &[Rows],
    cx: &mut Context<Editor>,
) -> Option<Rows> {
    let visible_lines = editor.visible_line_count()?;
    let top = editor.scroll_position(cx).y;
    let snapshot = editor.display_snapshot(cx);
    let bottom = snapshot.row_after_visual_offset(top, visible_lines);
    // A sliver of a line that is scrolled out does not count.
    let last_row = snapshot.max_point().row().0;
    let top_row = ((top + 0.05) as u32).min(last_row);
    let bottom_row = ((bottom - 0.05) as u32).clamp(top_row, last_row);
    let row = |row, bias| {
        snapshot
            .display_point_to_point(DisplayPoint::new(DisplayRow(row), 0), bias)
            .row
    };
    let first = row(top_row, Bias::Left);
    let mut last = row(bottom_row, Bias::Right);
    if let Some(covered_from) = covered_from {
        // The covered text hangs on the last row that shows.
        last = last.min(covered_from.checked_sub(1)?);
    }
    // Nor at either end what is kept from view. What is so in between is left out in words.
    let is_kept = |row: u32| kept_from_view.iter().any(|kept| kept.contains(&row));
    let first = (first..=last).find(|row| !is_kept(*row))?;
    let last = (first..=last).rev().find(|row| !is_kept(*row))?;
    (first <= last).then_some(first..=last)
}

fn selected(
    editor: &Editor,
    text: &str,
    changes: &[outgoing::Change],
    cx: &mut Context<Editor>,
) -> Option<Selected> {
    let snapshot = editor.display_snapshot(cx);
    let selection = if is_reading(editor) {
        selected_on_page(editor, cx)?
    } else {
        // Adjusted, a cursor inside a drawn widget is a selection of all of it.
        let newest = editor.selections.newest_anchor();
        if newest.start == newest.end {
            return None;
        }
        editor.selections.newest_adjusted(&snapshot).range()
    };
    let (start, mut end) = (selection.start, selection.end);
    if start == end {
        return None;
    }
    let buffer = snapshot.buffer_snapshot();
    if end.column == 0 {
        // The line break is selected, and nothing of the line after it.
        let row = end.row.saturating_sub(1);
        end = Point::new(row, buffer.line_len(MultiBufferRow(row)));
        if start == end && start.column > 0 {
            return None;
        }
    }
    let is_whole_lines =
        start.column == 0 && end.column == buffer.line_len(MultiBufferRow(end.row));
    // A selection may begin and end inside a comment or link destination.
    // Its own text need not contain the marks that make it private.
    let first = buffer.point_to_offset(start).0;
    let last = buffer.point_to_offset(end).0;
    let mut private = changes
        .iter()
        .filter(|(range, _)| range.start < last && first < range.end)
        .peekable();
    let words = if private.peek().is_none() {
        Some(buffer.text_for_range(start..end).collect())
    } else {
        // What lies in it as a whole is left out as in the note.
        private
            .all(|(range, _)| first <= range.start && range.end <= last)
            .then(|| outgoing::written(text, changes, first..last))
            .filter(|words| !words.trim().is_empty())
    };
    Some(Selected {
        rows: start.row..=end.row,
        text: words.filter(|_| !is_whole_lines),
    })
}

#[cfg(test)]
mod tests {
    use editor::{SelectionEffects, scroll::Autoscroll};
    use fs::FakeFs;
    use gpui::{TestAppContext, VisualTestContext, px, size};
    use indoc::indoc;
    use language::{Language, LanguageConfig};
    use markdown_live_preview::ToggleSheet;
    use markdown_live_preview::covered_from;
    use pretty_assertions::assert_eq;
    use project::Project;
    use settings::SettingsStore;
    use suzuri_voice::{
        context::TalkContext,
        partner::{MessagePart, Question},
    };
    use workspace::{MultiWorkspace, Workspace};

    use super::*;
    use crate::tests::draw;

    /// A folder on disk with one of its notes open. Pictures and the names of
    /// files are read from the disk itself, so the project's fake file system
    /// holds the same files at the same paths.
    struct Vault<'a> {
        folder: PathBuf,
        file_system: Arc<FakeFs>,
        workspace: Entity<Workspace>,
        note: Entity<Editor>,
        cx: &'a mut VisualTestContext,
        _directory: tempfile::TempDir,
    }

    impl<'a> Vault<'a> {
        async fn open(cx: &'a mut TestAppContext, files: &[(&str, &[u8])], note: &str) -> Self {
            Self::open_on(cx, files, note, "", true).await
        }

        /// `opened` is what the window is opened on: the folder when empty.
        async fn open_on(
            cx: &'a mut TestAppContext,
            files: &[(&str, &[u8])],
            note: &str,
            opened: &str,
            is_vault: bool,
        ) -> Self {
            cx.update(|cx| {
                zlog::init_test();
                let settings = SettingsStore::test(cx);
                cx.set_global(settings);
                theme_settings::init(theme::LoadThemes::JustBase, cx);
                editor::init(cx);
                markdown_live_preview::init(cx);
            });
            let directory = tempfile::tempdir().expect("a folder for the test");
            let folder = std::fs::canonicalize(directory.path()).expect("the folder is there");
            let file_system = FakeFs::new(cx.executor());
            if is_vault {
                std::fs::create_dir(folder.join(".obsidian")).expect("a mark of the vault");
            }
            for (path, content) in files {
                let path = folder.join(path);
                let parent = path.parent().expect("a file is in a folder");
                std::fs::create_dir_all(parent).expect("a folder for the file");
                std::fs::write(&path, content).expect("the file is written");
                file_system.create_dir(parent).await.expect("a folder");
                file_system.insert_file(&path, content.to_vec()).await;
            }
            let opened = if opened.is_empty() {
                folder.clone()
            } else {
                folder.join(opened)
            };
            let project = Project::test(file_system.clone(), [opened.as_path()], cx).await;
            project.read_with(cx, |project, _| {
                project.languages().add(language::markdown_lang());
                project.languages().add(markdown_inline());
            });
            let (root, cx) =
                cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
            let workspace = root.read_with(cx, |root, _| root.workspace().clone());
            let note = workspace
                .update_in(cx, |workspace, window, cx| {
                    workspace.open_abs_path(folder.join(note), Default::default(), window, cx)
                })
                .await
                .expect("the note opens")
                .downcast::<Editor>()
                .expect("in an editor");
            draw(cx);
            Self {
                folder,
                file_system,
                workspace,
                note,
                cx,
                _directory: directory,
            }
        }

        async fn gather(&mut self) -> NoteSource {
            let note = self.note.clone();
            self.cx.update(|_, cx| gather(&note, cx)).await
        }

        fn view(&mut self) -> NoteView {
            self.note
                .update(self.cx, |note, cx| note_view(note, None, cx))
        }

        fn ask(&mut self, context: &mut TalkContext) -> String {
            let view = self.view();
            asked(context, &view)
        }

        fn set_text(&mut self, text: &str) {
            self.note
                .update_in(self.cx, |note, window, cx| note.set_text(text, window, cx));
            self.draw();
        }

        fn click(&mut self, selector: &'static str) {
            let bounds = self.cx.debug_bounds(selector).expect("it is drawn");
            self.cx
                .simulate_click(bounds.center(), gpui::Modifiers::none());
            self.draw();
        }

        fn resize(&mut self, height: f32) {
            self.cx.simulate_resize(size(px(800.), px(height)));
            self.draw();
        }

        fn press(&mut self, action: &str) {
            self.cx.update(|window, cx| {
                let action = cx.build_action(action, None).expect("an action");
                window.dispatch_action(action, cx);
            });
            self.draw();
        }

        fn draw(&mut self) {
            // What a callout holds gets its height in the frame after the first.
            draw(self.cx);
            draw(self.cx);
        }

        fn select(&mut self, start: (u32, u32), end: (u32, u32)) {
            self.note.update_in(self.cx, |note, window, cx| {
                note.change_selections(
                    SelectionEffects::scroll(Autoscroll::newest()),
                    window,
                    cx,
                    |selections| {
                        selections
                            .select_ranges([Point::new(start.0, start.1)..Point::new(end.0, end.1)])
                    },
                );
            });
            self.draw();
        }
    }

    fn markdown_inline() -> Arc<Language> {
        Arc::new(
            Language::new(
                LanguageConfig {
                    name: "Markdown-Inline".into(),
                    hidden: true,
                    ..LanguageConfig::default()
                },
                Some(tree_sitter_md::INLINE_LANGUAGE.into()),
            )
            .with_highlights_query(include_str!(
                "../../grammars/src/markdown-inline/highlights.scm"
            ))
            .expect("a query that can be read"),
        )
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(width, height, image::Rgb([200, 100, 50]))
            .write_to(&mut png, image::ImageFormat::Png)
            .expect("a picture");
        png.into_inner()
    }

    fn titles(source: &NoteSource) -> Vec<String> {
        source
            .linked
            .iter()
            .map(|note| {
                let name = note.path.file_name().expect("a file has a name");
                name.to_string_lossy().into_owned()
            })
            .collect()
    }

    fn asked(context: &mut TalkContext, view: &NoteView) -> String {
        let question = Question {
            text: "Why?".into(),
            typed: false,
            replaces: false,
            heard: None,
        };
        context
            .question(&view.text, &view.situation, &question)
            .parts
            .into_iter()
            .filter_map(|part| match part {
                MessagePart::Text(text) => Some(text),
                MessagePart::Picture(_) => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[gpui::test]
    async fn test_unsaved_text_is_what_is_sent(cx: &mut TestAppContext) {
        let mut vault = Vault::open(cx, &[("Beam.md", b"It bends.\n")], "Beam.md").await;
        vault.note.update_in(vault.cx, |note, window, cx| {
            note.insert("Not saved. ", window, cx)
        });
        let source = vault.gather().await;
        assert_eq!(source.title, "Beam");
        assert_eq!(source.text, "Not saved. It bends.\n");
        assert_eq!(vault.view().text, source.text);
        let on_disk = vault
            .file_system
            .load(&vault.folder.join("Beam.md"))
            .await
            .expect("the file");
        assert_eq!(on_disk, "It bends.\n");
    }

    #[gpui::test]
    async fn test_linked_notes_come_nearest_to_the_screen_first(cx: &mut TestAppContext) {
        let filler = "A line of the note.\n\n".repeat(40);
        let note = format!(
            "[[Top]] and [[Beam]]\n\n{filler}[[Middle]]\n\n{filler}\
             [[Bottom]] and [again](sub/Bottom.md) and [[Drawing.excalidraw]]\n"
        );
        let mut vault = Vault::open(
            cx,
            &[
                ("Beam.md", note.as_bytes()),
                ("Top.md", b"top"),
                ("Middle.qmd", b"middle"),
                ("sub/Bottom.md", b"first\r\nsecond"),
                ("Drawing.excalidraw.md", b"packed"),
            ],
            "Beam.md",
        )
        .await;
        vault.resize(300.);
        assert_eq!(
            titles(&vault.gather().await),
            ["Top.md", "Middle.qmd", "Bottom.md"]
        );

        let last_row = note.lines().count() as u32 - 1;
        vault.select((last_row, 0), (last_row, 0));
        let source = vault.gather().await;
        let on_screen = source.on_screen.clone().expect("the note was drawn");
        assert!(on_screen.contains(&last_row) && *on_screen.start() > 80);
        assert_eq!(titles(&source), ["Bottom.md", "Middle.qmd", "Top.md"]);
        assert_eq!(&*source.linked[0].text, "first\nsecond");
    }

    #[gpui::test]
    async fn test_figures_are_read_as_the_preview_finds_them(cx: &mut TestAppContext) {
        let note = indoc! {"
            ![[plot.png]]

            > [!note] Seen from the side
            > ![[beam.png|300]]

            ![drawn](figures/a%20line.svg)

            ![[gone.png]] ![](Beam.md)

            ![the same](figures/plot.png)
        "};
        let line = br#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20">
            <path d="M0 10H40" stroke="black"/></svg>"#;
        let mut vault = Vault::open(
            cx,
            &[
                ("Beam.md", note.as_bytes()),
                ("figures/plot.png", &png(60, 30)),
                ("figures/beam.png", &png(1500, 750)),
                ("figures/a line.svg", line),
            ],
            "Beam.md",
        )
        .await;
        let source = vault.gather().await;
        let mut figures = source
            .figures
            .iter()
            .map(|figure| {
                let size = figure
                    .picture
                    .as_ref()
                    .map(|picture| (picture.width, picture.height));
                (figure.rows.clone(), figure.name.as_str(), size)
            })
            .collect::<Vec<_>>();
        figures.sort();
        assert_eq!(
            figures,
            [
                (vec![0, 9], "plot.png", Some((60, 30))),
                (vec![3], "beam.png", Some((1200, 600))),
                (vec![5], "a line.svg", Some((80, 40))),
                (vec![7], "Beam.md", None),
                (vec![7], "gone.png", None),
            ]
        );
        assert_eq!(titles(&source), Vec::<String>::new());

        let plot = source
            .figures
            .iter()
            .find(|figure| figure.name == "plot.png");
        let plot = plot
            .and_then(|figure| figure.picture.as_ref())
            .expect("a picture");
        let pixels = image::load_from_memory(&plot.png).expect("a PNG").to_rgb8();
        assert_eq!(pixels.get_pixel(5, 5), &image::Rgb([200, 100, 50]));
    }

    #[gpui::test]
    async fn test_only_the_nearest_figures_are_read(cx: &mut TestAppContext) {
        let picture = png(4, 4);
        let names = (0..25)
            .map(|number| format!("{number}.png"))
            .collect::<Vec<_>>();
        let note = names
            .iter()
            .map(|name| format!("![[{name}]]\n{}", "\nline\n".repeat(20)))
            .collect::<String>();
        let mut files = vec![("Beam.md", note.as_bytes())];
        files.extend(names.iter().map(|name| (name.as_str(), picture.as_slice())));
        let mut vault = Vault::open(cx, &files, "Beam.md").await;
        // At the end of the note, where the nearest are not the first.
        let last_row = note.lines().count() as u32 - 1;
        vault.select((last_row, 0), (last_row, 0));
        let source = vault.gather().await;
        assert_eq!(source.figures.len(), 25);
        let mut not_read = source
            .figures
            .iter()
            .filter(|figure| figure.picture.is_none())
            .map(|figure| figure.name.as_str())
            .collect::<Vec<_>>();
        not_read.sort();
        assert_eq!(not_read, ["0.png", "1.png", "2.png", "3.png", "4.png"]);
        let (context, _) = TalkContext::open(source, None);
        assert_eq!(context.summary().pictures, MAX_PICTURES);
    }

    #[gpui::test]
    async fn test_a_note_alone_without_a_folder(cx: &mut TestAppContext) {
        let mut vault = Vault::open_on(
            cx,
            &[
                ("Beam.md", b"As in [[Lab]].\n"),
                ("Lab.md", b"Steel."),
                ("Neighbour.md", b"Not linked."),
            ],
            "Beam.md",
            "Beam.md",
            false,
        )
        .await;
        let source = vault.gather().await;
        assert_eq!(source.title, "Beam");
        assert_eq!(titles(&source), ["Lab.md"]);
    }

    #[gpui::test]
    async fn test_an_unsaved_new_note_has_only_its_text(cx: &mut TestAppContext) {
        let mut vault = Vault::open(cx, &[("Beam.md", b"It bends.\n")], "Beam.md").await;
        let project = vault
            .workspace
            .read_with(vault.cx, |workspace, _| workspace.project().clone());
        let note = vault.cx.update(|window, cx| {
            let buffer = project.update(cx, |project, cx| {
                project.create_local_buffer("A new thought.", None, false, cx)
            });
            cx.new(|cx| Editor::for_buffer(buffer, Some(project), window, cx))
        });
        let source = vault.cx.update(|_, cx| gather(&note, cx)).await;
        assert_eq!(
            source,
            NoteSource {
                title: "Untitled".into(),
                text: "A new thought.".into(),
                ..NoteSource::default()
            }
        );
        vault.draw();
    }

    #[gpui::test]
    async fn test_the_rows_on_screen_are_those_that_show(cx: &mut TestAppContext) {
        let note = format!(
            "Start\n\n{}# Heading\n\n> [!note] Callout\n> one\n>\n> two\n\n{}",
            "line\n".repeat(20),
            "line\n".repeat(30)
        );
        let mut vault = Vault::open(cx, &[("Beam.md", note.as_bytes())], "Beam.md").await;
        vault.resize(300.);
        let all_fit = vault.view().situation.on_screen.expect("it was drawn");
        assert_eq!(*all_fit.start(), 0);
        assert!((8..16).contains(all_fit.end()), "{all_fit:?}");

        // The heading is the first line, whole, and then the callout, whose last
        // line shows only if the callout does to its end.
        let mut ends = Vec::new();
        for height in [100., 200., 260., 300., 400.] {
            vault.resize(height);
            vault.note.update_in(vault.cx, |note, window, cx| {
                let snapshot = note.display_snapshot(cx);
                let top = editor::display_map::ToDisplayPoint::to_display_point(
                    &Point::new(22, 0),
                    &snapshot,
                );
                let top = f64::from(top.row().0);
                note.set_scroll_position(gpui::point(0., top), window, cx);
            });
            vault.draw();
            let on_screen = vault.view().situation.on_screen.expect("it was drawn");
            assert_eq!(*on_screen.start(), 22, "at a height of {height}");
            assert!(
                !(24..27).contains(on_screen.end()),
                "a callout is there to its last line, not to {}",
                on_screen.end()
            );
            ends.push(*on_screen.end());
        }
        assert!(ends.is_sorted() && ends.contains(&27), "{ends:?}");
    }

    #[gpui::test]
    async fn test_nothing_under_the_sheet_is_on_screen(cx: &mut TestAppContext) {
        let note = indoc! {r"
            Before

            First line
            of a paragraph.

            $$
            \begin{aligned}
            a &= b \\
              &= c \\
              &= d
            \end{aligned}
            $$

            After
        "};
        let mut vault = Vault::open(cx, &[("Beam.md", note.as_bytes())], "Beam.md").await;
        assert_eq!(vault.view().situation.covered_from, None);
        vault.cx.dispatch_action(ToggleSheet);
        vault.draw();
        let mut shown = Vec::new();
        while let Situation {
            covered_from: Some(covered_from),
            on_screen,
            ..
        } = vault.view().situation
        {
            shown.push((covered_from, on_screen.expect("something shows")));
            assert!(shown.len() < 10, "{shown:?}");
            vault.press("editor::MoveDown");
        }
        // One press only moves the cursor to the second line of the paragraph.
        shown.dedup();
        assert_eq!(
            shown,
            [(2, 0..=0), (5, 0..=3), (8, 0..=7), (9, 0..=8), (13, 0..=11)]
        );
    }

    #[gpui::test]
    async fn test_the_selection_is_told(cx: &mut TestAppContext) {
        let note = "One line\nTwo lines\n\nThree lines\n";
        let mut vault = Vault::open(cx, &[("Beam.md", note.as_bytes())], "Beam.md").await;
        let mut selected = |start, end| {
            vault.select(start, end);
            vault
                .view()
                .situation
                .selected
                .map(|selected| (selected.rows, selected.text))
        };
        assert_eq!(selected((0, 0), (0, 0)), None);
        assert_eq!(selected((1, 4), (1, 4)), None);
        assert_eq!(
            selected((1, 4), (1, 9)),
            Some((1..=1, Some("lines".into())))
        );
        assert_eq!(selected((0, 0), (2, 0)), Some((0..=1, None)));
        assert_eq!(selected((0, 0), (1, 9)), Some((0..=1, None)));
        assert_eq!(
            selected((0, 4), (1, 3)),
            Some((0..=1, Some("line\nTwo".into())))
        );
        assert_eq!(
            selected((1, 4), (2, 0)),
            Some((1..=1, Some("lines".into())))
        );
        assert_eq!(selected((1, 9), (2, 0)), None);
    }

    #[gpui::test]
    async fn test_a_cursor_that_nobody_sees_selects_nothing(cx: &mut TestAppContext) {
        let note = "---\nlang: en\n---\nBefore\n\n$$\n\\frac{a}{b}\n$$\n\nAfter\n";
        let mut vault = Vault::open(cx, &[("Beam.md", note.as_bytes())], "Beam.md").await;
        // In the properties, which stay drawn in writing too.
        vault.select((0, 0), (0, 0));
        assert_eq!(vault.view().situation.selected, None);
        vault.press("markdown::ToggleReadingMode");
        assert_eq!(vault.view().situation.selected, None);

        let place = |vault: &mut Vault, row| {
            vault.note.update_in(vault.cx, |note, window, cx| {
                let map = note.display_snapshot(cx);
                let start = map.buffer_snapshot().anchor_after(Point::new(row, 0));
                let top = note.window_y_of_text(start, &map, window, cx);
                let left = note.last_bounds().expect("it is drawn").center().x;
                gpui::point(left, top.expect("the row is drawn").start)
            })
        };
        let formula = place(&mut vault, 5);
        let after = place(&mut vault, 9);
        assert!(after.y > formula.y);
        vault.cx.simulate_click(
            gpui::point(formula.x, (formula.y + after.y) / 2.),
            gpui::Modifiers::none(),
        );
        vault.draw();
        vault.note.update(vault.cx, |note, cx| {
            let map = note.display_snapshot(cx);
            let clicked = note.selections.newest_adjusted(&map).range();
            assert_eq!(clicked, Point::new(5, 0)..Point::new(7, 2));
        });
        assert_eq!(vault.view().situation.selected, None);
        vault.select((9, 0), (9, 5));
        let selected = vault.view().situation.selected;
        assert_eq!(selected.map(|selected| selected.rows), Some(9..=9));
    }

    #[gpui::test]
    async fn test_gathering_reads_nothing_outside(cx: &mut TestAppContext) {
        let mut vault = Vault::open(
            cx,
            &[
                (
                    "Beam.md",
                    b"[a](../../secret.md) [b](sub) [[sub]] [c](sub/) ![[../../secret.png]] [[Lab]]\n",
                ),
                ("sub/Lab.md", b"Steel."),
            ],
            "Beam.md",
        )
        .await;
        let source = vault.gather().await;
        assert_eq!(titles(&source), ["Lab.md"]);
        assert_eq!(source.figures.len(), 1);
        assert!(source.figures.iter().all(|figure| figure.picture.is_none()));
    }

    #[gpui::test]
    async fn test_the_first_message_from_a_real_note(cx: &mut TestAppContext) {
        let note = indoc! {"
            ---
            lang: en
            ---
            # Beam

            ![[beam.png]]

            It bends as in [[Method]], tried in [the lab](Lab.md).
        "};
        let mut vault = Vault::open(
            cx,
            &[
                ("Beam.md", note.as_bytes()),
                ("Method.md", b"# Method\n\nCut, then sum.\n"),
                ("Lab.md", b"Steel."),
                ("Other.md", b"Not linked."),
                ("beam.png", &png(60, 30)),
            ],
            "Beam.md",
        )
        .await;
        let source = vault.gather().await;
        let (mut context, opening) = TalkContext::open(source, None);
        let text = |parts: &[MessagePart]| {
            parts
                .iter()
                .map(|part| match part {
                    MessagePart::Text(text) => text.clone(),
                    MessagePart::Picture(picture) => {
                        format!("#{}x{}", picture.width, picture.height)
                    }
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        assert_eq!(
            text(&opening.message.parts),
            indoc! {"
                Open note:

                4| # Beam
                6| [Embedded item]
                8| It bends as in Method, tried in the lab.
                The figure on line 6:
                #60x30
                Linked note:
                # Method

                Cut, then sum.

                Linked note:
                Steel.
                The student has not said anything yet. Just say: ok"}
        );

        vault.select((7, 3), (7, 8));
        let NoteView {
            text: now,
            situation,
        } = vault.view();
        let question = Question {
            text: "What does this mean?".into(),
            typed: false,
            replaces: false,
            heard: None,
        };
        assert_eq!(
            text(&context.question(&now, &situation, &question).parts),
            "[On screen: lines 4 to 8. Selected on line 8: \"bends\".]\nWhat does this mean?"
        );
    }

    #[gpui::test]
    async fn private_voice_material_stays_here(cx: &mut TestAppContext) {
        let note = "---\ntags: secret\n---\n# Beam\n\n%%secret%%\n\n$$\nx = 2 % secret\n$$\n\n| A | B |\n| - | - |\n| 1 | 2 |\n\n[method](Other.md)\n\n![[plot.png]]\n";
        let mut vault = Vault::open(
            cx,
            &[
                ("Beam.md", note.as_bytes()),
                ("Other.md", b"Steel. <!--secret--> /srv/secret/a"),
                ("plot.png", &png(60, 30)),
            ],
            "Beam.md",
        )
        .await;
        let (_, opening) = TalkContext::open(vault.gather().await, None);
        let mut text = String::new();
        let mut pictures = 0;
        for part in opening.message.parts {
            match part {
                MessagePart::Text(words) => text.push_str(&words),
                MessagePart::Picture(_) => pictures += 1,
            }
        }
        assert!(!text.contains("secret"), "{text}");
        for wanted in [
            "4| # Beam",
            "9| x = 2",
            "| A | B |",
            "| 1 | 2 |",
            "Steel.",
            "method",
            "line 18",
        ] {
            assert!(text.contains(wanted), "{wanted} missing in {text}");
        }
        assert_eq!(pictures, 1);
    }

    #[gpui::test]
    async fn private_voice_links_are_not_followed(cx: &mut TestAppContext) {
        let note = b"%% [[Other]] ![[hidden.png]] %%\n\nSee [[Visible]].";
        let mut vault = Vault::open(
            cx,
            &[
                ("Beam.md", note),
                ("Other.md", b"secret"),
                ("Visible.md", b"shown"),
                ("hidden.png", &png(5, 5)),
            ],
            "Beam.md",
        )
        .await;
        let source = vault.gather().await;
        assert!(
            source.figures.is_empty()
                && source.linked.len() == 1
                && source.linked[0].text.as_ref() == "shown",
            "{source:?}"
        );
    }

    #[gpui::test]
    async fn private_voice_selection_has_no_words_from_inside_a_comment(cx: &mut TestAppContext) {
        let mut vault = Vault::open(cx, &[("Beam.md", b"start %%secret%% end")], "Beam.md").await;
        vault.select((0, 8), (0, 14));
        assert!(
            vault
                .view()
                .situation
                .selected
                .and_then(|selected| selected.text)
                .is_none()
        );
    }

    #[gpui::test]
    async fn a_selected_sentence_with_a_link_is_told(cx: &mut TestAppContext) {
        let note = b"So: see [the proof](secret.md) and `x` here %%secret%% now.";
        let mut vault = Vault::open(cx, &[("Beam.md", note)], "Beam.md").await;
        let mut selected = |start, end| {
            vault.select((0, start), (0, end));
            vault.view().situation.selected.and_then(|it| it.text)
        };
        assert_eq!(
            selected(4, 43).as_deref(),
            Some("see the proof and `x` here")
        );
        assert_eq!(selected(4, 25), None, "it ends inside the address");
    }

    #[gpui::test]
    async fn private_voice_file_names_stay_here(cx: &mut TestAppContext) {
        let note = b"# Beam\n\n[the proof](secret-link.md)\n\n![figure](secret-figure.png)";
        let mut vault = Vault::open(
            cx,
            &[("secret-title.md", note), ("secret-link.md", b"Steel.")],
            "secret-title.md",
        )
        .await;
        let (_, opening) = TalkContext::open(vault.gather().await, None);
        for part in opening.message.parts {
            if let MessagePart::Text(text) = part {
                assert!(!text.contains("secret"), "{text}");
            }
        }
    }

    #[gpui::test]
    async fn private_voice_linked_notes_use_unsaved_edits(cx: &mut TestAppContext) {
        let mut vault = Vault::open(
            cx,
            &[("Beam.md", b"[[Method]]"), ("Method.md", b"old words")],
            "Method.md",
        )
        .await;
        vault.select((0, 0), (0, 9));
        vault.note.update_in(vault.cx, |note, window, cx| {
            note.insert("new words %%secret%%", window, cx)
        });
        let _edited = vault.note.clone();
        vault.note = vault
            .workspace
            .update_in(vault.cx, |workspace, window, cx| {
                workspace.open_abs_path(
                    vault.folder.join("Beam.md"),
                    Default::default(),
                    window,
                    cx,
                )
            })
            .await
            .expect("open the first note")
            .downcast::<Editor>()
            .expect("a note");
        vault.draw();
        let source = vault.gather().await;
        assert_eq!(source.linked.len(), 1);
        assert_eq!(source.linked[0].text.trim(), "new words");
    }

    #[gpui::test]
    async fn code_goes_along_and_opens_nothing(cx: &mut TestAppContext) {
        let note = "# Beam\n\n    load = 5\n    [[Other]]\n\n- Load\n    - A steel bar\n\n`load`, `[[Other]]`\n\n~~~rust\nopen(load, \"/srv/secret/a\");\n![[plot.png]]\n~~~";
        let files: [(&str, &[u8]); 3] = [
            ("Beam.md", note.as_bytes()),
            ("Other.md", b"secret"),
            ("plot.png", &png(5, 5)),
        ];
        let mut vault = Vault::open(cx, &files, "Beam.md").await;
        let source = vault.gather().await;
        let sent = note.replace("/srv/secret/a", "").replace("plot.png", "");
        assert_eq!(source.text, sent);
        assert!(
            source.linked.is_empty() && source.figures.is_empty(),
            "{source:?}"
        );
    }

    #[gpui::test]
    async fn removing_a_comment_does_not_make_a_figure(cx: &mut TestAppContext) {
        let mut vault = Vault::open(
            cx,
            &[
                ("Beam.md", b"!%%not an embed%%[[plot.png]]"),
                ("plot.png", &png(5, 5)),
            ],
            "Beam.md",
        )
        .await;
        let source = vault.gather().await;
        assert!(source.figures.is_empty(), "{source:?}");
    }

    #[gpui::test]
    async fn private_voice_a_covered_picture_keeps_its_line(cx: &mut TestAppContext) {
        let mut vault = Vault::open(
            cx,
            &[
                ("Beam.md", b"Beam\n\n![[plot.png]]"),
                ("plot.png", &png(5, 5)),
            ],
            "Beam.md",
        )
        .await;
        let (mut context, opening) = TalkContext::open(vault.gather().await, None);
        assert!(
            opening
                .message
                .parts
                .iter()
                .any(|part| matches!(part, MessagePart::Picture(_)))
        );
        let mut view = vault.view();
        view.situation.covered_from = Some(2);
        let question = Question {
            text: "Why?".into(),
            typed: false,
            replaces: false,
            heard: None,
        };
        let sent = context.question(&view.text, &view.situation, &question);
        assert!(
            sent.parts.iter().any(
                |part| matches!(part,MessagePart::Text(text) if text.contains("Covered: line 3."))
            ),
            "{sent:?}"
        );
    }

    #[gpui::test]
    async fn privacy_of_a_caption_crossing_the_sheet(cx: &mut TestAppContext) {
        let note = "# Beam [\nSecret](Method.md)\n\nEnd.";
        let mut vault = Vault::open(cx, &[("Beam.md", note.as_bytes())], "Beam.md").await;
        vault.cx.dispatch_action(ToggleSheet);
        vault.draw();
        let now = vault.view();
        assert_eq!(now.situation.covered_from, Some(1));
        let source = vault.gather().await;
        assert!(!source.text.contains("Secret"), "{}", source.text);
        assert!(!now.text.contains("Secret"), "{}", now.text);
    }

    #[gpui::test]
    async fn privacy_of_a_link_under_a_sheet(cx: &mut TestAppContext) {
        let mut vault = Vault::open(
            cx,
            &[
                ("Beam.md", b"[[Method]]"),
                ("Method.md", b"Visible\n\nSecret answer."),
            ],
            "Method.md",
        )
        .await;
        let method = vault.note.clone();
        vault.note = vault
            .workspace
            .update_in(vault.cx, |workspace, window, cx| {
                workspace.open_abs_path(
                    vault.folder.join("Beam.md"),
                    Default::default(),
                    window,
                    cx,
                )
            })
            .await
            .expect("open the first note")
            .downcast::<Editor>()
            .expect("a note");
        method.update_in(vault.cx, |note, window, cx| {
            let text = note.buffer().read(cx).snapshot(cx);
            let start = text.text().find("Visible").expect("the first line");
            let anchor = text.anchor_before(multi_buffer::MultiBufferOffset(start));
            markdown_live_preview::lay_sheet(note, anchor, window, cx);
            assert!(covered_from(note, cx).is_some());
        });
        let source = vault.gather().await;
        assert!(
            source
                .linked
                .iter()
                .all(|note| !note.text.contains("Secret"))
        );
    }

    #[gpui::test]
    async fn a_folded_box_in_an_open_or_folded_box_is_named_once(cx: &mut TestAppContext) {
        let mut vault = Vault::open(
            cx,
            &[(
                "Beam.md",
                b"> [!note] Open\n> > [!tip]- Inner\n> > Hidden.\n\nBelow.\n",
            )],
            "Beam.md",
        )
        .await;
        let cases = [
            (
                "> [!note] Open\n> > [!tip]- Inner\n> > Hidden.\n\nBelow.\n",
                "[On screen: lines 1 to 2, line 5. Folded: line 3.]\nWhy?",
            ),
            (
                "> [!note]- Outer\n> > [!tip]- Inner\n> > Hidden.\n\nBelow.\n",
                "[On screen: line 1, line 5. Folded: lines 2 to 3.]\nWhy?",
            ),
        ];
        for (note, expected) in cases {
            vault.set_text(note);
            vault.select((4, 0), (4, 0));
            let (mut context, _) = TalkContext::open(vault.gather().await, None);
            assert_eq!(vault.ask(&mut context), expected, "{note}");
        }
    }

    #[gpui::test]
    async fn opening_and_folding_a_box_changes_the_next_question(cx: &mut TestAppContext) {
        let note = "> [!note]- Hint\n> The answer.\n\nBelow.\n";
        let mut vault = Vault::open(cx, &[("Beam.md", note.as_bytes())], "Beam.md").await;
        vault.select((3, 0), (3, 0));
        let (mut context, _) = TalkContext::open(vault.gather().await, None);
        assert_eq!(
            vault.ask(&mut context),
            "[On screen: line 1, line 4. Folded: line 2.]\nWhy?"
        );
        context.arrived();
        vault.click("mdlp-callout-title-Hint");
        assert_eq!(vault.ask(&mut context), "[On screen: lines 1 to 4.]\nWhy?");
        context.arrived();
        vault.click("mdlp-callout-title-Hint");
        assert_eq!(
            vault.ask(&mut context),
            "[On screen: line 1, line 4. Folded: line 2.]\nWhy?"
        );
    }

    #[gpui::test]
    async fn a_box_shown_as_source_by_the_caret_is_not_folded(cx: &mut TestAppContext) {
        let note = "> [!note]- Hint\n> The answer.\n\nBelow.";
        let mut vault = Vault::open(cx, &[("Beam.md", note.as_bytes())], "Beam.md").await;
        vault.select((3, 0), (3, 0));
        let (mut context, _) = TalkContext::open(vault.gather().await, None);
        let cases = [
            ((0, 2), "[On screen: lines 1 to 4.]\nWhy?"),
            ((3, 0), "[On screen: line 1, line 4. Folded: line 2.]\nWhy?"),
        ];
        for (caret, expected) in cases {
            vault.select(caret, caret);
            assert_eq!(vault.ask(&mut context), expected, "{caret:?}");
        }
    }

    #[gpui::test]
    async fn source_view_and_an_undrawn_page_name_no_folded_lines(cx: &mut TestAppContext) {
        let note = "> [!note]- Hint\n> The answer.\n\nBelow.\n";
        let mut vault = Vault::open(cx, &[("Beam.md", note.as_bytes())], "Beam.md").await;
        vault.select((3, 0), (3, 0));
        let (mut context, _) = TalkContext::open(vault.gather().await, None);
        assert!(vault.ask(&mut context).contains("Folded: line 2."));
        context.arrived();
        vault.press("markdown::ToggleLivePreview");
        let source = vault.ask(&mut context);
        assert!(!source.contains("Folded"), "{source}");
        assert!(source.contains("[On screen: lines 1 to 4.]"), "{source}");

        let project = vault
            .workspace
            .read_with(vault.cx, |workspace, _| workspace.project().clone());
        let undrawn = vault.cx.update(|window, cx| {
            let buffer = project.update(cx, |project, cx| {
                project.create_local_buffer(note, None, false, cx)
            });
            cx.new(|cx| Editor::for_buffer(buffer, Some(project), window, cx))
        });
        let view = vault
            .cx
            .update(|_, cx| undrawn.update(cx, |note, cx| note_view(note, None, cx)));
        let (mut context, _) = TalkContext::open(
            NoteSource {
                title: "Beam".into(),
                text: note.into(),
                ..NoteSource::default()
            },
            None,
        );
        let sent = asked(&mut context, &view);
        assert!(!sent.contains("Folded"), "{sent}");
    }
}
