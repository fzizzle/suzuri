//! Random steps in a table, against a model that keeps the words of every cell and the text around
//! the table as plain strings. It calls no function of the program.
//!
//! `TABLE_RUNS=500 TABLE_SEED=1000` makes a long run of it. A run that fails prints its seed and
//! the fewest steps that still fail.

use super::beside::{note_text, type_text};
use super::column::{draw, open};
use super::note_files::Vault;
use super::table_keys::{act, click, put_cursor};
use super::tables::{DrawnKind, drawn};
use super::*;
use editor::actions::{
    Backspace, Backtab, Cancel, Copy, MoveLeft, MoveLineDown, MoveRight, MoveToBeginning,
    MoveToEnd, Newline, Paste, Redo, Tab, Undo,
};
use gpui::{MouseButton, Pixels};
use rand::{Rng as _, SeedableRng as _, rngs::StdRng};
use workspace::CloseActiveItem;
use zed_actions::editor::{MoveDown, MoveUp};

const NOTE: &str = "top\n\n| a | b |\n| --- | --- |\n| c | d |\n| e | f |\n\n## Next\n\n\
                    > [!tip]- Folded\n> inside\n\n- [ ] task\n\nend\n";

/// What the model knows of a note.
#[derive(Clone, Debug, PartialEq)]
struct Page {
    before: String,
    /// The words of each cell. The first row is the header.
    cells: Vec<Vec<String>>,
    after: String,
}

/// The lines of the table, and in each the bytes of its cells, between the bars.
fn table_lines(note: &str) -> Vec<(usize, Vec<std::ops::Range<usize>>)> {
    let mut start = 0;
    let mut lines = Vec::new();
    for (index, line) in note.split('\n').enumerate() {
        if line.starts_with('|') {
            let mut bars = Vec::new();
            let mut before = ' ';
            for (at, letter) in line.char_indices() {
                if letter == '|' && before != '\\' {
                    bars.push(at);
                }
                before = letter;
            }
            let cells = bars.windows(2);
            let cells = cells.map(|bars| start + bars[0] + 1..start + bars[1]);
            lines.push((index, cells.collect()));
        }
        start += line.len() + 1;
    }
    lines
}

impl Page {
    fn read(note: &str) -> Option<Self> {
        let table = table_lines(note);
        let (first, last) = (table.first()?.0, table.last()?.0);
        let lines = note.split('\n').collect::<Vec<_>>();
        let words = |(_, cells): &(usize, Vec<std::ops::Range<usize>>)| {
            let cells = cells
                .iter()
                .map(|cell| note[cell.clone()].trim().to_string());
            cells.collect::<Vec<_>>()
        };
        // The second line only says how the columns stand.
        let rows = table.iter().enumerate().filter(|(index, _)| *index != 1);
        Some(Self {
            before: lines[..first].join("\n"),
            cells: rows.map(|(_, line)| words(line)).collect(),
            after: lines.get(last + 1..)?.join("\n"),
        })
    }

    fn columns(&self) -> usize {
        self.cells[0].len()
    }
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Type(char),
    Tab,
    BackTab,
    Enter,
    Escape,
    Undo,
    Redo,
    Click(u8, u8),
    AddRow,
    AddColumn,
    /// A click on the handle of a row below the header, or of a column.
    SelectRow(u8),
    SelectColumn(u8),
    /// The button that deletes the selected row or column.
    Trash,
    AltDown,
    /// Up, down, left or right, at the edge of the open cell.
    Arrow(u8),
    Drag([u8; 4]),
    Backspace,
    Copy,
    /// Another program puts a word on the clipboard.
    Word(char),
    Paste,
    /// Ctrl+S, and another program writes into a cell, or above or below the table.
    Outside(u8, u8, u8, char),
    Leave,
}

