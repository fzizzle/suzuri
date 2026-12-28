//! Random steps in a table, against a model that keeps the words of every cell, how the columns
//! stand and the text around the table. It calls no function of the program.
//!
//! `TABLE_RUNS=500 TABLE_SEED=1000` makes a long run of it. A run that fails prints its seed and
//! the fewest steps that still fail.

use super::beside::{note_text, type_text};
use super::column::{FRAMES, draw, open};
use super::note_files::Vault;
use super::table_keys::{act, click, put_cursor};
use super::tables::{CELLS, DrawnKind, drawn};
use super::*;
use editor::actions::{
    Backspace, Backtab, Cancel, Copy, MoveLeft, MoveLineDown, MoveRight, MoveToBeginning,
    MoveToEnd, Newline, Paste, Redo, Tab, Undo,
};
use gpui::{MouseButton, Pixels};
use rand::{Rng as _, SeedableRng as _, rngs::StdRng, seq::IndexedRandom as _};
use workspace::CloseActiveItem;
use zed_actions::editor::{MoveDown, MoveUp};

const NOTE: &str = "top\n\n| a | b |\n| :--- | ---: |\n| c | d |\n| e | f |\n\n## Next\n\n\
                    > [!tip]- Folded\n> inside\n\n- [ ] task\n\nend\n";
/// No paste makes a table larger than this, which the window holds.
const ROWS: usize = 6;
const COLUMNS: usize = 5;
#[rustfmt::skip]
const ROW_HANDLES: [&str; ROWS - 1] = ["mdlp-row-handle-0", "mdlp-row-handle-1",
    "mdlp-row-handle-2", "mdlp-row-handle-3", "mdlp-row-handle-4"];
#[rustfmt::skip]
const COLUMN_HANDLES: [&str; COLUMNS] = ["mdlp-column-handle-0", "mdlp-column-handle-1",
    "mdlp-column-handle-2", "mdlp-column-handle-3", "mdlp-column-handle-4"];

/// What the model knows of a note.
#[derive(Clone, Debug, PartialEq)]
struct Page {
    before: String,
    /// For each column, whether its alignment has a colon on the left and on the right.
    stands: Vec<(bool, bool)>,
    /// The words of each cell. The first row is the header.
    cells: Vec<Vec<String>>,
    after: String,
}

/// The lines of the table, and in each the bytes of its cells, between the bars.
fn table_lines(note: &str) -> Vec<(usize, Vec<std::ops::Range<usize>>)> {
    let mut next = 0;
    let lines = note.split('\n').enumerate().map(|(index, line)| {
        let start = next;
        next += line.len() + 1;
        (index, start, line)
    });
    let lines = lines.filter(|(_, _, line)| line.starts_with('|'));
    let cells = |(index, start, line): (usize, usize, &str)| {
        let bars = line.match_indices('|').map(|(at, _)| at);
        let bars = bars
            .filter(|at| !line[..*at].ends_with('\\'))
            .collect::<Vec<_>>();
        let cells = bars.windows(2);
        let cells = cells.map(|bars| start + bars[0] + 1..start + bars[1]);
        (index, cells.collect())
    };
    lines.map(cells).collect()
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
        let mut cells = table.iter().map(words).collect::<Vec<_>>();
        if cells.len() < 2 {
            return None;
        }
        let stands = cells.remove(1);
        let stands = stands
            .iter()
            .map(|cell| (cell.starts_with(':'), cell.ends_with(':')));
        Some(Self {
            before: lines[..first].join("\n"),
            stands: stands.collect(),
            cells,
            after: lines.get(last + 1..)?.join("\n"),
        })
    }

    fn columns(&self) -> usize {
        self.cells[0].len()
    }

    /// The cell after or before this one, row by row.
    fn along(&self, (row, column): (usize, usize), forward: bool) -> Option<(usize, usize)> {
        let columns = self.columns();
        let place = row * columns + column;
        let next = if forward {
            place + 1
        } else {
            place.checked_sub(1)?
        };
        (next < self.cells.len() * columns).then_some((next / columns, next % columns))
    }

    /// Makes it this large. A new column has no alignment.
    fn grow(&mut self, rows: usize, columns: usize) {
        self.stands.resize(columns, (false, false));
        self.cells.resize(rows, Vec::new());
        self.cells
            .iter_mut()
            .for_each(|row| row.resize(columns, String::new()));
    }

    /// Without a row below the header, or without a column. The last column stays.
    fn without(&self, unit: Unit) -> Option<Page> {
        let mut page = self.clone();
        match unit {
            Unit::Row(row) => {
                page.cells.remove(row + 1);
            }
            Unit::Column(column) if page.columns() > 1 => {
                page.stands.remove(column);
                page.cells.iter_mut().for_each(|row| {
                    row.remove(column);
                });
            }
            Unit::Column(_) => return None,
        }
        Some(page)
    }

    fn empty(&mut self, (from, to): Cells) {
        for row in &mut self.cells[from.0..=to.0] {
            let cells = row[from.1..=to.1].iter_mut();
            cells.for_each(String::clear);
        }
    }
}

