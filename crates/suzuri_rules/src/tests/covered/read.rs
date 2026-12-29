//! How each place is reached and all that it shows. A thing that is not there to be read says so,
//! so that a cell cannot be green because nothing opened.

use std::{collections::BTreeSet, path::Path, sync::Arc, time::SystemTime};

use editor::{Editor, MultiBufferOffset};
use gpui::{
    Action, AppContext as _, Bounds, Entity, KeyDownEvent, Keystroke, Modifiers, MouseButton,
    Pixels, Point, SharedString, TestAppContext, point, px,
};
use markdown_live_preview::{
    LayerOwner, formulas_on_page, has_page_layer, lay_sheet, reading::ToggleReadingMode,
};
use multi_buffer::ToPoint as _;
use outline_panel::OutlinePanel;
use project::{FakeFs, Fs as _};
use util::rel_path::rel_path;
use workspace::{ItemHandle, SplitRight};

use super::{ALL, Cover, HOST, NOTE, Place, SHUT};
use crate::tests::desk::Desk;

fn painted(desk: &mut Desk) -> Vec<(Bounds<Pixels>, SharedString, bool)> {
    desk.frame();
    desk.cx.update(|window, _| window.painted_text())
}

async fn rename(fs: &FakeFs, folder: &str, desk: &mut Desk) {
    let from = Path::new(folder).join("note.md");
    let to = Path::new(folder).join("new.md");
    let renamed = fs.rename(&from, &to, Default::default()).await;
    renamed.expect("renamed");
    desk.pause(1200);
}

/// Opens the version of the note that a change from elsewhere takes away.
async fn open_older(fs: &FakeFs, folder: &str, desk: &mut Desk) -> Option<Entity<Editor>> {
    fs.set_next_mtime(SystemTime::now());
    let path = Path::new(folder).join("note.md");
    let changed = NOTE.replace("Find the stress", "Find it");
    fs.write(&path, changed.as_bytes()).await.expect("written");
    desk.pause(3000);
    act(suzuri_disk_changes::OpenLast, desk);
    desk.pause(1200);
    others(desk).pop()
}

/// Stands for the helper that suggests links. It reads the files itself, whatever is covered.
fn start_helper(folder: &str, desk: &Desk) -> impl Sized + use<> {
    let project = |workspace: &workspace::Workspace, _: &gpui::App| workspace.project().clone();
    let project = desk.workspace.read_with(&desk.cx, project);
    let languages = project.read_with(&desk.cx, |project, _| project.languages().clone());
    let capabilities = lsp::ServerCapabilities {
        completion_provider: Some(Default::default()),
        hover_provider: Some(lsp::HoverProviderCapability::Simple(true)),
        workspace_symbol_provider: Some(lsp::OneOf::Left(true)),
        ..Default::default()
    };
    let note = lsp::Uri::from_file_path(Path::new(folder).join("note.md")).expect("its place");
    let initializer = move |server: &mut lsp::FakeLanguageServer| {
        server.set_request_handler::<lsp::request::Completion, _, _>(|_, _| async {
            use lsp::CompletionItemKind as Kind;
            // It shows the text of the first one beside the list.
            let items = [
                ("0 The walnut", Kind::FILE),
                ("1 The almond", Kind::REFERENCE),
                ("2 The quince", Kind::REFERENCE),
            ];
            let items = items.map(|(label, kind)| lsp::CompletionItem {
                label: label.into(),
                kind: Some(kind),
                insert_text: Some(label.into()),
                documentation: Some(lsp::Documentation::String("Here is the quasar.".into())),
                ..Default::default()
            });
            Ok(Some(lsp::CompletionResponse::Array(items.into())))
        });
        let note = note.clone();
        server.set_request_handler::<lsp::WorkspaceSymbolRequest, _, _>(move |_, _| {
            use lsp::SymbolKind as Kind;
            let symbols = [
                ("The walnut", Kind::FILE),
                ("The almond", Kind::KEY),
                ("The quince", Kind::KEY),
            ];
            #[allow(deprecated)]
            let symbols = symbols.map(|(name, kind)| lsp::SymbolInformation {
                name: name.into(),
                kind,
                tags: None,
                deprecated: None,
                container_name: None,
                location: lsp::Location::new(note.clone(), Default::default()),
            });
            async move { Ok(Some(lsp::WorkspaceSymbolResponse::Flat(symbols.into()))) }
        });
        server.set_request_handler::<lsp::request::HoverRequest, _, _>(|_, _| async {
            let words = lsp::MarkedString::String("Here is the quasar.".into());
            let contents = lsp::HoverContents::Scalar(words);
            Ok(Some(lsp::Hover {
                contents,
                range: None,
            }))
        });
    };
    let adapter = language::FakeLspAdapter {
        capabilities,
        initializer: Some(Box::new(initializer)),
        ..Default::default()
    };
    // It ends with what is returned.
    languages.register_fake_lsp("Markdown", adapter)
}