fn any_steps(random: &mut StdRng) -> Vec<Step> {
    let mut steps = Vec::new();
    for _ in 0..18 {
        let letter = char::from(random.random_range(b'g'..=b'z'));
        let [one, two, three, four] = std::array::from_fn(|_| random.random_range(0..12u8));
        let mut one_of = |kinds: &[u8]| kinds[random.random_range(0..kinds.len())];
        // Some steps are only told apart by what follows them.
        let kind = match steps.as_slice() {
            // What is selected is soon used, or meets a change.
            [.., Step::Drag(_)] => one_of(&[0, 4, 13, 14, 16]),
            [.., Step::SelectRow(_) | Step::SelectColumn(_)] => one_of(&[4, 5, 13, 19, 21, 21]),
            // What another program wrote is soon met, also from a cell.
            [.., Step::Outside(..)] => one_of(&[5, 7, 7]),
            [.., Step::Outside(..), Step::Click(..)] => one_of(&[0, 5]),
            _ => one_of(&[
                0, 0, 0, 0, 0, 0, 1, 1, 1, 2, 3, 4, 4, 5, 5, 5, 5, 6, 6, 6, 7, 7, 7, 7, 8, 9, 10,
                10, 11, 11, 12, 15, 15, 16, 16, 17, 17, 18, 19, 19, 20,
            ]),
        };
        steps.push(match kind {
            0 => Step::Type(letter),
            1 => Step::Tab,
            2 => Step::BackTab,
            3 => Step::Enter,
            4 => Step::Escape,
            5 => Step::Undo,
            6 => Step::Redo,
            7 => Step::Click(one, two),
            8 => Step::AddRow,
            9 => Step::AddColumn,
            10 => Step::SelectRow(one),
            11 => Step::SelectColumn(one),
            12 => Step::AltDown,
            13 => Step::Backspace,
            14 => Step::Copy,
            15 => Step::Arrow(one % 4),
            16 => Step::Paste,
            17 => Step::Drag([one, two, three, four]),
            18 => Step::Word(letter),
            19 => Step::Outside(one % 3, two, three, letter),
            21 => Step::Trash,
            _ => Step::Leave,
        });
    }
    steps
}

/// The cells from one corner to the other, rows and columns.
#[derive(Clone, Copy, Debug)]
struct Cells {
    from: (usize, usize),
    to: (usize, usize),
}

impl Cells {
    fn places(self) -> impl Iterator<Item = (usize, usize)> {
        (self.from.0..=self.to.0)
            .flat_map(move |row| (self.from.1..=self.to.1).map(move |column| (row, column)))
    }
}

/// The stay in one cell, from where the cursor comes into it to where it leaves.
#[derive(Clone, Debug)]
struct Visit {
    at: (usize, usize),
    /// Escape puts these words back.
    was: String,
    /// The pages of the history that were made here, by the first and the last.
    since: usize,
    until: usize,
}

/// A row by its place below the header, or a column.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Unit {
    Row(usize),
    Column(usize),
}

#[derive(Clone, Debug)]
enum Keys {
    Note,
    Cell(Visit),
    Selected(Cells),
    Unit(Unit),
    /// A cell is open, and the model does not say which: Undo or Redo went elsewhere.
    Somewhere,
}

enum Clip {
    Word(String),
    Cells(Vec<Vec<String>>),
}

struct Model {
    /// Each page there was, and whether another program made it.
    history: Vec<(Page, bool)>,
    now: usize,
    keys: Keys,
    clip: Option<Clip>,
    /// The name of the note's file.
    file: String,
}

impl Model {
    fn page(&self) -> &Page {
        &self.history[self.now].0
    }

    /// A new page ends what could be done again.
    fn write(&mut self, page: Page, by_another: bool) {
        self.history.truncate(self.now + 1);
        if *self.page() != page {
            self.history.push((page, by_another));
            self.now += 1;
        }
        if let Keys::Cell(visit) = &mut self.keys {
            visit.until = self.now;
        }
    }

    fn visit(&self, at: (usize, usize)) -> Keys {
        Keys::Cell(Visit {
            at,
            was: self.page().cells[at.0][at.1].clone(),
            since: self.now,
            until: self.now,
        })
    }

    fn position(&self, row: u8, column: u8) -> (usize, usize) {
        let page = self.page();
        (
            usize::from(row) % page.cells.len(),
            usize::from(column) % page.columns(),
        )
    }

    fn add_row(&mut self) {
        let mut page = self.page().clone();
        page.cells.push(vec![String::new(); page.columns()]);
        self.write(page, false);
        self.keys = self.visit((self.page().cells.len() - 1, 0));
    }

