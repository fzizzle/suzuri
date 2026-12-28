//! A key may change only the words at the visible cursor.
use super::*;
use Place::*;
use gpui::MouseButton::{Left, Right};

const NOTE: &str = r"---
title: Rods
---

# Rods

A rod is long.

$$
\begin{aligned}
q &= k T \\
  &= 4
\end{aligned}
$$

| a | b |
| --- | --- |
| 1 | 2 |

## Question 1

State the law.

### Answer

It is $q = k T$ of course.

### Step 1: The strain

Each part stretches alike:

$$
\varepsilon = \frac{u}{L}
$$

### Step 2: The force

The law gives it:

$$
N = E A \varepsilon
$$

";

const TABLE: &str = "| a | b |\n| --- | --- |\n| 1 | 2 |\n| 3 | 4 |";
const FORMULA: &str = "$$\n\\begin{aligned}\nq &= k T \\\\\n  &= 4\n\\end{aligned}\n$$";

#[derive(Clone, Copy, PartialEq, Debug)]
enum Place {
    Reading,
    CoveredWriting,
    CoveredReading,
    Worked,
    WorkedWriting,
    Lifted,
    Stand,
    Exam,
    Question,
    Later,
    Line,
    Cell,
    Value,
    Formula,
    Paper,
    Cells,
    Row,
    Menu,
    Tick,
    Fold,
    Deleted,
    CellMenu,
    FormulaGrip,
    FormulaCell,
    FormulaValue,
    FormulaName,
    BelowTable,
    BelowProperties,
    Tall,
}

impl Place {
    fn starts_in_formula(self) -> bool {
        matches!(
            self,
            Tick | Fold
                | Deleted
                | CellMenu
                | FormulaGrip
                | FormulaCell
                | FormulaValue
                | FormulaName
                | Formula
        )
    }

    fn note(self) -> String {
        match self {
            Cells | Row | Menu | Cell | Value => {
                format!("---\ntitle: Rods\n---\n\n- one\n  - two\n\n{TABLE}\n\nEnd.\n")
            }
            Tick | Fold | Deleted | CellMenu | FormulaGrip | FormulaCell | FormulaValue
            | FormulaName | Formula => format!(
                "---\ntitle: Rods\n---\n\n{FORMULA}\n\n- [ ] check\n\n> [!note]+ Example\n> Try this\n\n{TABLE}\n\nEnd.\n"
            ),
            BelowTable => format!("Top.\n\n{TABLE}\nEnd.\n"),
            BelowProperties => "---\ntitle: Rods\n---\n# Heading\n".into(),
            Tall => format!("Top.\n\n{TABLE}{}\n\nEnd.\n", "\n| 5 | 6 |".repeat(30)),
            _ => format!("{NOTE}{}", many_lines()),
        }
    }