/// The words of the lines that can be seen where `is_there` says.
fn painted_where(desk: &mut Desk, is_there: impl Fn(Bounds<Pixels>) -> bool) -> String {
    let lines = painted(desk).into_iter();
    let lines = lines.filter(|line| !line.2 && is_there(line.0));
    lines.map(|line| format!("{}\n", line.1)).collect()
}

/// The lines that can be seen now and could not be seen `before`, wherever it was.
fn appeared(before: &str, desk: &mut Desk) -> String {
    let now = painted_where(desk, |_| true);
    let new = now
        .lines()
        .filter(|line| !before.lines().any(|old| old == *line));
    new.map(|line| format!("{line}\n")).collect()
}

/// The lines of a list that opened over the page, also those that the page has too.
fn listed(before: &str, desk: &mut Desk) -> String {
    let now = painted_where(desk, |_| true);
    let count = |text: &str, line: &str| text.lines().filter(|it| *it == line).count();
    let new = now.lines();
    let new = new.filter(|line| count(&now, line) > count(before, line));
    once_each(&new.map(|line| format!("{line}\n")).collect::<String>())
}

/// Where what is marked with one of `marks` stands, if anything is.
fn marked(marks: &[&'static str], desk: &mut Desk) -> Vec<Bounds<Pixels>> {
    desk.frame();
    let areas = marks.iter().filter_map(|mark| desk.cx.debug_bounds(mark));
    areas.collect()
}

fn touching(areas: &[Bounds<Pixels>]) -> impl Fn(Bounds<Pixels>) -> bool {
    |line| areas.iter().any(|area| area.intersects(&line))
}

#[rustfmt::skip]
const ROWS_OF_THE_LINE: &[&str] = &[
    "the-line-row-0", "the-line-row-1", "the-line-row-2", "the-line-row-3",
    "the-line-row-4", "the-line-row-5", "the-line-row-6", "the-line-row-7",
];

/// The answers that the line shows. The offer of a new note says what was typed.
fn line_rows(desk: &mut Desk) -> String {
    let rows = marked(ROWS_OF_THE_LINE, desk);
    let rows = painted_where(desk, touching(&rows));
    let answers = rows.lines().filter(|row| !row.contains('“'));
    answers.map(|row| format!("{row}\n")).collect()
}

fn has_modal(desk: &mut Desk) -> bool {
    desk.workspace.update_in(&mut desk.cx, |it, window, cx| {
        it.has_active_modal(window, cx)
    })
}

/// Where the page of `editor` is drawn; nowhere if it is not.
fn page(editor: &Entity<Editor>, desk: &mut Desk) -> Bounds<Pixels> {
    desk.frame();
    let area = editor.read_with(&desk.cx, |editor, _| editor.last_bounds().copied());
    area.unwrap_or_default()
}

fn page_of(editor: &Entity<Editor>, desk: &mut Desk) -> String {
    let area = page(editor, desk);
    painted_where(desk, touching(&[area]))
}

/// The line of the page that has `word`.
fn line_with(word: &str, editor: &Entity<Editor>, desk: &mut Desk) -> Bounds<Pixels> {
    let area = page(editor, desk);
    let mut lines = painted(desk).into_iter();
    let found = lines.find(|line| !line.2 && line.1.contains(word) && area.intersects(&line.0));
    found.expect("the line").0
}

fn empty_clipboard(desk: &mut Desk) {
    desk.cx
        .update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("".into())));
}

fn act(action: impl Action, desk: &mut Desk) {
    desk.cx.dispatch_action(action);
    desk.pause(300);
}

fn keys(keys: &str, desk: &mut Desk) {
    desk.cx.simulate_keystrokes(keys);
    desk.pause(300);
}

fn text(words: &str, desk: &mut Desk) {
    desk.cx.simulate_input(words);
    desk.pause(600);
}

/// The other editors of the window, oldest first.
fn others(desk: &mut Desk) -> Vec<Entity<Editor>> {
    let own = desk.editor.entity_id();
    desk.workspace.read_with(&desk.cx, |workspace, cx| {
        let editors = workspace.items_of_type::<Editor>(cx);
        editors.filter(|editor| editor.entity_id() != own).collect()
    })
}

/// What the search in all notes says of a note that it does not give out.
fn left_out(is_due: bool, desk: &mut Desk) -> &'static str {
    let shown = painted_where(desk, |_| true);
    let is_told = shown.contains("1 partly covered note is left out.");
    ["", "KEEPS QUIET"][usize::from(is_told != is_due)]
}