/// A row by its place below the header, or a column.
#[derive(Clone, Copy, Debug, PartialEq)]
#[rustfmt::skip]
enum Unit { Row(usize), Column(usize) }

#[derive(Clone, Copy, Debug)]
#[rustfmt::skip]
enum Way { Up, Down, Left, Right }

#[derive(Clone, Copy, Debug, PartialEq)]
#[rustfmt::skip]
enum Place { Cell(usize, usize), Above, Below }

/// A row is counted with the header, which is 0, but for the one that is selected.
#[derive(Clone, Copy, Debug)]
#[rustfmt::skip]
enum Step {
    Type(char), Tab, BackTab, Enter, Escape, Undo, Redo, Click(usize, usize), AddRow, AddColumn,
    Select(Unit),
    /// The button that deletes the selected row or column.
    Trash,
    AltDown, Arrow(Way), Drag((usize, usize), (usize, usize)), Backspace, Copy,
    /// Another program puts a word on the clipboard.
    Word(char),
    Paste,
    /// Ctrl+S, and another program writes a letter.
    Outside(Place, char),
    Leave,
}

impl Step {
    /// The rows and columns it names, as far as the table now has them.
    fn fitted(self, page: &Page) -> Self {
        let (rows, columns) = (page.cells.len(), page.columns());
        let cell = |(row, column): (usize, usize)| (row % rows, column % columns);
        match self {
            Self::Click(row, column) => Self::Click(row % rows, column % columns),
            // Over two cells at least.
            Self::Drag(from, to) if cell(from) == cell(to) => {
                Self::Drag(cell(from), cell((from.0 + 1, from.1)))
            }
            Self::Drag(from, to) => Self::Drag(cell(from), cell(to)),
            Self::Select(Unit::Row(row)) => Self::Select(Unit::Row(row % (rows - 1).max(1))),
            Self::Select(Unit::Column(column)) => Self::Select(Unit::Column(column % columns)),
            Self::Outside(Place::Cell(row, column), letter) => {
                Self::Outside(Place::Cell(row % rows, column % columns), letter)
            }
            step => step,
        }
    }
}

#[rustfmt::skip]
fn any_steps(random: &mut StdRng) -> Vec<Step> {
    use self::Step::*;
    let mut steps = Vec::new();
    for _ in 0..15 {
        let letter = char::from(random.random_range(b'g'..=b'z'));
        let mut any = || random.random_range(0..12usize);
        let (at, to) = ((any(), any()), (any(), any()));
        let way = [Way::Up, Way::Down, Way::Left, Way::Right][any() % 4];
        let place = [Place::Cell(to.0, to.1), Place::Above, Place::Below][any() % 3];
        let (click, drag, outside) = (Click(at.0, at.1), Drag(at, to), Outside(place, letter));
        // The first column most often: taking it out moves all the others.
        let column = Unit::Column(at.1.saturating_sub(8));
        // Some steps are only told apart by what follows them.
        let choices = match steps.as_slice() {
            // Copied cells are soon pasted, most of the time somewhere else.
            [.., Copy, Click(..) | Drag(..)] => vec![(1, Paste)],
            [.., Copy] => vec![(2, click), (1, drag), (1, Paste)],
            // What is selected is soon used, or meets a change.
            [.., Drag(..)] => vec![(1, Type(letter)), (3, Copy), (1, Backspace), (1, Paste)],
            [.., Select(_)] => {
                vec![(1, Escape), (1, Undo), (1, Backspace), (1, outside), (4, Trash)]
            }
            // What another program wrote is soon met, also from a cell.
            [.., Outside(..), Click(..)] => vec![(1, Type(letter)), (1, Undo)],
            [.., Outside(..)] => vec![(1, Undo), (2, click)],
            _ => vec![
                (6, Type(letter)), (3, Tab), (1, BackTab), (1, Enter), (2, Escape), (4, Undo),
                (3, Redo), (4, click), (1, AddRow), (1, AddColumn), (2, Select(Unit::Row(at.0))),
                (5, Select(column)), (1, AltDown), (2, Arrow(way)), (1, Backspace),
                (2, Paste), (6, drag), (1, Word(letter)), (2, outside), (1, Leave),
            ],
        };
        let chosen = choices.choose_weighted(random, |choice| choice.0);
        steps.push(chosen.expect("each has a weight").1);
    }
    steps
}