    fn enter(self, desk: &mut Desk, note: &str) {
        let at = if self.starts_in_formula() {
            note.find("&= k").unwrap() + 4
        } else if let Some(at) = note.find("  - two") {
            at + 5
        } else {
            note.find("rod is").unwrap_or(0)
        };
        if at != 0 {
            desk.select(&[at..at]);
        }
        if self.starts_in_formula() {
            desk.settle(700);
            desk.settle(700);
            assert!(desk.cx.debug_bounds("open-row").is_some());
        }
        let read = |desk: &mut Desk| desk.trigger(ToggleReadingMode);
        let key = |desk: &mut Desk, key| {
            desk.one_key(key);
            desk.settle(500);
        };
        let menu = |desk: &mut Desk, at| {
            desk.cx.simulate_mouse_down(at, Right, Default::default());
            desk.cx.simulate_mouse_up(at, Right, Default::default());
            desk.settle(300);
            assert!(
                desk.editor
                    .read_with(&desk.cx, |editor, _| editor.has_mouse_context_menu())
            );
        };
        match self {
            Reading => read(desk),
            CoveredWriting | CoveredReading | Worked | WorkedWriting | Lifted => {
                if !matches!(self, CoveredWriting | WorkedWriting) {
                    read(desk);
                }
                key(desk, "f7");
                if matches!(self, Worked | WorkedWriting | Lifted) {
                    key(desk, "q");
                }
                if self == Lifted {
                    key(desk, "escape");
                }
            }
            Stand => {
                read(desk);
                key(desk, "f9");
            }
            Exam => {
                read(desk);
                desk.trigger(suzuri_clock::AnExam);
                key(desk, "enter");
                desk.settle(600);
            }
            Question => {
                read(desk);
                key(desk, "?");
                key(desk, "b");
            }
            Later => {
                key(desk, "shift-f7");
                desk.cx.simulate_input("why");
            }
            Line => {
                key(desk, "ctrl-p");
                desk.settle(600);
            }
            Paper => {
                read(desk);
                desk.trigger(suzuri_paper::CoverThisStep);
            }
            Cell | FormulaCell => desk.press_field("mdlp-cell-0-0"),
            Value | FormulaValue => desk.press_field("mdlp-property-field-0"),
            FormulaName => desk.press_field("mdlp-add-property"),
            Formula => (),
            Cells => {
                let from = desk.cx.debug_bounds("mdlp-cell-0-0").unwrap().center();
                let to = desk.cx.debug_bounds("mdlp-cell-1-1").unwrap().center();
                desk.cx.simulate_mouse_down(from, Left, Default::default());
                desk.settle(150);
                desk.cx.simulate_mouse_move(to, Left, Default::default());
                desk.cx.simulate_mouse_up(to, Left, Default::default());
                desk.settle(150);
                desk.one_key("ctrl-c");
                assert_eq!(desk.seen().clipboard.as_deref(), Some("1\t2\n3\t4"));
                desk.cx.update(|_, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string("pasted".into()))
                });
            }
            Row | FormulaGrip | Deleted => {
                desk.press_field("mdlp-row-handle-1");
                assert!(desk.cx.debug_bounds("mdlp-unit-delete").is_some());
                if self == Deleted {
                    desk.press_field("mdlp-unit-delete");
                }
            }
            Menu => {
                let at = on_words("two", desk);
                menu(desk, at);
            }
            CellMenu => {
                let at = desk.cx.debug_bounds("mdlp-cell-0-0").unwrap().center();
                menu(desk, at);
                key(desk, "escape");
            }
            Tick => desk.press_field("mdlp-task-open"),
            Fold => {
                let before = desk
                    .cx
                    .debug_bounds("mdlp-callout-Example")
                    .unwrap()
                    .size
                    .height;
                desk.press_field("mdlp-callout-title-Example");
                assert!(
                    desk.cx
                        .debug_bounds("mdlp-callout-Example")
                        .unwrap()
                        .size
                        .height
                        < before
                );
            }
            BelowTable | BelowProperties | Tall => {
                desk.press_field(if self == BelowProperties {
                    "mdlp-property-field-0"
                } else {
                    "mdlp-cell-0-0"
                });
                assert!(desk.focused_input().is_some());
                if self == Tall {
                    let bottom = desk
                        .editor
                        .read_with(&desk.cx, |editor, _| editor.last_bounds().unwrap().bottom());
                    assert!(
                        desk.cx
                            .debug_bounds("mdlp-cell-31-0")
                            .is_none_or(|cell| cell.bottom() > bottom)
                    );
                }
                key(desk, "enter");
            }
        }
    }
}

mod each_key_acts_in_sight_or_not_at_all {
    use super::*;
    macro_rules! places {
        ($($name:ident: $place:ident),* $(,)?) => {$(
            #[gpui::test]
            async fn $name(cx: &mut TestAppContext) { check($place,cx).await; }
        )*}
    }
    places! {
        reading: Reading, covered_writing: CoveredWriting, covered_reading: CoveredReading,
        a_worked_line: Worked, a_worked_line_while_writing: WorkedWriting, a_lifted_sheet: Lifted,
        the_stand: Stand, an_exam: Exam, a_question: Question, a_question_for_later: Later,
        the_line: Line, a_cell: Cell, a_property: Value, an_open_row: Formula, a_step_under_paper: Paper,
        selected_cells: Cells, a_selected_row: Row, a_row_from_a_formula: FormulaGrip, an_open_menu: Menu, after_a_tick: Tick,
        after_a_fold: Fold, after_deleting_a_row: Deleted, after_a_cell_menu: CellMenu,
        from_a_formula_to_a_cell: FormulaCell, from_a_formula_to_a_value: FormulaValue,
        from_a_formula_to_a_name: FormulaName, text_below_a_table: BelowTable,
        a_heading_below_properties: BelowProperties, below_a_tall_table: Tall,
    }
}

