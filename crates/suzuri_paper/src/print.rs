//! From the note to the sheet: a PDF in a folder of Suzuri's own, open beside the note.

use std::path::{Path, PathBuf};

use anyhow::Context as _;
use editor::Editor;
use gpui::{App, AppContext as _, Context, Entity, Global, TaskExt as _, Window};
use markdown_export::{Page, PageText, not_fetched, offer, page_needs, typeset_page};
use markdown_live_preview::{LineMark, reading::is_reading};
use typeset_preview::Downloader;
use util::ResultExt as _;
use workspace::{Toast, Workspace, notifications::NotificationId};

use crate::{
    blank::{Answer, Sheet, answers_in, sheet},
    cover, page,
    steps::Exercise,
    storage::SheetsDb,
};

/// Where sheets are written, in place of Suzuri's folder.
pub struct SheetsFolder(pub PathBuf);

impl Global for SheetsFolder {}

pub(crate) use markdown_live_preview::SheetToast;

/// What of a note is to be printed.
struct Wanted {
    note: Entity<Editor>,
    path: PathBuf,
    text: String,
    exercise: Exercise,
    is_covered: Vec<bool>,
}

pub(crate) fn print(
    workspace: &mut Workspace,
    note: Entity<Editor>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(path) = cover::path(note.read(cx), cx).map(PathBuf::from) else {
        say(
            workspace,
            "Save the note first. A sheet is made of a file.",
            cx,
        );
        return;
    };
    let (exercise, is_covered) = note.update(cx, |note, cx| cover::exercise(note, window, cx));
    if exercise.steps.is_empty() {
        say(
            workspace,
            "There is no step and no answer here that a sheet could leave empty.",
            cx,
        );
        return;
    }
    let wanted = Wanted {
        text: note.read(cx).text(cx),
        note,
        path,
        exercise,
        is_covered,
    };
    // Offered rather than started: nobody expects a download of the word "print".
    if let Some(what) = page_needs() {
        let workspace_handle = cx.weak_entity();
        let wanted = std::rc::Rc::new(std::cell::Cell::new(Some(wanted)));
        let message = offer("Making a sheet", what);
        workspace.show_toast(
            Toast::new(NotificationId::unique::<SheetToast>(), message).on_click(
                "Install",
                move |window, cx| {
                    if let Some(wanted) = wanted.take() {
                        workspace_handle
                            .update(cx, |workspace, cx| {
                                say(
                                    workspace,
                                    "Installing. This runs once and may take a minute…",
                                    cx,
                                );
                                make(wanted, window, cx);
                            })
                            .log_err();
                    }
                },
            ),
            cx,
        );
        return;
    }
    say(workspace, "Making the sheet…", cx);
    make(wanted, window, cx);
}

fn make(wanted: Wanted, window: &mut Window, cx: &mut Context<Workspace>) {
    let output = output(&wanted.path, cx);
    let database = SheetsDb::try_global(cx);
    let http = Downloader::new(cx);
    let task = cx.spawn_in(window, async move |workspace, cx| {
        let Wanted {
            note,
            path,
            text,
            exercise,
            mut is_covered,
        } = wanted;
        let printed = text.clone();
        let second_file = suzuri_note_text::study_list_beside(&path);
        let key = path.to_str().map(str::to_string);
        let (sheet, exercise, is_covered) = cx
            .background_spawn(async move {
                let kept = database
                    .zip(key)
                    .and_then(|(database, path)| database.asked_again(path).log_err())
                    .unwrap_or_default();
                cover_kept(&text, &exercise, &mut is_covered, &kept);
                if !is_covered.contains(&true) {
                    is_covered.fill(true);
                }
                let (answers, is_read) = read_answers(&second_file);
                let mut sheet = sheet(&text, &exercise, &is_covered, &answers);
                sheet.may_show_a_result |= !is_read;
                (sheet, exercise, is_covered)
            })
            .await;
        let Sheet {
            markdown,
            may_show_a_result,
        } = sheet;
        let directory = path.parent().map(Path::to_path_buf).unwrap_or_default();
        let mut text = workspace.update(cx, |workspace, cx| {
            PageText::new(&markdown, &directory, workspace.project(), cx)
        })?;
        let title = path
            .file_stem()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let opening = page::page(&title, exercise.note_title.as_deref());
        let written = output.clone();
        cx.background_spawn(async move {
            let (markdown, files) = page::typeset(&text.markdown);
            text.markdown = markdown;
            let page = Page {
                text,
                opening,
                files,
                directory,
                output: written,
            };
            typeset_page(page, http).await
        })
        .await?;
        workspace.update_in(cx, |workspace, window, cx| {
            // Who has written on or gone back to writing has other plans for the page by now.
            let is_as_printed = {
                let note = note.read(cx);
                is_reading(note) && !suzuri_clock::is_under_way(note) && note.text(cx) == printed
            };
            if is_as_printed {
                cover::close_what_reads_all(&note, window, cx);
                note.update(cx, |note, cx| {
                    cover::lay(note, &exercise, &is_covered, true, window, cx);
                });
            }
            open(workspace, &output, window, cx);
            announce(workspace, output, may_show_a_result, cx);
        })
    });
    cx.spawn(async move |workspace, cx| {
        if let Err(error) = task.await {
            log::warn!("making a sheet failed: {error:#}");
            let message = match page_needs() {
                Some(programs) => not_fetched(programs),
                None => format!("There is no sheet. {error:#}"),
            };
            workspace.update(cx, |workspace, cx| say(workspace, &message, cx))?;
        }
        anyhow::Ok(())
    })
    .detach_and_log_err(cx);
}