/// The cells from one corner to the other, rows and columns.
type Cells = ((usize, usize), (usize, usize));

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
    clip: Clip,
    /// The name of the note's file.
    file: String,
}

impl Model {
    fn page(&self) -> &Page {
        &self.history[self.now].0
    }

    /// A new page ends what could be done again. The same page is no edit at all.
    fn write(&mut self, page: Page, by_another: bool) {
        if *self.page() == page {
            return;
        }
        self.history.truncate(self.now + 1);
        self.history.push((page, by_another));
        self.now += 1;
        if let Keys::Cell(visit) = &mut self.keys {
            visit.until = self.now;
        }
    }

    /// An edit made in this window.
    fn change(&mut self, change: impl FnOnce(&mut Page)) {
        let mut page = self.page().clone();
        change(&mut page);
        self.write(page, false);
    }

    fn visit(&self, at: (usize, usize)) -> Keys {
        Keys::Cell(Visit {
            at,
            was: self.page().cells[at.0][at.1].clone(),
            since: self.now,
            until: self.now,
        })
    }

    fn add_row(&mut self) {
        self.change(|page| page.grow(page.cells.len() + 1, page.columns()));
        self.keys = self.visit((self.page().cells.len() - 1, 0));
    }

    /// The selected cells are emptied and the first gets these words, as one edit, and opens.
    fn type_over(&mut self, selected: Cells, words: &str) {
        let (row, column) = selected.0;
        self.change(|page| {
            page.empty(selected);
            page.cells[row][column] = words.to_string();
        });
        self.keys = self.visit(selected.0);
    }

    /// Undo goes one page back in the history and Redo one page on, no more and no less.
    fn step_in_history(&mut self, got: &Page, is_back: bool) -> Result<(), String> {
        let is_in_cell = matches!(self.keys, Keys::Cell(_) | Keys::Somewhere);
        let next = if is_back {
            self.now.checked_sub(1)
        } else {
            Some(self.now + 1).filter(|next| *next < self.history.len())
        };
        // From a cell, what another program wrote stays.
        let next = next.filter(|next| {
            let made = if is_back { self.now } else { *next };
            !(is_in_cell && self.history[made].1)
        });
        let expected = next.map_or(self.page(), |next| &self.history[next].0);
        if got != expected {
            let name = if is_back { "Undo" } else { "Redo" };
            return Err(format!("{name} gave\n{got:?}\nand not\n{expected:?}"));
        }
        if let Some(next) = next {
            self.now = next;
            self.keys = match std::mem::replace(&mut self.keys, Keys::Note) {
                // Its own steps leave the cell open.
                Keys::Cell(visit) if (visit.since..=visit.until).contains(&next) => {
                    Keys::Cell(visit)
                }
                Keys::Cell(_) | Keys::Somewhere => Keys::Somewhere,
                Keys::Note | Keys::Selected(_) | Keys::Unit(_) => Keys::Note,
            };
        }
        Ok(())
    }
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
    let [from, to] = [from, to].map(|(row, column)| {
        let bounds = vault.cx.debug_bounds(CELLS[row][column]);
        bounds.expect("the cell is on the page").center()
    });
    let (button, no_keys) = (MouseButton::Left, Modifiers::none());
    vault.cx.simulate_mouse_down(from, button, no_keys);
    draw(vault);
    vault.cx.simulate_mouse_move(to, button, no_keys);
    vault.cx.simulate_mouse_up(to, button, no_keys);
    draw(vault);
}

fn put_on_clipboard(vault: &mut Vault, word: &str) {
    let item = ClipboardItem::new_string(word.into());
    vault.cx.update(|_, cx| cx.write_to_clipboard(item));
}