impl Place {
    fn check_start(self, note: &str, before: &Seen) {
        let expected = match self {
            Deleted => note.replace("| 3 | 4 |\n", ""),
            Tick => note.replace("[ ]", "[x]"),
            _ => note.to_string(),
        };
        assert_eq!(before.text, expected, "{self:?}");
        let field = match self {
            Cell | FormulaCell => Some("1"),
            Value | FormulaValue => Some("Rods"),
            FormulaName | Line => Some(""),
            Worked | WorkedWriting => Some("q"),
            Later => Some("why"),
            _ => None,
        };
        if let Some(text) = field {
            assert_eq!(
                before.field.as_ref().map(|(s, _)| s.as_str()),
                Some(text),
                "{self:?}"
            );
        }
        if matches!(
            self,
            CoveredWriting | CoveredReading | Worked | WorkedWriting
        ) {
            assert!(before.covered.is_some());
        }
    }

    // Only the keys of a one-line field can write in it. The others have
    // nothing to indent or move. Even a field without a selection can be cut.
    fn should_act(self, key: &str) -> bool {
        let line = LINE_KEYS.contains(&key) || key == "ctrl-alt-1";
        if key == "ctrl-b" {
            return false;
        } // The test window has no left dock.
        match self {
            Cell | FormulaCell => {
                (!line || key == "ctrl-]")
                    && !matches!(
                        key,
                        "delete" | "end" | "pagedown" | "ctrl-end" | "ctrl-z" | "ctrl-y"
                    )
            }
            Value | FormulaValue => {
                !line && !matches!(key, "delete" | "right" | "end" | "ctrl-z" | "ctrl-y")
            }
            FormulaName => {
                !line
                    && !matches!(
                        key,
                        "backspace"
                            | "delete"
                            | "left"
                            | "right"
                            | "home"
                            | "end"
                            | "ctrl-z"
                            | "ctrl-y"
                            | "ctrl-a"
                            | "ctrl-shift-k"
                    )
            }
            Worked | WorkedWriting => {
                !line
                    && !matches!(
                        key,
                        "tab" | "shift-tab" | "delete" | "right" | "end" | "ctrl-y"
                    )
            }
            Later => {
                !line
                    && !matches!(
                        key,
                        "delete"
                            | "right"
                            | "up"
                            | "down"
                            | "end"
                            | "pageup"
                            | "pagedown"
                            | "ctrl-home"
                            | "ctrl-end"
                            | "ctrl-y"
                            | "ctrl-f"
                    )
            }
            Line => matches!(
                key,
                "space" | "q" | "escape" | "ctrl-c" | "ctrl-x" | "ctrl-v"
            ),
            CoveredWriting => true,
            Formula => !matches!(key, "ctrl-z" | "ctrl-y" | "ctrl-[" | "alt-b" | "ctrl-i"),
            Question => {
                KEYS.contains(&key)
                    && !matches!(
                        key,
                        "tab" | "shift-tab" | "space" | "left" | "right" | "ctrl-y" | "ctrl-c"
                    )
            }
            // On paper some keys act only in a layer. The page itself still
            // moves, can be searched and selected, and Escape puts paper away.
            Reading | Lifted | Stand | Paper => {
                matches!(
                    key,
                    "down" | "end" | "pagedown" | "ctrl-end" | "ctrl-a" | "ctrl-f"
                ) || (self == Lifted && key == "tab")
                    || (matches!(self, Stand | Paper) && key == "escape")
            }
            CoveredReading => matches!(key, "down" | "escape" | "ctrl-a" | "ctrl-f" | "q"),
            Exam => matches!(key, "ctrl-a" | "ctrl-f"),
            Cells | Row | FormulaGrip => key == "ctrl-c",
            BelowTable | BelowProperties | Tall | Deleted | CellMenu => {
                matches!(key, "enter" | "q" | "space" | "ctrl-v")
            }
            Menu | Tick | Fold => false,
        }
    }