/// Covers the steps that went wrong on an earlier sheet.
pub(crate) fn cover_kept(
    text: &str,
    exercise: &Exercise,
    is_covered: &mut [bool],
    kept: &[LineMark],
) {
    let rows: Vec<u32> = kept.iter().filter_map(|mark| mark.find(text)).collect();
    for (step, is_covered) in exercise.steps.iter().zip(is_covered) {
        let above = text.get(..step.named_at).unwrap_or_default();
        *is_covered |= rows.contains(&(above.matches('\n').count() as u32));
    }
}

/// The answers of the second file, and whether all of it could be read. A note without one has none.
fn read_answers(second_file: &Path) -> (Vec<Answer>, bool) {
    match std::fs::read_to_string(second_file) {
        Ok(file) => answers_in(&file)
            .with_context(|| format!("reading {}", second_file.display()))
            .log_err()
            .unwrap_or_default(),
        Err(error) => (Vec::new(), error.kind() == std::io::ErrorKind::NotFound),
    }
}

/// One sheet for each note, which the next one takes the place of. Not beside the note, where it
/// would be one more file to tidy up.
fn output(note: &Path, cx: &App) -> PathBuf {
    use std::hash::{Hash as _, Hasher as _};
    let folder = cx.try_global::<SheetsFolder>().map_or_else(
        || paths::data_dir().join("sheets"),
        |folder| folder.0.clone(),
    );
    let mut hasher = std::hash::DefaultHasher::new();
    note.hash(&mut hasher);
    let name = note.file_stem().unwrap_or_default().to_string_lossy();
    folder
        .join(format!("{:016x}", hasher.finish()))
        .join(format!("{name} (sheet).pdf"))
}

fn open(workspace: &mut Workspace, sheet: &Path, window: &mut Window, cx: &mut Context<Workspace>) {
    let is_open = workspace.items(cx).any(|item| {
        item.project_path(cx)
            .and_then(|path| workspace.project().read(cx).absolute_path(&path, cx))
            .is_some_and(|path| path == sheet)
    });
    // The viewer sees for itself that the file has changed.
    if is_open {
        return;
    }
    let note_pane = workspace.active_pane().clone();
    let found = Workspace::project_path_for_path(workspace.project().clone(), sheet, false, cx);
    cx.spawn_in(window, async move |workspace, cx| {
        // Held until the viewer has it: a file outside of the note's folder is let go otherwise.
        let (_worktree, path) = found.await?;
        workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.split_path(path, window, cx)
            })?
            .await?;
        // The keys stay with the note, where the steps are uncovered.
        note_pane.update_in(cx, |pane, window, cx| {
            window.focus(&gpui::Focusable::focus_handle(pane, cx), cx);
        })
    })
    .detach_and_log_err(cx);
}

fn announce(
    workspace: &mut Workspace,
    sheet: PathBuf,
    may_show_a_result: bool,
    cx: &mut Context<Workspace>,
) {
    let message = if may_show_a_result {
        "The sheet is there, but it may show a result: the second file of the note names words \
         that are not where they were. Look at it first."
    } else {
        "The sheet is there."
    };
    workspace.show_toast(
        Toast::new(NotificationId::unique::<SheetToast>(), message)
            // Suzuri has no way to a printer of its own.
            .on_click("Open it where it can be printed", move |_, cx| {
                cx.open_with_system(&sheet)
            }),
        cx,
    );
}

fn say(workspace: &mut Workspace, message: &str, cx: &mut Context<Workspace>) {
    workspace.show_toast(
        Toast::new(NotificationId::unique::<SheetToast>(), message.to_string()),
        cx,
    );
}