/// Copied cells are written from `first` on, the table grows for them and they are selected. Where
/// that would make it too large, nothing is pasted.
fn paste_cells(vault: &mut Vault, model: &mut Model, first: (usize, usize)) {
    let Clip::Cells(copied) = &model.clip else {
        return;
    };
    let last = (first.0 + copied.len() - 1, first.1 + copied[0].len() - 1);
    if last.0 >= ROWS || last.1 >= COLUMNS {
        return;
    }
    let mut page = model.page().clone();
    let columns = page.columns().max(last.1 + 1);
    page.grow(page.cells.len().max(last.0 + 1), columns);
    for (row, words) in (first.0..).zip(copied) {
        page.cells[row][first.1..=last.1].clone_from_slice(words);
    }
    act(vault, Paste);
    model.keys = Keys::Selected((first, last));
    model.write(page, false);
}

/// The note as another program writes it, with a letter more at one place.
fn written_elsewhere(note: &str, page: &Page, place: Place, letter: char) -> String {
    let mut note = note.to_string();
    let after = match place {
        Place::Cell(row, column) => {
            let line = if row == 0 { 0 } else { row + 1 };
            let cell = table_lines(&note)[line].1[column].clone();
            let words = &page.cells[row][column];
            if words.is_empty() {
                note.replace_range(cell, &format!(" {letter} "));
                return note;
            }
            let start = cell.start + note[cell].find(words.as_str()).unwrap_or_default();
            Some(start + words.len())
        }
        Place::Above => note.find("top").map(|at| at + 3),
        Place::Below => note.rfind("end").map(|at| at + 3),
    };
    note.insert(after.expect("its lines are there"), letter);
    note
}