    fn beside(self, note: &str, text: &str) -> String {
        match self {
            BelowProperties => note.replace("---\n#", &format!("---\n{text}\n\n#")),
            BelowTable => note.replace("|\nEnd.", &format!("|\n\n{text}\n\nEnd.")),
            _ => note.replace("\n\nEnd.", &format!("\n\n{text}\n\nEnd.")),
        }
    }

    fn next(self, note: &str, before: &Seen) -> String {
        match self {
            Cell | FormulaCell | Cells | Row | FormulaGrip | CellMenu | Deleted | BelowTable
            | Tall | BelowProperties => self.beside(note, "z"),
            Value | FormulaValue | FormulaName => note.replacen("\n---\n\n", "\n---\nz\n", 1),
            Formula | Tick | Fold => {
                note.replace(&format!("{FORMULA}\n"), &format!("{FORMULA}\nz"))
            }
            CoveredWriting | WorkedWriting | Later | Line | Menu => {
                let mut text = note.to_owned();
                text.insert(before.selections[0].start, 'z');
                text
            }
            Reading | CoveredReading | Worked | Lifted | Stand | Exam | Paper | Question => {
                note.into()
            }
        }
    }

    fn expected(self, key: &str, original: &str, before: &Seen) -> String {
        let note = before.text.as_str();
        let same = || note.to_string();
        let typed = match key {
            "space" => " ",
            "q" => "q",
            "ctrl-v" => "pasted",
            _ => "",
        };
        let clear = matches!(key, "ctrl-x" | "ctrl-shift-k");
        if key == "next" {
            return self.next(note, before);
        }
        match self {
            Cell | FormulaCell => {
                let cell = if clear || key == "backspace" {
                    String::new()
                } else {
                    format!("1{}", typed.trim())
                };
                note.replace("| 1 |", &format!("| {cell} |"))
            }
            Value | FormulaValue => {
                let value = if clear {
                    String::new()
                } else if key == "backspace" {
                    " Rod".into()
                } else {
                    format!(" Rods{}", typed.trim())
                };
                note.replacen("title: Rods", &format!("title:{value}"), 1)
            }
            FormulaName if !typed.trim().is_empty() => {
                note.replace("title: Rods\n", &format!("title: Rods\n{typed}: \n"))
            }
            Cells if !typed.is_empty() || matches!(key, "backspace" | "delete" | "ctrl-x") => note
                .replace(
                    "| 1 | 2 |\n| 3 | 4 |",
                    &format!("| {} |  |\n|  |  |", typed.trim()),
                ),
            Row | FormulaGrip if matches!(key, "backspace" | "delete" | "ctrl-x") => {
                note.replace("| 3 | 4 |\n", "")
            }
            Tick | Deleted if key == "ctrl-z" => original.into(),
            Tall | Deleted | CellMenu if key == "space" => note.replace("\n\nEnd.", "\n \nEnd."),
            BelowProperties | BelowTable | Tall | Deleted | CellMenu if !typed.is_empty() => {
                self.beside(note, typed)
            }
            BelowProperties | BelowTable | Tall | Deleted | CellMenu if key == "enter" => {
                let mut text = same();
                text.insert(before.selections[0].start, '\n');
                text
            }
            // Enter has scrolled the line below even the tall table into view.
            Tall | Deleted | CellMenu if key == "backspace" => note.replace("\n\nEnd.", "\nEnd."),
            Tall | Deleted | CellMenu => match key {
                "tab" | "ctrl-]" => note.replace("\n\nEnd.", "\n  \nEnd."),
                "delete" | "ctrl-x" | "ctrl-shift-k" => note.replace("\n\nEnd.", "\nEnd."),
                "alt-up" => note
                    .replace("\n| a | b |", "\n\n| a | b |")
                    .replace("\n\nEnd.", "\nEnd."),
                "alt-down" => note.replace("\n\nEnd.", "\nEnd.\n"),
                "alt-b" => note.replace("\n\nEnd.", "\n****\nEnd."),
                "ctrl-i" => note.replace("\n\nEnd.", "\n**\nEnd."),
                "ctrl-alt-1" => note.replace("\n\nEnd.", "\n# \nEnd."),
                _ => same(),
            },
            Formula => {
                let row = "q &= k T \\\\\n";
                match key {
                    "alt-up" => note.replace(&format!("\n{FORMULA}"), &format!("{FORMULA}\n")),
                    "alt-down" => note.replace(&format!("{FORMULA}\n"), &format!("\n{FORMULA}")),
                    "enter" => note.replace(row, &format!("{row}{}", &row[2..])),
                    "backspace" => note.replace("k T", " T"),
                    "delete" => note.replace("k T", "kT"),
                    "ctrl-x" | "ctrl-shift-k" => note.replace(row, ""),
                    "ctrl-]" => note.replace(row, &format!("  {row}")),
                    "ctrl-alt-1" => note.replace(row, &format!("# {row}")),
                    _ => note.replace("k T", &format!("k{typed} T")),
                }
            }
            // The first menu item is Cut. A right click chose the end of "two".
            Menu => match key {
                "enter" | "ctrl-x" | "ctrl-shift-k" => note.replace("  - two\n", ""),
                "backspace" => note.replace("two", "tw"),
                "delete" => note.replace("two\n", "two"),
                "ctrl-v" => note.replace("two", "twopasted"),
                "alt-up" => note.replace("- one\n  - two", "  - two\n- one"),
                "alt-down" => note.replace("  - two\n", "\n  - two"),
                "ctrl-[" => note.replace("  - two", "- two"),
                "ctrl-]" => note.replace("  - two", "    - two"),
                "alt-b" => note.replace("two", "**two**"),
                "ctrl-i" => note.replace("two", "*two*"),
                "ctrl-alt-1" => note.replace("  - two", "#   - two"),
                _ => same(),
            },
            CoveredWriting => match key {
                "q" => same(), // The first letter opens the worked line.
                "tab" => note.replace("A rod", "A   rod"),
                "enter" => note.replace("A rod", "A \nrod"),
                "backspace" => note.replace("A rod", "Arod"),
                "delete" => note.replace("A rod", "A od"),
                "ctrl-x" | "ctrl-shift-k" => note.replace("A rod is long.\n", ""),
                "alt-up" => note.replace("\nA rod is long.", "A rod is long.\n"),
                "alt-down" => note.replace("A rod is long.\n", "\nA rod is long."),
                "ctrl-]" => note.replace("A rod", "  A rod"),
                "alt-b" => note.replace("rod", "**rod**"),
                "ctrl-i" => note.replace("rod", "*rod*"),
                "ctrl-alt-1" => note.replace("A rod", "# A rod"),
                _ => note.replace("A rod", &format!("A {typed}rod")),
            },
            _ => same(),
        }
    }
}