    /// A click on a handle, which takes the selection away again if it is already there.
    fn select(&mut self, unit: Unit) {
        self.keys = match self.keys {
            Keys::Unit(selected) if selected == unit => Keys::Note,
            _ => Keys::Unit(unit),
        };
    }

    /// The last row below the header stays, and so does the last column.
    fn without(&self, unit: Unit) -> Option<Page> {
        let mut page = self.page().clone();
        match unit {
            Unit::Row(row) if page.cells.len() > 2 => {
                page.cells.remove(row + 1);
            }
            Unit::Column(column) if page.columns() > 1 => {
                page.cells.iter_mut().for_each(|row| {
                    row.remove(column);
                });
            }
            Unit::Row(_) | Unit::Column(_) => return None,
        }
        Some(page)
    }

    /// The selected cells are emptied, and the first opens with these words.
    fn type_over(&mut self, selected: Cells, words: &str) {
        let mut page = self.page().clone();
        for (row, column) in selected.places() {
            page.cells[row][column].clear();
        }
        self.write(page.clone(), false);
        self.keys = self.visit(selected.from);
        page.cells[selected.from.0][selected.from.1] = words.to_string();
        self.write(page, false);
    }

    /// Undo goes to an earlier page of the history, and Redo to a later one.
    fn step_in_history(&mut self, got: &Page, is_back: bool) -> Result<(), String> {
        let name = if is_back { "Undo" } else { "Redo" };
        // The page that the step to be taken had made.
        let step = if is_back {
            Some(self.now).filter(|now| *now > 0)
        } else {
            Some(self.now + 1).filter(|next| *next < self.history.len())
        };
        // At an end of the history there is none, and from a cell what another program wrote stays.
        let is_in_cell = matches!(self.keys, Keys::Cell(_) | Keys::Somewhere);
        let stays = step.is_none_or(|step| is_in_cell && self.history[step].1);
        if got == self.page() {
            return if stays {
                Ok(())
            } else {
                Err(format!("{name} did nothing"))
            };
        }
        if stays {
            return Err(format!("{name} was to do nothing:\n{got:?}"));
        }
        let is_it = |(page, _): &(Page, bool)| page == got;
        let found = if is_back {
            self.history[..self.now].iter().rposition(is_it)
        } else {
            let later = &self.history[self.now + 1..];
            later.iter().position(is_it).map(|at| self.now + 1 + at)
        };
        let found = found.ok_or_else(|| {
            let way = if is_back { "earlier" } else { "later" };
            format!("{name} gave a page that was no {way} one:\n{got:?}")
        })?;
        self.now = found;
        self.keys = match std::mem::replace(&mut self.keys, Keys::Note) {
            // Its own steps leave the cell open.
            Keys::Cell(visit) if (visit.since..=visit.until).contains(&found) => Keys::Cell(visit),
            Keys::Cell(_) | Keys::Somewhere => Keys::Somewhere,
            Keys::Note | Keys::Selected(_) | Keys::Unit(_) => Keys::Note,
        };
        Ok(())
    }
}

fn selector(row: usize, column: usize) -> &'static str {
    let row = row.checked_sub(1).map_or("h".into(), |row| row.to_string());
    format!("mdlp-cell-{row}-{column}").leak()
}

/// Out of every field, with the cursor at the start of the note.
fn leave(vault: &mut Vault) {
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        window.focus(&editor.focus_handle(cx), cx)
    });
    draw(vault);
    put_cursor(vault, 0);
}

fn drag(vault: &mut Vault, from: (usize, usize), to: (usize, usize)) {
    let mut centre = |(row, column)| {
        let bounds = vault.cx.debug_bounds(selector(row, column));
        bounds.expect("the cell is on the page").center()
    };
    let (from, to) = (centre(from), centre(to));
    let button = MouseButton::Left;
    vault
        .cx
        .simulate_mouse_down(from, button, Modifiers::none());
    draw(vault);
    vault.cx.simulate_mouse_move(to, button, Modifiers::none());
    vault.cx.simulate_mouse_up(to, button, Modifiers::none());
    draw(vault);
}