/// Does one step, if it can be done where the keys are, and says what the note then has to be.
async fn step(vault: &mut Vault<'_>, model: &mut Model, step: Step) -> Result<(), String> {
    match (step, model.keys.clone()) {
        (Step::Type(letter), Keys::Cell(visit)) => {
            vault.cx.dispatch_action(MoveToEnd);
            type_text(vault, &letter.to_string());
            model.change(|page| page.cells[visit.at.0][visit.at.1].push(letter));
        }
        (Step::Type(letter), Keys::Selected(selected)) => {
            type_text(vault, &letter.to_string());
            model.type_over(selected, &letter.to_string());
        }
        (Step::Tab, Keys::Cell(visit)) => {
            act(vault, Tab);
            match model.page().along(visit.at, true) {
                Some(next) => model.keys = model.visit(next),
                None => model.add_row(),
            }
        }
        (Step::BackTab, Keys::Cell(visit)) => {
            act(vault, Backtab);
            if let Some(before) = model.page().along(visit.at, false) {
                model.keys = model.visit(before);
            }
        }
        (Step::Enter, Keys::Cell(_)) => {
            act(vault, Newline);
            model.keys = Keys::Note;
        }
        (Step::Escape, Keys::Cell(visit)) => {
            act(vault, Cancel);
            model.keys = Keys::Note;
            model.change(|page| page.cells[visit.at.0][visit.at.1] = visit.was);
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
            if matches!(keys, Keys::Somewhere) {
                leave(vault);
            }
            click(vault, CELLS[row][column]);
            // A click in the open cell only moves its cursor.
            if !matches!(&keys, Keys::Cell(visit) if visit.at == (row, column)) {
                model.keys = model.visit((row, column));
            }
        }
        (Step::AddRow, _) if model.page().cells.len() < ROWS - 1 => {
            click(vault, "mdlp-add-row");
            model.add_row();
        }
        (Step::AddColumn, _) if model.page().columns() < COLUMNS - 1 => {
            click(vault, "mdlp-add-column");
            model.change(|page| page.grow(page.cells.len(), page.columns() + 1));
            model.keys = model.visit((0, model.page().columns() - 1));
        }
        (Step::Select(unit), keys) => {
            match unit {
                Unit::Row(row) if model.page().cells.len() > 1 => click(vault, ROW_HANDLES[row]),
                Unit::Row(_) => return Ok(()),
                Unit::Column(column) => click(vault, COLUMN_HANDLES[column]),
            }
            // A second click on a handle takes the selection away.
            model.keys = match keys {
                Keys::Unit(selected) if selected == unit => Keys::Note,
                _ => Keys::Unit(unit),
            };
        }
        (Step::Trash | Step::Backspace, Keys::Unit(unit)) => {
            if matches!(step, Step::Trash) {
                click(vault, "mdlp-unit-delete");
            } else {
                act(vault, Backspace);
            }
            if let Some(page) = model.page().without(unit) {
                model.keys = Keys::Note;
                model.write(page, false);
            }
        }
        (Step::Backspace, Keys::Selected(selected)) => {
            act(vault, Backspace);
            model.change(|page| page.empty(selected));
        }
        (Step::Backspace, Keys::Cell(visit)) => {
            vault.cx.dispatch_action(MoveToEnd);
            act(vault, Backspace);
            model.change(|page| drop(page.cells[visit.at.0][visit.at.1].pop()));
        }
        (Step::AltDown, Keys::Cell(_) | Keys::Selected(_)) => act(vault, MoveLineDown),
        (Step::Arrow(way), Keys::Cell(visit)) => {
            let (row, column) = visit.at;
            let next = match way {
                Way::Up => {
                    act(vault, MoveUp);
                    row.checked_sub(1).map(|row| (row, column))
                }
                Way::Down => {
                    act(vault, MoveDown);
                    Some((row + 1, column)).filter(|_| row + 1 < model.page().cells.len())
                }
                Way::Left => {
                    vault.cx.dispatch_action(MoveToBeginning);
                    act(vault, MoveLeft);
                    model.page().along(visit.at, false)
                }
                Way::Right => {
                    vault.cx.dispatch_action(MoveToEnd);
                    act(vault, MoveRight);
                    model.page().along(visit.at, true)
                }
            };
            model.keys = next.map_or(Keys::Note, |at| model.visit(at));
        }
        (Step::Drag(from, to), keys) if from != to => {
            if matches!(keys, Keys::Somewhere) {
                leave(vault);
            }
            drag(vault, from, to);
            let first = (from.0.min(to.0), from.1.min(to.1));
            model.keys = Keys::Selected((first, (from.0.max(to.0), from.1.max(to.1))));
        }
        (Step::Copy, Keys::Selected((from, to))) => {
            act(vault, Copy);
            let rows = model.page().cells[from.0..=to.0].iter();
            let rows = rows.map(|row| row[from.1..=to.1].to_vec());
            model.clip = Clip::Cells(rows.collect());
        }
        (Step::Word(letter), _) => {
            let word = format!("{letter}{letter}");
            put_on_clipboard(vault, &word);
            model.clip = Clip::Word(word);
        }
        (Step::Paste, keys @ (Keys::Cell(_) | Keys::Selected(_))) => {
            if matches!(keys, Keys::Cell(_)) {
                vault.cx.dispatch_action(MoveToEnd);
            }
            match (&model.clip, keys) {
                (Clip::Cells(_), Keys::Cell(visit)) => paste_cells(vault, model, visit.at),
                (Clip::Cells(_), Keys::Selected(selected)) => paste_cells(vault, model, selected.0),
                (Clip::Word(word), Keys::Cell(visit)) => {
                    let word = word.clone();
                    act(vault, Paste);
                    model.change(|page| page.cells[visit.at.0][visit.at.1].push_str(&word));
                }
                (Clip::Word(word), Keys::Selected(selected)) if !word.is_empty() => {
                    let word = word.clone();
                    act(vault, Paste);
                    model.type_over(selected, &word);
                }
                // Nothing on the clipboard changes nothing.
                _ => act(vault, Paste),
            }
        }
        (Step::Outside(place, letter), _) => {
            vault
                .cx
                .dispatch_action(workspace::Save { save_intent: None });
            let note = written_elsewhere(&note_text(vault), model.page(), place, letter);
            vault.write(&model.file, &note).await;
            draw(vault);
            let page = Page::read(&note).ok_or("another program broke the table")?;
            let before = model.page().clone();
            model.write(page, true);
            match &mut model.keys {
                // Saving by hand ends what Escape can take back.
                Keys::Cell(visit) => {
                    let (row, column) = visit.at;
                    let page = if place == Place::Cell(row, column) {
                        &model.history[model.now].0
                    } else {
                        &before
                    };
                    visit.was = page.cells[row][column].clone();
                }
                Keys::Selected(_) | Keys::Unit(_) => model.keys = Keys::Note,
                Keys::Note | Keys::Somewhere => {}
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

/// The words of all cells, the alignments and the text around the table are the model's, the page
/// is drawn down to the last line, and the keys are in a cell or not, and a row or column selected
/// or not, as the model has it.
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
    let has_unit = vault.cx.debug_bounds("mdlp-unit-delete").is_some();
    if note_has_keys == matches!(keys, Keys::Cell(_) | Keys::Somewhere)
        || has_unit != matches!(keys, Keys::Unit(_))
    {
        return Err(format!(
            "the keys are not as {keys:?}: in the note {note_has_keys}, a unit {has_unit}"
        ));
    }
    Ok(())
}

/// Closes the note that is open and opens a new one from the disk. The window stays for all runs:
/// setting the app up again for each would pile up what it listens with.
async fn fresh_note(vault: &mut Vault<'_>) -> String {
    let file = format!("{}.md", vault.editor.entity_id());
    vault.write(&file, NOTE).await;
    put_on_clipboard(vault, "");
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

/// Takes the steps, and writes into each the rows and columns it took. After a failure no step
/// is left behind the one that failed.
async fn run(vault: &mut Vault<'_>, steps: &mut Vec<Step>) -> Result<(), String> {
    let mut model = Model {
        history: vec![(Page::read(NOTE).expect("a table"), false)],
        now: 0,
        keys: Keys::Note,
        clip: Clip::Word(String::new()),
        file: fresh_note(vault).await,
    };
    for index in 0..steps.len() {
        let next = steps[index].fitted(model.page());
        steps[index] = next;
        let done = step(vault, &mut model, next).await;
        if let Err(why) = done.and_then(|()| check(vault, model.page(), &model.keys)) {
            steps.truncate(index + 1);
            return Err(format!("step {index}, {next:?}: {why}"));
        }
    }
    all_back_and_on(vault, &model)
}

/// Back to the start and on to the end, each way first from a cell as far as that goes, which is
/// up to what another program wrote, and then from the note.
fn all_back_and_on(vault: &mut Vault, model: &Model) -> Result<(), String> {
    let pages = model.history.len();
    let is_written = |index: &usize| model.history[*index].1;
    let back = (1..=model.now).rev().find(is_written).unwrap_or(0);
    let on = (1..pages)
        .find(is_written)
        .map_or(pages - 1, |index| index - 1);
    #[rustfmt::skip]
    let ways = [(true, Keys::Somewhere, back), (true, Keys::Note, 0),
        (false, Keys::Somewhere, on), (false, Keys::Note, pages - 1)];
    let mut at = model.now;
    for (is_back, keys, end) in ways {
        let from_a_cell = matches!(keys, Keys::Somewhere);
        if from_a_cell {
            click(vault, CELLS[0][0]);
        } else {
            leave(vault);
        }
        let failed = |why| format!("all steps, back {is_back}, keys {keys:?}: {why}");
        // Exactly as many as there are edits, and one more does nothing.
        for times in [at.abs_diff(end), 1] {
            for _ in 0..times {
                if is_back {
                    vault.cx.dispatch_action(Undo);
                } else {
                    vault.cx.dispatch_action(Redo);
                }
                // A step can open another cell, which has to be drawn to take the next.
                if from_a_cell {
                    vault.cx.update(|window, cx| window.draw(cx).clear(cx));
                }
            }
            draw(vault);
            check(vault, &model.history[end].0, &keys).map_err(failed)?;
        }
        at = end;
        if end == 0 && note_text(vault) != NOTE {
            return Err(failed("not the first note, letter by letter".into()));
        }
    }
    Ok(())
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
            match run(vault, &mut fewer).await {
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
    // Three frames a draw would make this run twice as long.
    FRAMES.set(1);
    // Rows that once left a step to undo which showed nothing. The last one pastes in an open
    // cell, and the cells have to be selected all the same.
    let cells = Step::Drag((1, 0), (2, 0));
    let paste_again = [Step::Copy, Step::Click(1, 0), Step::Paste, Step::Type('i')];
    for mut steps in [
        vec![cells, Step::Backspace, Step::Backspace],
        vec![cells, Step::Backspace, Step::Type('s')],
        [vec![cells], paste_again.to_vec()].concat(),
        // A row that was added is written with other blanks than an emptied cell.
        vec![Step::AddRow, Step::Drag((3, 0), (3, 1)), Step::Backspace],
    ] {
        if let Err(why) = run(&mut vault, &mut steps).await {
            panic!("{steps:?}\n{why}");
        }
    }
    for seed in first..first + runs {
        eprintln!("seed {seed}");
        let mut steps = any_steps(&mut StdRng::seed_from_u64(seed));
        if let Err(why) = run(&mut vault, &mut steps).await {
            let (steps, why) = fewest(&mut vault, steps, why).await;
            panic!("seed {seed}, {steps:?}\n{why}");
        }
    }
}