fn with_steady_cursor(cx: &mut TestAppContext) {
    init(false, cx);
    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| settings.editor.cursor_blink = Some(false))
        })
    });
}

#[gpui::test]
async fn backspace_first_shows_the_line_out_of_sight_below_a_tall_table(cx: &mut TestAppContext) {
    with_steady_cursor(cx);
    let note = Tall.note();
    let mut desk = open_in(&note, "tall.md", cx, Desk::settle).await;
    Tall.enter(&mut desk, &note);
    desk.cx.simulate_event(gpui::ScrollEvent {
        position: gpui::point(px(600.), px(400.)),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(5000.))),
        ..Default::default()
    });
    let before = desk.see();
    assert_eq!(before.selections[0].start, note.find("\nEnd.").unwrap());
    assert_eq!(desk.cx.update(|window, cx| next::cursors(window, cx)), 0);
    desk.one_key("backspace");
    let shown = desk.see();
    assert_eq!(shown.text, note);
    assert_eq!(shown.selections, before.selections);
    assert_eq!(desk.cx.update(|window, cx| next::cursors(window, cx)), 1);
    desk.one_key("backspace");
    assert_eq!(desk.see().text, note.replace("\n\nEnd.", "\nEnd."));
}

async fn check(place: Place, cx: &mut TestAppContext) {
    with_steady_cursor(cx);
    let note = place.note();
    let mut previous: Option<Desk> = None;
    let mut first = None;
    let mut faults = vec![];
    for &key in
        KEYS.iter()
            .chain(LINE_KEYS)
            .chain(&["ctrl-b", "ctrl-alt-1", "ctrl-shift-k", "q", "next"])
    {
        // The app also remembers the sheet and cursor by path between windows.
        let mut desk = if let Some(desk) = previous.take() {
            desk
        } else {
            let mut desk = open_in(&note, &format!("key-{key}.md"), cx, Desk::settle).await;
            place.enter(&mut desk, &note);
            desk
        };
        let before = desk.see();
        if place == Tall && key == "backspace" {
            assert_eq!(before.selections[0].start, note.find("\nEnd.").unwrap());
            assert_eq!(desk.cx.update(|window, cx| next::cursors(window, cx)), 1);
        }
        if matches!(place, Deleted | CellMenu) {
            assert_eq!(
                before.selections[0].start,
                before.text.find("\nEnd.").unwrap()
            );
            assert!(desk.editor.read_with(&desk.cx, |editor, cx| {
                workspace::Item::pixel_position_of_cursor(editor, cx).is_some()
            }));
        }
        if first.is_none()
            && matches!(
                place,
                Reading
                    | Cells
                    | Row
                    | Tick
                    | Fold
                    | FormulaGrip
                    | Deleted
                    | CellMenu
                    | FormulaCell
                    | FormulaValue
                    | FormulaName
            )
        {
            let count = desk.cx.update(|window, cx| next::cursors(window, cx));
            let shown = matches!(
                place,
                Deleted | CellMenu | FormulaCell | FormulaValue | FormulaName
            );
            assert_eq!(count, usize::from(shown), "{place:?}");
        }
        // In the drawing a single cursor runs through both rows. Other
        // narrow strokes of the same colour are part of the formula.
        if first.is_none() && place.starts_in_formula() {
            let drawing = desk.cx.debug_bounds("open-row-caret");
            let source = desk.cx.debug_bounds("open-row-source-caret");
            assert_eq!(drawing.is_some(), place == Formula, "{place:?}");
            assert_eq!(source.is_some(), place == Formula, "{place:?}");
        }
        place.check_start(&note, &before);
        assert_eq!(
            &before,
            first.get_or_insert_with(|| before.clone()),
            "{place:?} {key}"
        );
        if key == "next" {
            for _ in 0..3 {
                desk.one_key("escape");
                desk.settle(300);
            }
            desk.one_key("z");
        } else {
            desk.one_key(key);
        }
        let after = desk.see();
        let expected = place.expected(key, &note, &before);
        let moved = matches!(place, Tick | Fold | FormulaGrip)
            && matches!(key, "tab" | "shift-tab")
            && after.selections != before.selections;
        if expected != after.text || moved || place.should_act(key) && after == before {
            faults.push(format!(
                "{key} moved {moved}, idle {}, expected {expected:?}, saw {:?}",
                after == before,
                after.text
            ));
        }
        if place == FormulaGrip && matches!(key, "backspace" | "delete" | "ctrl-x") {
            desk.one_key("z");
            let wanted = place.beside(&expected, "z");
            let text = desk.see().text;
            if text != wanted {
                faults.push(format!("{key} then z expected {wanted:?}, saw {text:?}"));
            }
        }
        // Escape can remove an outline without moving the note cursor.
        if after == before && key != "escape" {
            previous = Some(desk);
        } else {
            desk.cx.update(|window, _| window.remove_window());
        }
    }
    assert!(faults.is_empty(), "{place:?}\n{}", faults.join("\n"));
}