fn put_on_clipboard(vault: &mut Vault, word: &str) {
    let item = ClipboardItem::new_string(word.into());
    vault.cx.update(|_, cx| cx.write_to_clipboard(item));
}

/// The note as another program writes it, with a letter more at one place.
fn written_elsewhere(
    note: &str,
    page: &Page,
    place: Result<(usize, usize), bool>,
    letter: char,
) -> String {
    let mut note = note.to_string();
    match place {
        Ok((row, column)) => {
            let line = if row == 0 { 0 } else { row + 1 };
            let cell = table_lines(&note)[line].1[column].clone();
            let words = &page.cells[row][column];
            if words.is_empty() {
                note.replace_range(cell, &format!(" {letter} "));
            } else {
                let start = cell.start + note[cell].find(words.as_str()).unwrap_or_default();
                note.insert(start + words.len(), letter);
            }
        }
        Err(is_below) => {
            let word = if is_below {
                note.rfind("end")
            } else {
                note.find("top")
            };
            note.insert(word.expect("its lines are there") + 3, letter);
        }
    }
    note
}

/// Does one step, if it can be done where the keys are, and says what the note then has to be.
async fn step(vault: &mut Vault<'_>, model: &mut Model, step: Step) -> Result<(), String> {
    let keys = model.keys.clone();
    match (step, keys) {
        (Step::Type(letter), Keys::Cell(visit)) => {
            act(vault, MoveToEnd);
            type_text(vault, &letter.to_string());
            let mut page = model.page().clone();
            page.cells[visit.at.0][visit.at.1].push(letter);
            model.write(page, false);
        }
        (Step::Type(letter), Keys::Selected(selected)) => {
            type_text(vault, &letter.to_string());
            model.type_over(selected, &letter.to_string());
        }
        (Step::Tab, Keys::Cell(visit)) => {
            act(vault, Tab);
            let (row, column) = visit.at;
            if column + 1 < model.page().columns() {
                model.keys = model.visit((row, column + 1));
            } else if row + 1 < model.page().cells.len() {
                model.keys = model.visit((row + 1, 0));
            } else {
                model.add_row();
            }
        }
        (Step::BackTab, Keys::Cell(visit)) => {
            act(vault, Backtab);
            let (row, column) = visit.at;
            if column > 0 {
                model.keys = model.visit((row, column - 1));
            } else if row > 0 {
                model.keys = model.visit((row - 1, model.page().columns() - 1));
            }
        }
        (Step::Enter, Keys::Cell(_)) => {
            act(vault, Newline);
            model.keys = Keys::Note;
        }
        (Step::Escape, Keys::Cell(visit)) => {
            act(vault, Cancel);
            let mut page = model.page().clone();
            page.cells[visit.at.0][visit.at.1] = visit.was;
            model.keys = Keys::Note;
            if *model.page() != page {
                model.write(page, false);
            }
        }
        (Step::Escape, Keys::Selected(_) | Keys::Unit(_)) => {
            act(vault, Cancel);
            model.keys = Keys::Note;
        }
        (Step::Undo | Step::Redo, _) => {
            let is_back = matches!(step, Step::Undo);
            if is_back {
                act(vault, Undo);
            } else {
                act(vault, Redo);
            }
            let note = note_text(vault);
            let got = Page::read(&note).ok_or_else(|| format!("the table is gone:\n{note}"))?;
            model.step_in_history(&got, is_back)?;
        }
        (Step::Click(row, column), keys) => {
            let at = model.position(row, column);
            if matches!(keys, Keys::Somewhere) {
                leave(vault);
            }
            click(vault, selector(at.0, at.1));
            // A click in the open cell only moves its cursor.
            if !matches!(&keys, Keys::Cell(visit) if visit.at == at) {
                model.keys = model.visit(at);
            }
        }
        (Step::AddRow, _) if model.page().cells.len() < 5 => {
            click(vault, "mdlp-add-row");
            model.add_row();
        }
        (Step::AddColumn, _) if model.page().columns() < 4 => {
            click(vault, "mdlp-add-column");
            let mut page = model.page().clone();
            page.cells
                .iter_mut()
                .for_each(|row| row.push(String::new()));
            model.write(page, false);
            model.keys = model.visit((0, model.page().columns() - 1));
        }
        (Step::SelectRow(row), _) if model.page().cells.len() > 1 => {
            let row = usize::from(row) % (model.page().cells.len() - 1);
            click(vault, format!("mdlp-row-handle-{row}").leak());
            model.select(Unit::Row(row));
        }
        (Step::SelectColumn(column), _) => {
            let column = usize::from(column) % model.page().columns();
            click(vault, format!("mdlp-column-handle-{column}").leak());
            model.select(Unit::Column(column));
        }
        (Step::Trash | Step::Backspace, Keys::Unit(unit)) => {
            if let Some(page) = model.without(unit) {
                if matches!(step, Step::Trash) {
                    click(vault, "mdlp-unit-delete");
                } else {
                    act(vault, Backspace);
                }
                model.keys = Keys::Note;
                model.write(page, false);
            }
        }
        (Step::AltDown, Keys::Cell(_) | Keys::Selected(_)) => act(vault, MoveLineDown),
        (Step::Arrow(way), Keys::Cell(visit)) => {
            let (row, column) = visit.at;
            let (rows, columns) = (model.page().cells.len(), model.page().columns());
            let place = row * columns + column;
            let next = match way {
                0 => {
                    act(vault, MoveUp);
                    row.checked_sub(1).map(|row| (row, column))
                }
                1 => {
                    act(vault, MoveDown);
                    Some((row + 1, column)).filter(|_| row + 1 < rows)
                }
                2 => {
                    act(vault, MoveToBeginning);
                    act(vault, MoveLeft);
                    place.checked_sub(1).map(|at| (at / columns, at % columns))
                }
                _ => {
                    act(vault, MoveToEnd);
                    act(vault, MoveRight);
                    Some(((place + 1) / columns, (place + 1) % columns))
                        .filter(|_| place + 1 < rows * columns)
                }
            };
            model.keys = next.map_or(Keys::Note, |at| model.visit(at));
        }
        (Step::Drag([row, column, other_row, other_column]), keys) => {
            let from = model.position(row, column);
            let to = model.position(other_row, other_column);
            if from != to {
                if matches!(keys, Keys::Somewhere) {
                    leave(vault);
                }
                drag(vault, from, to);
                model.keys = Keys::Selected(Cells {
                    from: (from.0.min(to.0), from.1.min(to.1)),
                    to: (from.0.max(to.0), from.1.max(to.1)),
                });
            }
        }
        (Step::Backspace, Keys::Selected(selected)) => {
            let mut page = model.page().clone();
            for (row, column) in selected.places() {
                page.cells[row][column].clear();
            }
            // Emptying empty cells would be a step that shows nothing.
            if *model.page() != page {
                act(vault, Backspace);
                model.write(page, false);
            }
        }
        (Step::Copy, Keys::Selected(selected)) => {
            act(vault, Copy);
            let rows = (selected.from.0..=selected.to.0)
                .map(|row| model.page().cells[row][selected.from.1..=selected.to.1].to_vec())
                .collect();
            model.clip = Some(Clip::Cells(rows));
        }
        (Step::Word(letter), _) => {
            let word = format!("{letter}{letter}");
            put_on_clipboard(vault, &word);
            model.clip = Some(Clip::Word(word));
        }
        (Step::Paste, keys @ (Keys::Cell(_) | Keys::Selected(_))) => match &model.clip {
            None => {}
            Some(Clip::Word(word)) => {
                let word = word.clone();
                if let Keys::Selected(selected) = keys {
                    act(vault, Paste);
                    model.type_over(selected, &word);
                } else if let Keys::Cell(visit) = keys {
                    act(vault, MoveToEnd);
                    act(vault, Paste);
                    let mut page = model.page().clone();
                    page.cells[visit.at.0][visit.at.1].push_str(&word);
                    model.write(page, false);
                }
            }
            Some(Clip::Cells(copied)) => {
                let first = match keys {
                    Keys::Selected(selected) => selected.from,
                    Keys::Cell(visit) => visit.at,
                    Keys::Note | Keys::Unit(_) | Keys::Somewhere => return Ok(()),
                };
                let last = (first.0 + copied.len() - 1, first.1 + copied[0].len() - 1);
                let mut page = model.page().clone();
                let columns = page.columns().max(last.1 + 1);
                page.cells
                    .resize(page.cells.len().max(last.0 + 1), Vec::new());
                page.cells
                    .iter_mut()
                    .for_each(|row| row.resize(columns, String::new()));
                for (row, words) in (first.0..).zip(copied) {
                    page.cells[row][first.1..=last.1].clone_from_slice(words);
                }
                // A table that no window can hold is left out, and so is a paste of the same words.
                if last.0 < 6 && last.1 < 5 && *model.page() != page {
                    act(vault, Paste);
                    model.keys = Keys::Selected(Cells {
                        from: first,
                        to: last,
                    });
                    model.write(page, false);
                }
            }
        },
        (Step::Outside(place, row, column, letter), keys) => {
            act(vault, workspace::Save { save_intent: None });
            let at = model.position(row, column);
            let place = match place {
                0 => Ok(at),
                place => Err(place == 1),
            };
            let note = written_elsewhere(&note_text(vault), model.page(), place, letter);
            vault.write(&model.file, &note).await;
            draw(vault);
            let page = Page::read(&note).ok_or("another program broke the table")?;
            let before = model.page().clone();
            model.write(page, true);
            // Saving by hand ends what Escape can take back.
            if let Keys::Cell(visit) = &model.keys {
                let (row, column) = visit.at;
                let now = if place == Ok(visit.at) {
                    model.page()
                } else {
                    &before
                };
                let was = now.cells[row][column].clone();
                if let Keys::Cell(visit) = &mut model.keys {
                    visit.was = was;
                }
            } else if matches!(keys, Keys::Selected(_) | Keys::Unit(_)) {
                model.keys = Keys::Note;
            }
        }
        (Step::Leave, _) => {
            leave(vault);
            model.keys = Keys::Note;
        }
        _ => {}
    }
    Ok(())
}