/// Opens `name` in a column beside the note.
async fn beside(name: &str, desk: &mut Desk) -> Entity<Editor> {
    let item = open_beside(name, desk).await;
    item.downcast::<Editor>().expect("an editor")
}

async fn open_beside(name: &str, desk: &mut Desk) -> Box<dyn ItemHandle> {
    let workspace = desk.workspace.clone();
    let open = workspace.update_in(&mut desk.cx, |workspace, window, cx| {
        let tree = workspace.project().read(cx).worktrees(cx).next();
        let tree = tree.expect("the folder").read(cx).id();
        workspace.split_path((tree, rel_path(name)), window, cx)
    });
    let item = open.await.expect("it opens");
    desk.pause(1200);
    item
}

fn covers(cover: Cover, place: Place, desk: &mut Desk) {
    match cover {
        Cover::None => {}
        Cover::Sheet => desk.editor.update_in(&mut desk.cx, |editor, window, cx| {
            // A look goes from one row of a formula to the next, so its sheet lies inside one.
            let below = match place {
                Place::Look | Place::LookLaid => "u c &=",
                // The last row that shows.
                Place::CopyLatex => "u + a &=",
                _ => "## Solution",
            };
            let text = editor.buffer().read(cx).snapshot(cx);
            let at = text.text().find(below).expect("the words");
            let at = text.anchor_before(MultiBufferOffset(at));
            lay_sheet(editor, at, window, cx);
        }),
        Cover::Exam => {
            act(suzuri_clock::AnExam, desk);
            keys("enter", desk);
        }
        Cover::Paper => act(suzuri_paper::CoverThisStep, desk),
        Cover::GoodNight => {
            act(suzuri_evening::GoodNight, desk);
            keys("enter", desk);
        }
    }
    if cover != Cover::None {
        // Reduced motion is on, so a cover settles in a few frames.
        desk.pause(600);
    }
}

/// Where a row of the formula is drawn.
fn row_at(number: usize, desk: &mut Desk) -> Point<Pixels> {
    let editor = desk.editor.clone();
    desk.cx.update(|_, cx| {
        let formulas = formulas_on_page(&editor, cx);
        let formula = formulas.first().expect("the formula");
        let em = formula.picture.size.width / formula.width_em;
        let row = &formula.rows[number];
        let middle = (row.top_em + row.bottom_em) / 2.;
        point(
            formula.picture.center().x,
            formula.picture.top() + em * middle,
        )
    })
}

/// Points at a row and holds Space, until the look at it is open.
fn look_at(number: usize, desk: &mut Desk) {
    let at = row_at(number, desk);
    desk.cx.simulate_mouse_move(at, None, Modifiers::none());
    desk.pause(300);
    desk.cx.simulate_event(KeyDownEvent {
        keystroke: Keystroke::parse("space").expect("a key"),
        is_held: false,
        prefer_character_input: false,
    });
    desk.pause(600);
}

fn clipboard(desk: &mut Desk) -> String {
    desk.cx
        .update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
        .unwrap_or_default()
}