#[gpui::test]
async fn motion_after_a_tick_returns_the_keys_to_the_open_row(cx: &mut TestAppContext) {
    with_steady_cursor(cx);
    let note = Tick.note();
    for key in ["end", "right", "left"] {
        let mut desk = open_in(&note, &format!("row-{key}.md"), cx, Desk::settle).await;
        Formula.enter(&mut desk, &note);
        desk.one_key("end");
        desk.settle(300);
        desk.press_field("mdlp-task-open");
        desk.one_key(key);
        desk.settle(300);
        let after = desk.see();
        let mut wanted = after.text;
        assert!(wanted.contains("[x] check"));
        wanted.insert(after.selections[0].start, 'z');
        desk.one_key("z");
        assert_eq!(desk.see().text, wanted, "{key}");
        desk.cx.update(|window, _| window.remove_window());
    }

    let note = "Top\n\nForce $F = 6$ here.\n\n- [ ] check\n\nEnd\n";
    let mut desk = open(note, cx).await;
    let at = note.find('6').unwrap();
    desk.select(&[at..at]);
    desk.press_field("mdlp-task-open");
    desk.one_key("end");
    desk.one_key("z");
    assert_eq!(
        desk.look().text,
        note.replace("[ ]", "[x]").replace("here.", "here.z")
    );
}