/// The words of all cells and the text around the table are the model's, the page is drawn down
/// to the last line, and the keys are in a cell or not, and a row or column selected or not, as
/// the model has it.
fn check(vault: &mut Vault, expected: &Page, keys: &Keys) -> Result<(), String> {
    let note = note_text(vault);
    if Page::read(&note).as_ref() != Some(expected) {
        return Err(format!("the note is not {expected:?}:\n{note}"));
    }
    let drawn = drawn(vault);
    let cells = drawn
        .iter()
        .filter(|drawn| matches!(drawn.kind, DrawnKind::Cell(..)));
    let table_ends = cells.map(|cell| cell.bottom).reduce(Pixels::max);
    let table_ends = table_ends.ok_or_else(|| format!("the table is not drawn:\n{note}"))?;
    let lines = || drawn.iter().filter(|drawn| drawn.kind == DrawnKind::Line);
    let last = expected.after.trim_end().lines().last().unwrap_or_default();
    let is_drawn = lines().any(|line| line.words == last && line.top >= table_ends);
    let is_source = lines().any(|line| line.words == "## Next" || line.words.contains("[!tip]"));
    if !is_drawn || is_source {
        let words = lines().map(|line| &line.words).collect::<Vec<_>>();
        return Err(format!("the page below the table is not drawn: {words:?}"));
    }
    let note_has_keys = vault.editor.update_in(vault.cx, |editor, window, cx| {
        editor.focus_handle(cx).is_focused(window)
    });
    if note_has_keys == matches!(keys, Keys::Cell(_) | Keys::Somewhere) {
        let is = if note_has_keys { "no" } else { "a" };
        return Err(format!("the keys are in {is} cell"));
    }
    let is_unit = matches!(keys, Keys::Unit(_));
    if vault.cx.debug_bounds("mdlp-unit-delete").is_some() != is_unit {
        let is = if is_unit { "not " } else { "still " };
        return Err(format!("a row or column is {is}selected"));
    }
    Ok(())
}