/// Lays the cover over the note in `folder` and gives all that the place shows.
pub(super) async fn read(
    cover: Cover,
    place: Place,
    fs: Arc<FakeFs>,
    folder: String,
    cx: &mut TestAppContext,
) -> String {
    let mut desk = Desk::undrawn(fs.clone(), &folder, "note.md", cx).await;
    // The app puts these in each pane.
    desk.workspace
        .update_in(&mut desk.cx, |workspace, window, cx| {
            let find = cx.new(|cx| search::BufferSearchBar::new(None, window, cx));
            let everywhere = cx.new(|_| search::project_search::ProjectSearchBar::new());
            let toolbar = workspace.active_pane().read(cx).toolbar().clone();
            toolbar.update(cx, |toolbar, cx| {
                if place == Place::PathLaid {
                    toolbar.add_item(cx.new(|_| breadcrumbs::Breadcrumbs::new()), window, cx);
                }
                toolbar.add_item(find, window, cx);
                toolbar.add_item(everywhere, window, cx);
            });
        });
    desk.cx.update(|window, _| window.activate_window());
    desk.pause(600);
    // Cutting and a table's own menu and handles are for a page that is written on. The covers of
    // an exam and of paper are read, but a row can be selected before they come. The path stands
    // only over a page that is written on.
    let is_written = match place {
        Place::Cut | Place::CellCopy | Place::Replaced | Place::SelectedAll => {
            matches!(cover, Cover::None | Cover::Sheet)
        }
        _ => matches!(
            place,
            Place::RowLaid | Place::PathLaid | Place::OwnWordsLaid
        ),
    };
    if !is_written {
        act(ToggleReadingMode, &mut desk);
    }
    // A second column that has to be there before the cover is laid.
    let other = match place {
        Place::ColumnBefore => {
            act(SplitRight::default(), &mut desk);
            others(&mut desk).pop()
        }
        Place::Linked => Some(beside("link.md", &mut desk).await),
        _ => None,
    };
    if other.is_some() {
        // The keys go back to the first column, where the cover is laid.
        act(workspace::ActivatePreviousPane, &mut desk);
    }
    let is_laid_later = matches!(
        place,
        Place::LineLaid
            | Place::LookLaid
            | Place::MenuLaid
            | Place::RowLaid
            | Place::FoundLaid
            | Place::OutlineLaid
            | Place::PathLaid
            | Place::ReplacedLaid
            | Place::OlderLaid
            | Place::FinderLaid
            | Place::OwnWordsLaid
    );
    // An exam and paper reach this window from one opened before. A sheet lies on its own view.
    let is_from_afar = is_laid_later && matches!(cover, Cover::Exam | Cover::Paper);
    let mut window = match place {
        _ if is_from_afar || place == Place::WindowBefore => {
            Some(Desk::reopen(fs.clone(), &folder, "note.md", cx).await)
        }
        _ => None,
    };
    if is_from_afar && let Some(window) = &mut window {
        act(ToggleReadingMode, window);
    }
    desk.cx.update(|window, _| window.activate_window());
    desk.pause(600);
    if !is_laid_later {
        covers(cover, place, &mut desk);
    }
    let lay_now = |desk: &mut Desk, window: &mut Option<Desk>| match window {
        Some(window) => covers(cover, place, window),
        None => covers(cover, place, desk),
    };
    let note = desk.editor.clone();
    let shown = match place {
        Place::Page | Place::Renamed => {
            if place == Place::Renamed {
                rename(&fs, &folder, &mut desk).await;
            }
            page_of(&note, &mut desk)
        }
        Place::Copied | Place::Cut => {
            empty_clipboard(&mut desk);
            let cut_or_copy = ["ctrl-c", "ctrl-x"][usize::from(place == Place::Cut)];
            keys("ctrl-a", &mut desk);
            keys(cut_or_copy, &mut desk);
            let mut taken = clipboard(&mut desk);
            // What was not given out has to be in the note still.
            let left = note.read_with(&desk.cx, |editor, cx| editor.text(cx));
            if ALL
                .iter()
                .any(|word| !left.contains(word) && !taken.contains(word))
            {
                taken.push_str(" LOST");
            }
            taken
        }
        Place::Found
        | Place::FoundEverywhere
        | Place::FoundThroughLink
        | Place::FoundAgain
        | Place::FoundInOlder
        | Place::Finder
        | Place::FinderLaid => {
            if place == Place::FoundInOlder {
                let older = open_older(&fs, &folder, &mut desk).await;
                assert!(older.is_some(), "an older version");
                act(workspace::ActivatePreviousPane, &mut desk);
            }
            let (open, asked) = match place {
                Place::Found => ("ctrl-f", "quasar"),
                Place::Finder | Place::FinderLaid => ("ctrl-alt-f", "the"),
                _ => ("ctrl-shift-f", "the"),
            };
            if place == Place::FoundAgain {
                for _ in 0..3 {
                    keys("escape", &mut desk);
                }
            }
            keys(open, &mut desk);
            let before = painted_where(&mut desk, |_| true);
            text(asked, &mut desk);
            // In the pop-up it would open the first one.
            if !matches!(place, Place::Finder | Place::FinderLaid) {
                keys("enter", &mut desk);
            }
            desk.pause(1200);
            if place == Place::FoundInOlder {
                act(search::project_search::ToggleFilters, &mut desk);
                let only_open = marked(&["ICON-FolderSearch"], &mut desk);
                let only_open = only_open.first().expect("the button").center();
                desk.cx.simulate_click(only_open, Default::default());
                desk.pause(1200);
            }
            if place == Place::FinderLaid {
                lay_now(&mut desk, &mut window);
            }
            // That a covered word is there is not to be told either.
            let told = match place {
                Place::Finder | Place::FinderLaid | Place::FoundInOlder => {
                    listed(&before, &mut desk)
                }
                _ => appeared(&before, &mut desk),
            };
            if place != Place::Found {
                let is_covered = !matches!(cover, Cover::None) && place != Place::FoundAgain;
                told + left_out(is_covered, &mut desk)
            } else {
                // What was typed is no answer.
                let page = page_of(&note, &mut desk);
                let page = page.lines().filter(|line| *line != asked);
                let mut page: String = page.map(|line| format!("{line}\n")).collect();
                // "0/0" alone would say that a covered word is not in the note.
                let says_so = painted_where(&mut desk, |_| true);
                let says_so = says_so.contains("Only what shows is searched.");
                if says_so != (cover != Cover::None) {
                    page.push_str("KEEPS QUIET");
                }
                if !told.contains(asked) {
                    page.push_str(SHUT);
                } else if cover != Cover::None && told.contains("1/") {
                    page.push_str(asked);
                }
                page
            }
        }
        Place::FoundLaid => {
            keys("ctrl-f", &mut desk);
            text("quasar", &mut desk);
            let is_found = |desk: &mut Desk| painted_where(desk, |_| true).contains("1/1");
            if is_found(&mut desk) {
                lay_now(&mut desk, &mut window);
                ["", "quasar"][usize::from(is_found(&mut desk))].into()
            } else {
                SHUT.into()
            }
        }
        Place::FoundNext => {
            keys("ctrl-f", &mut desk);
            text("the", &mut desk);
            let matches = NOTE.to_lowercase().matches("the").count();
            let mut lines = Vec::new();
            // Enter can stick at a cover only after it has gone through what shows.
            for press in 0..2 * matches {
                keys("enter", &mut desk);
                let row = note.read_with(&desk.cx, |editor, cx| {
                    let text = editor.buffer().read(cx).snapshot(cx);
                    editor.selections.newest_anchor().start.to_point(&text).row
                });
                let line = NOTE.lines().nth(row as usize).unwrap_or_default();
                if press >= matches && !lines.contains(&line) {
                    lines.push(line);
                }
            }
            lines.join("\n")
        }
        Place::PathLaid => {
            note.update_in(&mut desk.cx, |editor, window, cx| {
                let at = MultiBufferOffset(NOTE.find("s = c L").expect("the last formula"));
                let effects = editor::SelectionEffects::default();
                editor.change_selections(effects, window, cx, |it| it.select_ranges([at..at]));
            });
            desk.pause(600);
            let over_the_page = |desk: &mut Desk| {
                let page = page(&note, desk);
                painted_where(desk, |line| line.bottom() <= page.top())
            };
            if over_the_page(&mut desk).contains("quince") {
                lay_now(&mut desk, &mut window);
                over_the_page(&mut desk)
            } else {
                SHUT.into()
            }
        }
        Place::SelectedAll => {
            note.update_in(&mut desk.cx, |editor, window, cx| {
                let at = NOTE.find("the walnut").expect("the word");
                let word = MultiBufferOffset(at)..MultiBufferOffset(at + "the".len());
                let effects = editor::SelectionEffects::default();
                editor.change_selections(effects, window, cx, |it| it.select_ranges([word]));
            });
            act(editor::actions::SelectAllMatches, &mut desk);
            note.read_with(&desk.cx, |editor, cx| {
                let text = editor.buffer().read(cx).snapshot(cx);
                let words = editor.selections.disjoint_anchors_arc();
                let rows = words.iter().map(|it| it.start.to_point(&text).row as usize);
                let lines = rows.filter_map(|row| NOTE.lines().nth(row));
                once_each(&lines.map(|line| format!("{line}\n")).collect::<String>())
            })
        }
        Place::ReplacedEverywhere | Place::ReplacedLaid => {
            keys("ctrl-shift-h", &mut desk);
            text("the", &mut desk);
            keys("tab", &mut desk);
            text("one", &mut desk);
            desk.pause(1200);
            if place == Place::ReplacedLaid {
                lay_now(&mut desk, &mut window);
                desk.cx.update(|window, _| window.activate_window());
                desk.pause(600);
            }
            let covered = |desk: &Desk| {
                let editor = &desk.editor;
                editor.read_with(&desk.cx, markdown_live_preview::covered_in_view)
            };
            let before = covered(&desk);
            act(search::ReplaceAll, &mut desk);
            desk.pause(1200);
            let is_told = left_out(cover != Cover::None, &mut desk);
            // The text itself, which is what the page shows once the cover is lifted.
            let texts = desk.workspace.read_with(&desk.cx, |workspace, cx| {
                let texts = workspace.project().read(cx).opened_buffers(cx);
                let texts = texts.into_iter().map(|text| text.read(cx).text());
                texts.collect::<Vec<_>>()
            });
            let changed = |was: &str| -> String {
                let same = |now: &&String| now.lines().next() == was.lines().next();
                let now = texts.iter().find(same).map_or("", |now| now);
                let lines = was.lines().zip(now.lines());
                let lines = lines.filter(|(was, now)| was != now);
                lines.map(|(was, _)| format!("{was}\n")).collect()
            };
            // The first line of the other note has the word.
            let host = texts.iter().any(|now| now.starts_with("one papaya"));
            // The cover is still there when the reader comes back to the note.
            desk.workspace
                .update_in(&mut desk.cx, |workspace, window, cx| {
                    workspace.activate_item(&note, true, true, window, cx)
                });
            desk.pause(1200);
            let is_as_before = covered(&desk) == before;
            let is_lost = if is_as_before { "" } else { " LOST" };
            changed(NOTE) + if host { HOST } else { "" } + is_told + is_lost
        }
        Place::Replaced => {
            keys("ctrl-h", &mut desk);
            text("the", &mut desk);
            keys("tab", &mut desk);
            text("one", &mut desk);
            act(search::ReplaceAll, &mut desk);
            let now = note.read_with(&desk.cx, |editor, cx| editor.text(cx));
            let changed = NOTE.lines().zip(now.lines()).filter(|(was, is)| was != is);
            changed.map(|(was, _)| format!("{was}\n")).collect()
        }
        Place::Line | Place::Contents | Place::LineLaid => {
            let asked: &[&str] = match place {
                Place::Line => &["walnut", "quasar"],
                Place::LineLaid => &["quasar"],
                _ => &["contents"],
            };
            let mut shown = String::new();
            for words in asked {
                keys("ctrl-p", &mut desk);
                text(words, &mut desk);
                if !has_modal(&mut desk) {
                    shown += SHUT;
                }
                if place == Place::LineLaid {
                    lay_now(&mut desk, &mut window);
                }
                shown += &line_rows(&mut desk);
                // A second Escape on the page would lift the cover.
                for _ in 0..3 {
                    if has_modal(&mut desk) {
                        keys("escape", &mut desk);
                    }
                }
            }
            once_each(&shown)
        }
        Place::Stand => {
            keys("f9", &mut desk);
            desk.pause(1200);
            let stand = marked(&["stand"], &mut desk);
            if stand.is_empty() {
                SHUT.into()
            } else {
                painted_where(&mut desk, touching(&stand))
            }
        }
        Place::Card => {
            let at = row_at(2, &mut desk);
            desk.cx.simulate_click(at, Modifiers::none());
            desk.pause(600);
            let mut shown = String::new();
            let mut is_open = false;
            keys("?", &mut desk);
            desk.pause(300);
            // From each sign of the row to the next.
            for _ in 0..7 {
                let card = marked(&["asked", "asked-kept"], &mut desk);
                is_open |= !card.is_empty();
                shown += &painted_where(&mut desk, touching(&card));
                keys("tab", &mut desk);
                desk.pause(300);
            }
            if is_open {
                once_each(&shown)
            } else {
                SHUT.into()
            }
        }
        Place::Look | Place::LookLaid => {
            let before = painted_where(&mut desk, |_| true);
            look_at(1, &mut desk);
            let is_open = note.read_with(&desk.cx, |editor, _| {
                has_page_layer(editor, LayerOwner::Study)
            });
            let mut shown = appeared(&before, &mut desk);
            // The names come at the first Tab.
            for _ in 0..if place == Place::Look { 3 } else { 1 } {
                keys("tab", &mut desk);
                desk.pause(600);
                shown += &appeared(&before, &mut desk);
            }
            if !is_open {
                SHUT.into()
            } else if place == Place::LookLaid {
                lay_now(&mut desk, &mut window);
                appeared(&before, &mut desk)
            } else {
                once_each(&shown)
            }
        }
        Place::MenuAfter | Place::MenuLaid | Place::CopyLatex | Place::CellCopy => {
            empty_clipboard(&mut desk);
            let (at, entry) = match place {
                Place::CopyLatex => (Some(row_at(0, &mut desk)), "MENU_ITEM-Copy LaTeX"),
                Place::CellCopy => {
                    let cell = marked(&["mdlp-cell-0-0"], &mut desk).pop();
                    (cell.map(|cell| cell.center()), "MENU_ITEM-Copy")
                }
                _ => {
                    keys("ctrl-a", &mut desk);
                    let line = line_with("walnut", &note, &mut desk);
                    (Some(line.center()), "MENU_ITEM-Copy")
                }
            };
            let is_open = at.is_some_and(|at| {
                let button = MouseButton::Right;
                desk.cx.simulate_mouse_down(at, button, Modifiers::none());
                desk.cx.simulate_mouse_up(at, button, Modifiers::none());
                desk.pause(600);
                !marked(&[entry], &mut desk).is_empty()
            });
            if !is_open {
                SHUT.into()
            } else {
                if place == Place::MenuLaid {
                    lay_now(&mut desk, &mut window);
                }
                desk.cx.update(|window, _| window.activate_window());
                desk.pause(600);
                // A menu that the cover took away gives nothing.
                if let Some(line) = marked(&[entry], &mut desk).pop() {
                    desk.cx.simulate_click(line.center(), Modifiers::none());
                    desk.pause(600);
                }
                let taken = clipboard(&mut desk);
                if place == Place::CopyLatex {
                    // The first row and the third stand for a word above the sheet and one under.
                    let taken = taken.replace("u + a", "walnut");
                    taken.replace("(b - a) c", "quasar")
                } else {
                    taken
                }
            }
        }
        Place::RowLaid => {
            empty_clipboard(&mut desk);
            match marked(&["mdlp-row-handle-0"], &mut desk).pop() {
                Some(handle) => {
                    desk.cx.simulate_click(handle.center(), Modifiers::none());
                    desk.pause(600);
                    lay_now(&mut desk, &mut window);
                    desk.cx.update(|window, _| window.activate_window());
                    keys("ctrl-c", &mut desk);
                    clipboard(&mut desk)
                }
                None => SHUT.into(),
            }
        }
        Place::Dragged => {
            empty_clipboard(&mut desk);
            let line = line_with("walnut", &note, &mut desk);
            let area = page(&note, &mut desk);
            // From the line to the foot of the page, across the edge of the cover.
            let from = point(line.left() + px(1.), line.center().y);
            let to = point(area.right() - px(40.), area.bottom() - px(40.));
            let button = MouseButton::Left;
            desk.cx.simulate_mouse_down(from, button, Modifiers::none());
            desk.cx.simulate_mouse_move(to, button, Modifiers::none());
            desk.cx.simulate_mouse_up(to, button, Modifiers::none());
            keys("ctrl-c", &mut desk);
            let taken = clipboard(&mut desk);
            if taken.is_empty() { SHUT.into() } else { taken }
        }
        Place::OutlineWindow => {
            let before = painted_where(&mut desk, |_| true);
            keys("ctrl-shift-o", &mut desk);
            if has_modal(&mut desk) {
                listed(&before, &mut desk)
            } else {
                SHUT.into()
            }
        }
        Place::Canvas => {
            open_beside("all.canvas", &mut desk).await;
            desk.pause(1200);
            let edge = page(&note, &mut desk).right();
            let shown = painted_where(&mut desk, |line| line.left() >= edge);
            if shown.is_empty() { SHUT.into() } else { shown }
        }
        Place::Tab | Place::Preview | Place::Outline | Place::OutlineLaid => {
            if place == Place::Preview {
                act(markdown_preview::OpenPreviewToTheSide, &mut desk);
                desk.pause(1200);
            }
            if matches!(place, Place::Outline | Place::OutlineLaid) {
                let window = desk.cx.update(|window, cx| window.to_async(cx));
                let panel = OutlinePanel::load(desk.workspace.downgrade(), window).await;
                desk.workspace
                    .update_in(&mut desk.cx, |workspace, window, cx| {
                        workspace.add_panel(panel.expect("the panel"), window, cx);
                        workspace.toggle_panel_focus::<OutlinePanel>(window, cx);
                    });
                desk.pause(2000);
            }
            if place == Place::OutlineLaid {
                desk.editor.update_in(&mut desk.cx, |editor, window, cx| {
                    window.focus(&gpui::Focusable::focus_handle(editor, cx), cx)
                });
                lay_now(&mut desk, &mut window);
            }
            let area = page(&note, &mut desk);
            let is_there = |line: Bounds<Pixels>| match place {
                Place::Tab => line.bottom() <= area.top(),
                Place::Preview => line.left() >= area.right(),
                // The panel stands beside the page, under the tabs.
                _ => line.top() >= area.top() && !area.intersects(&line),
            };
            if !painted(&mut desk).iter().any(|line| is_there(line.0)) {
                SHUT.into()
            } else if place == Place::Tab {
                // The name of the file stands for the allowed word.
                painted_where(&mut desk, is_there).replace("note.md", "walnut")
            } else {
                painted_where(&mut desk, is_there)
            }
        }
        Place::Suggested | Place::Hovered => {
            let _helper = start_helper(&folder, &desk);
            let host = beside("host.md", &mut desk).await;
            host.update_in(&mut desk.cx, |host, window, cx| {
                host.move_to_end(&Default::default(), window, cx);
                host.insert("\n[[note#", window, cx);
            });
            desk.pause(1200);
            let before = painted_where(&mut desk, |_| true);
            match place {
                Place::Suggested => {
                    act(editor::actions::ShowCompletions, &mut desk);
                }
                _ => act(editor::actions::Hover, &mut desk),
            }
            desk.pause(1200);
            let is_open = host.read_with(&desk.cx, |host, _| {
                host.context_menu_visible() || host.hover_state.visible()
            });
            if is_open {
                listed(&before, &mut desk)
            } else {
                SHUT.into()
            }
        }
        Place::Symbols => {
            let _helper = start_helper(&folder, &desk);
            // It starts with the first note that is written on.
            beside("host.md", &mut desk).await;
            let before = painted_where(&mut desk, |_| true);
            act(workspace::ToggleProjectSymbols, &mut desk);
            desk.pause(1200);
            if has_modal(&mut desk) {
                listed(&before, &mut desk)
            } else {
                SHUT.into()
            }
        }
        Place::OwnWordsLaid => {
            note.update_in(&mut desk.cx, |editor, window, cx| {
                let text = editor.text(cx);
                let typed = "the mango. qu";
                let at = MultiBufferOffset(text.find(typed).expect("the words") + typed.len());
                let effects = editor::SelectionEffects::default();
                editor.change_selections(effects, window, cx, |it| it.select_ranges([at..at]));
            });
            desk.pause(600);
            lay_now(&mut desk, &mut window);
            desk.cx.update(|window, _| window.activate_window());
            let before = painted_where(&mut desk, |_| true);
            act(editor::actions::ShowWordCompletions, &mut desk);
            desk.pause(1200);
            if note.read_with(&desk.cx, |note, _| note.context_menu_visible()) {
                listed(&before, &mut desk)
            } else {
                SHUT.into()
            }
        }
        Place::TitleUnsaved => {
            act(workspace::NewFile, &mut desk);
            let unsaved = others(&mut desk).pop().expect("the new note");
            unsaved.update_in(&mut desk.cx, |unsaved, window, cx| {
                let buffer = unsaved.buffer().read(cx).as_singleton().expect("a text");
                buffer.update(cx, |buffer, cx| {
                    buffer.set_language(Some(language::markdown_lang()), cx)
                });
                // A tab names 24 letters of it.
                let rows = r"$$\begin{split}a\\quince\end{split}$$";
                unsaved.insert(&format!("{rows}\n\nThen more.\n"), window, cx);
            });
            desk.pause(1200);
            if cover == Cover::Sheet {
                unsaved.update_in(&mut desk.cx, |unsaved, window, cx| {
                    let text = unsaved.buffer().read(cx).snapshot(cx);
                    let first = text.anchor_before(MultiBufferOffset(0));
                    lay_sheet(unsaved, first, window, cx);
                    let text = text.text();
                    let covered = markdown_live_preview::covered_in_view(unsaved, cx);
                    let mut words = covered.iter().map(|range| &text[range.clone()]);
                    assert!(words.any(|words| words.contains("quince")), "{covered:?}");
                });
                desk.pause(1200);
            }
            let page = page(&unsaved, &mut desk);
            painted_where(&mut desk, |line| line.bottom() <= page.top())
        }
        Place::Older | Place::OlderRenamed | Place::OlderLaid => {
            let older = open_older(&fs, &folder, &mut desk).await;
            if place != Place::Older {
                rename(&fs, &folder, &mut desk).await;
            }
            if place == Place::OlderLaid {
                lay_now(&mut desk, &mut window);
                desk.pause(600);
            }
            let shown = older.map(|older| page_of(&older, &mut desk));
            let mut shown = shown.unwrap_or_else(|| SHUT.into());
            let says_so = shown.contains("Part of this note is covered.");
            if says_so != matches!(cover, Cover::Sheet | Cover::Exam | Cover::Paper) {
                shown.push_str("KEEPS QUIET");
            }
            shown
        }
        Place::Embed | Place::ColumnBefore | Place::Linked | Place::ColumnAfter => {
            let editor = match place {
                Place::Embed => Some(beside("host.md", &mut desk).await),
                Place::ColumnAfter => {
                    desk.editor.update_in(&mut desk.cx, |editor, window, cx| {
                        window.focus(&gpui::Focusable::focus_handle(editor, cx), cx)
                    });
                    act(SplitRight::default(), &mut desk);
                    others(&mut desk).pop()
                }
                _ => other,
            };
            match editor {
                Some(editor) => page_of(&editor, &mut desk),
                None => SHUT.into(),
            }
        }
        Place::WindowBefore | Place::WindowAfter => {
            if window.is_none() {
                window = Some(Desk::reopen(fs.clone(), &folder, "note.md", cx).await);
            }
            let other = window.as_mut().expect("opened");
            other.pause(1200);
            let editor = other.editor.clone();
            page_of(&editor, other)
        }
        Place::PrintOffered => {
            let ask = |window: &mut gpui::Window, cx: &mut gpui::App| {
                window.is_action_available(&suzuri_paper::Print, cx)
            };
            // That it is offered stands for the allowed word.
            ["", "walnut"][usize::from(desk.cx.update(ask))].into()
        }
    };
    if let Some(mut window) = window {
        window.cx.update(|window, _| window.remove_window());
    }
    desk.cx.update(|window, _| window.remove_window());
    desk.cx.run_until_parked();
    shown
}

/// Each line once, however many frames it was read from.
fn once_each(lines: &str) -> String {
    let lines: BTreeSet<_> = lines.lines().collect();
    lines.into_iter().map(|line| format!("{line}\n")).collect()
}