// The label of a bookmark is a field of Zed's inside the note, with the keys of the note at Note.
#[gpui::test]
async fn a_field_in_the_note_keeps_commands_off_the_page(cx: &mut TestAppContext) {
    with_steady_cursor(cx);
    let note = "Here is a line.\n\nSecond line.\n\nEnd.\n\nLast.\n";
    let mut faults = vec![];
    for sheet in [false, true] {
        for command in [
            "markdown::ToggleBold",
            "markdown::ToggleHeading1",
            "editor::MoveLineDown",
            "editor::Undo",
            "editor::Indent",
            "editor::Backspace",
        ] {
            let mut desk = open_in(
                note,
                &format!("field-{sheet}-{}.md", command.rsplit("::").next().unwrap()),
                cx,
                Desk::settle,
            )
            .await;
            desk.select(&[3..3]);
            if sheet {
                desk.one_key("f7");
                desk.settle(300);
            }
            desk.editor.update_in(&mut desk.cx, |editor, window, cx| {
                let field = cx.new(|cx| Editor::single_line(window, cx));

                let at = editor
                    .buffer()
                    .read(cx)
                    .snapshot(cx)
                    .anchor_after(MultiBufferOffset(5));
                let focus = field.read(cx).focus_handle(cx);
                window.focus(&focus, cx);
                editor.insert_blocks(
                    [editor::display_map::BlockProperties {
                        placement: editor::display_map::BlockPlacement::Below(at),
                        height: Some(2),
                        style: editor::display_map::BlockStyle::Sticky,
                        render: std::sync::Arc::new(move |_| {
                            gpui::IntoElement::into_any_element(field.clone())
                        }),
                        priority: 0,
                    }],
                    Some(Autoscroll::fit()),
                    cx,
                );
                cx.notify();
            });
            desk.settle(300);
            desk.cx.simulate_input("why");
            desk.settle(300);
            let before = desk.see();
            let action = desk
                .cx
                .update(|_, cx| cx.build_action(command, None).unwrap());
            desk.cx
                .update(|window, cx| window.dispatch_action(action, cx));
            let after = desk.see();
            if !before.in_sight || !before.field.is_some_and(|(text, _)| text == "why") {
                faults.push(format!("{sheet} {command} not reached"));
            }
            if after.text != before.text || after.covered != before.covered {
                faults.push(format!("sheet {sheet} {command}"));
            }
            desk.cx.update(|window, _| window.remove_window());
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[gpui::test]
async fn cut_in_a_locked_table_copies_without_changing_the_note(cx: &mut TestAppContext) {
    with_steady_cursor(cx);
    for (place, copied) in [(Cells, "1\t2\n3\t4"), (Row, "3\t4")] {
        let note = place.note();
        let mut desk = open_in(&note, &format!("locked-{place:?}.md"), cx, Desk::settle).await;
        place.enter(&mut desk, &note);
        desk.editor.update(&mut desk.cx, |editor, cx| {
            editor.set_read_only(true);
            cx.notify();
        });
        desk.one_key("ctrl-x");
        let after = desk.see();
        assert_eq!(after.text, note, "{place:?}");
        assert_eq!(after.clipboard.as_deref(), Some(copied), "{place:?}");
        desk.cx.update(|window, _| window.remove_window());
    }
}

mod next;