/// Closes the note that is open and opens a new one from the disk. The window stays for all runs:
/// setting the app up again for each would pile up what it listens with.
async fn fresh_note(vault: &mut Vault<'_>) -> String {
    let file = format!("{}.md", vault.editor.entity_id());
    vault.write(&file, NOTE).await;
    let close = CloseActiveItem {
        save_intent: Some(workspace::SaveIntent::Skip),
        ..Default::default()
    };
    let path = vault.folder.join(&file);
    vault
        .workspace
        .update_in(vault.cx, |workspace, window, cx| {
            let pane = workspace.active_pane().clone();
            pane.update(cx, |pane, cx| pane.close_active_item(&close, window, cx))
        })
        .await
        .expect("the note closes");
    let item = vault
        .workspace
        .update_in(vault.cx, |workspace, window, cx| {
            workspace.open_abs_path(path, Default::default(), window, cx)
        })
        .await
        .expect("the note opens");
    vault.editor = item.downcast().expect("a note opens in an editor");
    draw(vault);
    file
}

async fn run(vault: &mut Vault<'_>, steps: &[Step]) -> Result<(), String> {
    let mut model = Model {
        history: vec![(Page::read(NOTE).expect("a table"), false)],
        now: 0,
        keys: Keys::Note,
        clip: None,
        file: fresh_note(vault).await,
    };
    run_in(vault, &mut model, steps).await
}

/// Drawing is slow, and only a new cell needs it before it can take the next step.
fn all_of(vault: &mut Vault, action: impl gpui::Action + Clone, times: usize, opens_cells: bool) {
    for _ in 0..times {
        vault.cx.dispatch_action(action.clone());
        if opens_cells {
            draw(vault);
        }
    }
    draw(vault);
}

async fn run_in(vault: &mut Vault<'_>, model: &mut Model, steps: &[Step]) -> Result<(), String> {
    for (index, next) in steps.iter().enumerate() {
        let at = |why| format!("step {index}, {next:?}: {why}");
        step(vault, model, *next).await.map_err(at)?;
        check(vault, model.page(), &model.keys).map_err(at)?;
    }
    // Everything back, and everything on. From a cell, unless another program wrote.
    leave(vault);
    let is_from_a_cell = !model.history.iter().any(|(_, by_another)| *by_another);
    let keys = if is_from_a_cell {
        click(vault, selector(0, 0));
        Keys::Somewhere
    } else {
        Keys::Note
    };
    let times = model.history.len() + 1;
    all_of(vault, Undo, times, is_from_a_cell);
    check(vault, &model.history[0].0, &keys).map_err(|why| format!("all steps back: {why}"))?;
    all_of(vault, Redo, times, is_from_a_cell);
    let newest = &model.history[model.history.len() - 1].0;
    check(vault, newest, &keys).map_err(|why| format!("all steps on again: {why}"))
}

/// Leaves out ever smaller parts of the steps for as long as the run still fails.
async fn fewest(
    vault: &mut Vault<'_>,
    mut steps: Vec<Step>,
    mut why: String,
) -> (Vec<Step>, String) {
    let mut size = steps.len() / 2;
    while size > 0 {
        let mut from = 0;
        while from < steps.len() {
            let mut fewer = steps.clone();
            fewer.drain(from..(from + size).min(steps.len()));
            match run(vault, &fewer).await {
                Err(still) => (steps, why) = (fewer, still),
                Ok(()) => from += size,
            }
        }
        size /= 2;
    }
    (steps, why)
}

#[gpui::test]
async fn any_steps_in_a_table_leave_the_note_as_it_has_to_be(cx: &mut TestAppContext) {
    let number = |name, or| {
        let value = std::env::var(name).ok();
        value.map_or(or, |value| value.parse::<u64>().expect("a number"))
    };
    let (first, runs) = (number("TABLE_SEED", 0), number("TABLE_RUNS", 12));
    let mut vault = open(cx, "").await;
    for seed in first..first + runs {
        eprintln!("seed {seed}");
        let steps = any_steps(&mut StdRng::seed_from_u64(seed));
        if let Err(why) = run(&mut vault, &steps).await {
            let (steps, why) = fewest(&mut vault, steps, why).await;
            panic!("seed {seed}, {steps:?}\n{why}");
        }
    }
}
