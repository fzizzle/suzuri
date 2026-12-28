//! The compiler catches every kind in OpenField. A new editor in another crate
//! still needs a review question: can its own words be lost? The line, the list
//! of notes, the clock prompt and voice input do not write note text.
mod actions;
mod added;
mod refused;

use super::fields::save_after_delay;
use super::*;
use Place::*;
use Way::*;
use actions::{act, next_letters};
use markdown_live_preview::{
    FieldKind::{self, *},
    open_kind,
};
use strum::{EnumIter, IntoEnumIterator as _};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Field(FieldKind),
    EmptyCell,
    NewRow,
    /// A field that is opened and left with nothing typed.
    Untouched(FieldKind),
    FormulaRow,
    CalloutTitle,
    Question,
    Evening,
}

#[derive(Clone, Copy)]
struct Case<'a> {
    note: &'a str,
    way: Way,
    place: Place,
    kind: FieldKind,
    selector: &'static str,
    old: &'static str,
    with_letter: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, EnumIter)]
enum Way {
    Click,
    UndoCell,
    AddFromMenu,
    MenuCopy,
    PasteCells,
    Plus,
    EraseBelow,
    FastLast,
    FastLong,
    FastAccent,
    FastUndo,
    FastBelow,
    HeadingBelow,
    TextBelow,
    ShortRow,
    F7Below,
    Last,
    ReadTwice,
    Ask,
    FocusAway,
    Line,
    MenuOnCell,
    MenuOnPicture,
    MenuOnWords,
    ListClick,
    ListValue,
    ListF7,
    ListF9,
    ListRead,
    ListTab,
    Separator,
    DuplicateColon,
    Hash,
    Dash,
    Unclosed,
    ListEnter,
    Colon,
    LateLock,
    Sheet,
    OtherSheet,
    OtherExam,
    OtherPaper,
    CloseWindow,
    Quit,
    DiskWords,
    DiskRow,
    DiskBlock,
    DiskBefore,
    DiskName,
    Exam,
    Read,
    Lock,
    FileLock,
    Source,
    OtherField,
    Tab,
    BackTab,
    Enter,
    Escape,
    CloseTab,
    Save,
    Blur,
    OtherWords,
    OtherWordsEscape,
    RemoveRow,
    RemoveBlock,
    Split,
    Duplicate,
}

impl Way {
    fn list(self) -> bool {
        matches!(
            self,
            ListClick | ListValue | ListF7 | ListF9 | ListRead | ListTab | ListEnter
        )
    }

    fn applies(self, place: Place) -> bool {
        if let Untouched(kind) = place {
            return matches!(
                self,
                Click
                    | OtherField
                    | MenuOnWords
                    | MenuOnCell
                    | Tab
                    | BackTab
                    | Enter
                    | Escape
                    | CloseTab
                    | CloseWindow
                    | Quit
                    | Save
                    | Blur
                    | Line
                    | ReadTwice
                    | Read
                    | Sheet
                    | Source
                    | Lock
                    | FileLock
                    | Exam
                    | OtherSheet
                    | OtherExam
                    | OtherPaper
                    | Split
            ) || (kind == Cell && matches!(self, Ask | FocusAway));
        }
        if matches!(place, Question | Evening) {
            return matches!(self, Escape | CloseTab | CloseWindow | Quit | Blur);
        }
        if matches!(place, FormulaRow | CalloutTitle) {
            return matches!(
                self,
                Save | Escape
                    | CloseTab
                    | CloseWindow
                    | Quit
                    | Blur
                    | Lock
                    | OtherSheet
                    | Source
                    | ReadTwice
                    | Line
                    | Sheet
            );
        }
        if place == NewRow {
            return matches!(
                self,
                Save | Enter
                    | Escape
                    | LateLock
                    | Lock
                    | OtherSheet
                    | OtherExam
                    | OtherPaper
                    | CloseTab
                    | CloseWindow
                    | Quit
                    | Blur
                    | OtherField
                    | DiskWords
            );
        }
        match self {
            Click => false,
            DiskName => place == Field(Value),
            OtherWordsEscape => matches!(place, Field(Cell) | EmptyCell | Field(Value)),
            DiskBefore | DiskWords | DiskRow | DiskBlock | OtherExam | OtherPaper | CloseWindow
            | Quit => true,
            EraseBelow => place == Field(Cell),
            ListClick | ListValue | ListF7 | ListF9 | ListRead | ListTab | ListEnter
            | Duplicate | Colon | DuplicateColon | Separator | Hash | Dash | Unclosed => {
                place == Field(Name)
            }
            Last | FastLast | FastLong | FastAccent | FastUndo | Ask | UndoCell | AddFromMenu
            | MenuCopy | PasteCells | Plus | FocusAway | ShortRow => {
                matches!(place, Field(Cell) | EmptyCell)
            }
            FastBelow | HeadingBelow | TextBelow | F7Below | ReadTwice | Line | MenuOnCell
            | MenuOnPicture | MenuOnWords | LateLock | Sheet | OtherSheet | Exam | Read | Lock
            | FileLock | Source | OtherField | Tab | BackTab | Enter | Escape | CloseTab | Save
            | Blur | OtherWords | RemoveRow | RemoveBlock | Split => true,
        }
    }
}

#[gpui::test]
async fn the_words_of_a_field_are_never_lost_in_a_cell(cx: &mut TestAppContext) {
    check_field(cx, Field(Cell)).await;
}

#[gpui::test]
async fn the_words_of_a_field_are_never_lost_in_an_empty_cell(cx: &mut TestAppContext) {
    check_field(cx, EmptyCell).await;
}

#[gpui::test]
async fn the_words_of_a_field_are_never_lost_in_a_property_value(cx: &mut TestAppContext) {
    check_field(cx, Field(Value)).await;
}

#[gpui::test]
async fn the_words_of_a_field_are_never_lost_in_a_new_property_name(cx: &mut TestAppContext) {
    check_field(cx, Field(Name)).await;
}

#[gpui::test]
async fn tab_in_properties_keeps_letters_typed_together_as_one_step(cx: &mut TestAppContext) {
    init(false, cx);
    let mut faults = vec![];
    let note = "---\nfirst: one\nready: true\nlast: two\n---\n# Start\n";
    let mut desk = open_note(note, cx, Desk::settle).await;
    desk.editor.update(&mut desk.cx, |editor, cx| {
        editor.buffer().update(cx, |buffer, cx| {
            buffer.set_group_interval(Duration::from_secs(5), cx)
        });
    });
    for (field, key, from, to) in [
        ("mdlp-property-field-0", "tab", "one", Some("two")),
        ("mdlp-property-field-2", "shift-tab", "two", Some("one")),
        ("mdlp-property-field-0", "shift-tab", "one", None),
        ("mdlp-property-field-2", "tab", "two", None),
        ("mdlp-add-property", "tab", "", Some("")),
        ("mdlp-add-property", "shift-tab", "", Some("two")),
    ] {
        desk.reset_field_note(note);
        desk.press_field(field);
        for press in ["end", "a", "b", key] {
            desk.one_key(press);
        }
        let after = desk.see();
        let wanted = if from.is_empty() {
            note.replace("two\n", "two\nab: \n")
        } else {
            note.replace(from, &format!("{from}ab"))
        };
        assert_eq!(after.text, wanted, "{field} {key}");
        let open = after.field.as_ref().map(|(text, _)| text.as_str());
        if open != to {
            faults.push(format!("{field} {key} reached {open:?}, wanted {to:?}"));
        }
        if to.is_none() {
            desk.one_key("z");
            assert_eq!(desk.see().text, wanted);
            let notices = desk.workspace.read_with(&desk.cx, |workspace, _| {
                workspace.notification_views().len()
            });
            if notices != 1 {
                faults.push(format!("{field} {key} then z: {notices} messages"));
            }
        }
        desk.one_key("ctrl-z");
        let undone = desk.see().text;
        if undone != note {
            faults.push(format!("{field} {key} Undo left {undone:?}"));
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[gpui::test]
async fn the_words_of_a_field_are_never_lost_in_a_new_row(cx: &mut TestAppContext) {
    check_field(cx, NewRow).await;
}

#[gpui::test]
async fn the_words_of_a_field_are_never_lost_in_an_untouched_cell(cx: &mut TestAppContext) {
    check_field(cx, Untouched(Cell)).await;
}

#[gpui::test]
async fn the_words_of_a_field_are_never_lost_in_an_untouched_property(cx: &mut TestAppContext) {
    check_field(cx, Untouched(Value)).await;
}

fn ways(place: Place) -> impl Iterator<Item = Way> {
    Way::iter().filter(move |way| way.applies(place))
}

#[gpui::test]
async fn the_words_of_a_field_are_never_lost_in_a_formula_row(cx: &mut TestAppContext) {
    check_field(cx, FormulaRow).await;
}

#[gpui::test]
async fn the_words_of_a_field_are_never_lost_in_a_callout_title(cx: &mut TestAppContext) {
    check_field(cx, CalloutTitle).await;
}

#[gpui::test]
async fn the_words_of_a_field_are_never_lost_in_a_question(cx: &mut TestAppContext) {
    check_field(cx, Question).await;
}

#[gpui::test]
async fn the_words_of_a_field_are_never_lost_in_the_evening(cx: &mut TestAppContext) {
    check_field(cx, Evening).await;
}

fn field_case(kind: FieldKind) -> (&'static str, &'static str, &'static str) {
    match kind {
        Cell => ("mdlp-cell-0-0", "| 1 |", "| 1j |"),
        Value => ("mdlp-property-field-0", "Rods", "Rodsj"),
        Name => ("mdlp-add-property", "Rods\n", "Rods\nj: \n"),
    }
}

/// Check the whole file, including the two letters after the interruption.
async fn check_field(cx: &mut TestAppContext, place: Place) {
    save_after_delay(cx);
    let (kind, selector, old, with_letter) = match place {
        Field(kind) => {
            let (selector, old, with_letter) = field_case(kind);
            (kind, selector, old, with_letter)
        }
        NewRow => (Cell, "mdlp-add-row", "|   | 3 |", "|   | 3 |\n| j |   |"),
        EmptyCell => (Cell, "mdlp-cell-1-0", "|   |", "| j |"),
        FormulaRow => return check_cursor(cx, place, "Top.\n\n$$\nF = 6\n$$\n\nEnd.\n", "6").await,
        CalloutTitle => {
            return check_cursor(
                cx,
                place,
                "Top.\n\n> [!note] Title\n> Body.\n\nEnd.\n",
                "Title",
            )
            .await;
        }
        Question | Evening => return check_draft(cx, place).await,
        Untouched(kind) => return check_untouched(cx, kind).await,
    };
    let cell = kind == Cell;
    let name = kind == Name;
    let mut faults = vec![];
    let mut previous: Option<Desk> = None;
    for way in ways(place) {
        let off_screen =
            cell && place != NewRow && matches!(way, Ask | FocusAway | Line | Enter | Escape);
        let source = note_for(way, off_screen);
        let note = source.as_str();
        let case = Case {
            place,
            kind,
            selector,
            old,
            with_letter,
            note,
            way,
        };
        let mut desk = if let Some(mut desk) = previous.take() {
            desk.reset_field_note(note);
            desk
        } else {
            open_note(note, cx, Desk::settle).await
        };
        let mut other = if matches!(way, OtherSheet | OtherExam | OtherPaper | FocusAway) {
            Some(split(&mut desk))
        } else {
            None
        };
        if matches!(way, F7Below | EraseBelow) {
            desk.one_key("ctrl-end");
            desk.frame();
        } else if way == FastLong {
            // Centre the table so the bottom cell can be clicked too.
            let table = note.find("| a |").expect("the last table");
            desk.select(&[table..table]);
        }
        desk.press_field(if way == EraseBelow {
            "mdlp-cell-36-0"
        } else {
            selector
        });
        let mut expected = note.replacen(old, with_letter, 1);
        if way == DiskBefore {
            let (before, after) = match kind {
                Name => ("Rods\n", "Rods\ncolour: red\n"),
                Value => ("Rods", "fresh"),
                Cell => (old, "| fresh |"),
            };
            let outside = note.replacen(before, after, 1);
            on_the_disk(&mut desk, &outside).await;
            expected = match kind {
                Name => outside.replace("colour: red\n", "colour: red\nj: \n"),
                Cell | Value => outside.replace("fresh", "freshj"),
            };
        }
        desk.one_key("end");
        desk.one_key("j");
        assert_eq!(
            desk.editor
                .read_with(&desk.cx, |editor, cx| editor.text(cx)),
            expected,
            "{way:?} {place:?}"
        );
        if let Some(other) = &mut other
            && desk
                .cx
                .update(|window, cx| other.read(cx).focus_handle(cx).contains_focused(window, cx))
        {
            std::mem::swap(other, &mut desk.editor);
        }
        assert_eq!(
            desk.editor
                .read_with(&desk.cx, |editor, _| open_kind(editor)),
            Some(kind),
            "{place:?} {way:?}"
        );
        let scroll = off_screen.then(|| desk.see().scroll);
        act(&mut desk, case, &mut expected, other, scroll, &mut faults).await;
        if matches!(way, Escape | EraseBelow) {
            expected = if place == NewRow {
                note.replace(old, "|   | 3 |\n|   |   |")
            } else {
                note.into()
            };
        }
        let before = desk.see();
        if matches!(way, HeadingBelow | TextBelow | ShortRow) {
            assert_eq!(
                before.text, expected,
                "{place:?} {way:?}: leaving alone changed the note"
            );
        }
        if let Some(scroll) = scroll {
            let moves = matches!(way, Enter | Escape);
            if (before.scroll != scroll) != moves {
                faults.push(format!(
                    "{place:?} {way:?}: scroll {scroll} to {}",
                    before.scroll
                ));
            }
        }
        let open = before.field.as_ref().map(|(words, _)| words.as_str());
        next_letters(&mut desk, place, way, scroll, &mut expected, &mut faults);
        let seen = desk.see();
        let here = seen.field.as_ref().map(|(words, _)| words.as_str());
        let wanted = after(case, &expected);
        match way {
            CloseTab => {
                assert!(desk.workspace.read_with(&desk.cx, |workspace, cx| {
                    workspace.active_item(cx).is_none()
                }));
            }
            Lock | FileLock | Exam | Read => {
                assert!(
                    desk.editor
                        .read_with(&desk.cx, |editor, cx| editor.read_only(cx)),
                    "{place:?} {way:?}"
                );
            }
            _ => {}
        }
        // The locked file cannot be saved until the lock is lifted.
        if way == FileLock {
            desk.editor.update(&mut desk.cx, |editor, cx| {
                let buffer = editor.buffer().read(cx).as_singleton().unwrap();
                buffer.update(cx, |buffer, cx| {
                    buffer.set_capability(language::Capability::ReadWrite, cx)
                });
            });
            desk.one_key("ctrl-s");
        }
        if way == Lock {
            desk.editor.update(&mut desk.cx, |editor, cx| {
                editor.set_read_only(false);
                cx.notify();
            });
            desk.one_key("ctrl-s");
        }
        desk.cx
            .executor()
            .advance_clock(Duration::from_millis(1800));
        desk.cx.run_until_parked();
        let saved = file(&desk.fs).await;
        let filed = |text: &str| text.replace(": \n", ":\n");
        let visible = here.is_some_and(|text| text.contains("zx"));
        if filed(&wanted) != filed(&seen.text)
            || filed(&saved) != filed(&seen.text)
            || (visible && !seen.text.contains("zx"))
            || (matches!(way, ListEnter | ListTab) && open != Some("tags"))
            // A sheet treats the properties and the first paragraph as one piece.
            || (way == Sheet && before.covered != Some(if cell { 11 } else if name { 7 } else { 6 }))
            || (matches!(way, Lock | FileLock | Sheet | Read)
                && open.is_some_and(|text| text != before.text))
        {
            faults.push(format!(
                "{place:?} {way:?}: {:?} {:?} -> {:?}, saved {}",
                before.selections,
                before.covered,
                seen.text,
                filed(&saved) == filed(&seen.text)
            ));
        }
        if !cell && !name && matches!(way, Enter | Tab | BackTab | Escape) {
            desk.one_key("ctrl-end");
            desk.one_key("z");
            assert_eq!(desk.see().text, format!("{}z", seen.text), "{way:?}");
        }
        // Start fresh after a second view, a changed mode or a closing command.
        if matches!(
            way,
            FocusAway
                | OtherSheet
                | OtherPaper
                | OtherExam
                | CloseWindow
                | Quit
                | Split
                | Read
                | ReadTwice
                | Exam
                | CloseTab
                | Sheet
                | F7Below
                | Source
                | ListF7
                | ListF9
                | ListRead
                | Last
                | ShortRow
                | FastLong
        ) {
            desk.cx.update(|window, _| window.remove_window());
        } else {
            previous = Some(desk);
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

/// Unusual blanks in a cell and a property stay, byte for byte, however such a field is left.
async fn check_untouched(cx: &mut TestAppContext, kind: FieldKind) {
    // Saving by itself must not tidy the line of the property.
    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings
                    .project
                    .all_languages
                    .defaults
                    .remove_trailing_whitespace_on_save = Some(false);
            });
        });
    });
    let note = "---\ntitle:   One \n---\n\nTop.\n\n| a | b |\n| --- | --- |\n|   1  | 2 |\n|   | 3 |\n\nEnd.\n\n## Question 1\n\nState it.\n\n### Answer\n\nIt.\n";
    let (selector, words) = match kind {
        Cell => ("mdlp-cell-0-0", "1"),
        Value => ("mdlp-property-field-0", "One"),
        Name => unreachable!("a new name has nothing to keep"),
    };
    let place = Untouched(kind);
    let mut faults = vec![];
    for way in ways(place) {
        let mut desk = open_note(note, cx, Desk::settle).await;
        let mut other = matches!(way, OtherSheet | OtherExam | OtherPaper | FocusAway)
            .then(|| split(&mut desk));
        desk.press_field(selector);
        if let Some(other) = &mut other
            && desk
                .cx
                .update(|window, cx| other.read(cx).focus_handle(cx).contains_focused(window, cx))
        {
            std::mem::swap(other, &mut desk.editor);
        }
        let opened = desk.see().field.map(|(words, _)| words);
        assert_eq!(opened.as_deref(), Some(words), "{place:?} {way:?}");
        let case = Case {
            note,
            way,
            place,
            kind,
            selector,
            old: "",
            with_letter: "",
        };
        if matches!(way, CloseWindow | Quit) {
            close_window(&mut desk, way).await;
        } else {
            let scroll = Some(desk.see().scroll);
            act(
                &mut desk,
                case,
                &mut note.to_owned(),
                other,
                scroll,
                &mut faults,
            )
            .await;
        }
        wait(SETTLED, &desk.cx);
        let text = page(&desk.editor, &desk.cx);
        let saved = file(&desk.fs).await;
        if text != note || saved != note {
            faults.push(format!("{place:?} {way:?}: page {text:?}, file {saved:?}"));
        }
        desk.cx.update(|window, _| window.remove_window());
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

fn note_for(way: Way, off_screen: bool) -> String {
    let note = "---\ntitle: Rods\n---\n\nTop.\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n|   | 3 |\n\n## Question 1\n\nState the law.\n\n### Answer\n\nIt is $q = k T$.\n";
    let last = note.split_once("\n\n##").unwrap().0;
    let at_end = matches!(way, Last | FastLast | FastLong | FastAccent | FastUndo);
    if off_screen {
        note.replace(
            "|   | 3 |",
            &format!("|   | 3 |{}", "\n| 4 | 5 |".repeat(22)),
        )
    } else if way == EraseBelow {
        note.replace(
            "| 1 | 2 |",
            &format!("{}| 1 | 2 |", "| 4 | 5 |\n".repeat(36)),
        )
    } else if way == MenuOnPicture {
        note.replace("Top.", "Top.\n\n![Rod](rod.png)")
    } else if way == HeadingBelow {
        note.replace("---\n\nTop.", "---\n# Law\n\nTop.")
            .replacen("\n\n##", "\n##", 1)
    } else if matches!(way, TextBelow | FastBelow) {
        note.replace("---\n\nTop.", "---\nTop.")
            .replacen("\n\n##", "\nBelow.\n\n##", 1)
    } else if way == ShortRow {
        note.replace("|   | 3 |", "|   | 3 |\n| short |")
    } else if way.list() {
        note.replace("title:", "tags: [red, blue]\ntitle:")
    } else if way == FastLong {
        last.replace("Top.", &"A beam carries a load.\n\n".repeat(2500))
    } else if at_end {
        last.into()
    } else {
        note.into()
    }
}

fn after(case: Case<'_>, expected: &str) -> String {
    let Case {
        note,
        way,
        place,
        kind,
        selector: _,
        old,
        with_letter,
    } = case;
    let cell = kind == Cell;
    let name = kind == Name;
    let after = if cell {
        if way == Last {
            format!("{expected}\n\nzx")
        } else {
            // Words below a table need a blank line on both sides.
            expected.replacen("\n\n##", "\n\nzx\n\n##", 1)
        }
    } else {
        expected.replacen("---\n\nTop.", "---\nzx\nTop.", 1)
    };
    match way {
        UndoCell => note.replacen(old, &with_letter.replace('j', "zx"), 1),
        AddFromMenu | Plus => {
            let cell = if way == AddFromMenu && place == Field(Cell) {
                " 2 |"
            } else {
                " 3 |"
            };
            expected.replacen(cell, &format!("{cell}\n| zx |   |"), 1)
        }
        PasteCells => note.replace("| 1 | 2 |\n|   | 3 |", "| zx |  |\n|  |  |"),
        EraseBelow => expected.replacen("\n\n##", "\n\na\n\n##", 1),
        FastLast | FastLong | FastUndo => format!("{expected}\n\nhello"),
        FastAccent => format!("{expected}\n\nélan"),
        FastBelow if name => expected.replace("Rods", "Rodshello"),
        FastBelow if cell => expected.replace("\nBelow.", "\n\nhello\n\nBelow."),
        FastBelow => expected.replace("\nTop.", "\nhello\n\nTop."),
        HeadingBelow if name => expected.replace("Rods", "Rodszx"),
        HeadingBelow if cell => expected.replacen("\n##", "\n\nzx\n\n##", 1),
        HeadingBelow => expected.replace("\n# Law", "\nzx\n\n# Law"),
        TextBelow if cell => expected.replace("\nBelow.", "\n\nzx\n\nBelow."),
        TextBelow => expected.replace("\nTop.", "\nzx\n\nTop."),
        ShortRow => expected.replacen("\n\n##", "\n\n zx\n\n##", 1),
        CloseTab | CloseWindow | Quit | OtherExam | OtherPaper | Lock | FileLock | Exam | Read
        | LateLock | DiskRow | RemoveRow => expected.to_owned(),
        Split => expected.replacen("---\n\nTop.", "---\nzx\n\nTop.", 1),
        MenuOnWords => expected.replace("Top.", "Top.zx"),
        MenuOnPicture => expected.replace("(rod.png)", "(rod.png)zx"),
        DiskBlock | DiskName | RemoveBlock => format!("{expected}zx"),
        OtherField | ListClick | ListValue => {
            let target = if cell || way == ListValue {
                "Rods"
            } else {
                "1"
            };
            expected.replacen(target, &format!("{target}zx"), 1)
        }
        Tab | BackTab if cell => {
            let target = match (place, way) {
                (Field(Cell), Tab) => "2",
                (Field(Cell), _) => "b",
                (_, Tab) => "3",
                _ => "2",
            };
            expected.replacen(target, &format!("{target}zx"), 1)
        }
        Enter | Tab if name => expected.replace("j: ", "j: zx"),
        BackTab if name => expected.replace("Rods", "Rodszx"),
        Tab | BackTab => expected.to_owned(),
        ListEnter | ListTab => expected.replace("Rods\n", "Rods\ntagszx: \n"),
        Duplicate | DuplicateColon => expected.replace("Rods", "Rodszx"),
        Colon => expected.replace("j: ", r#""j:b": zx"#),
        Separator | Hash | Dash | Unclosed => {
            let key = match way {
                Separator => "status",
                Hash => r##""#idea""##,
                Dash => r#""- idea""#,
                _ => r#""\"abc""#,
            };
            expected.replace("Rods\n", &format!("Rods\n{key}: zx\n"))
        }
        Click => unreachable!("only for a field that was not typed in"),
        DiskBefore | Save | Blur | OtherSheet => expected.replacen("j", "jzx", 1),
        DiskWords | OtherWords => expected.replacen("fresh", "freshzx", 1),
        MenuCopy | F7Below | Last | ReadTwice | Ask | FocusAway | Line | MenuOnCell | ListF7
        | ListF9 | ListRead | Sheet | Source | Enter | Escape | OtherWordsEscape => after,
    }
}

impl Desk {
    pub(super) fn reset_field_note(&mut self, note: &str) {
        self.editor.update_in(&mut self.cx, |editor, window, cx| {
            window.focus(&editor.focus_handle(cx), cx);
        });
        self.cx.run_until_parked();
        self.editor.update_in(&mut self.cx, |editor, window, cx| {
            editor.set_text(note, window, cx);
            editor.change_selections(
                SelectionEffects::scroll(Autoscroll::center()),
                window,
                cx,
                |selections| selections.select_ranges([MultiBufferOffset(0)..MultiBufferOffset(0)]),
            );
            cx.write_to_clipboard(ClipboardItem::new_string("pasted".into()));
            editor.finalize_last_transaction(cx);
            editor.buffer().update(cx, |buffer, cx| {
                while let Some(step) = buffer.last_transaction_id(cx) {
                    buffer.forget_transaction(step, cx);
                }
            });
        });
        self.settle(1500);
    }

    pub(super) fn trigger(&mut self, action: impl Action) {
        self.cx.dispatch_action(action);
        self.settle(600);
    }

    pub(super) fn settle(&mut self, ms: u64) {
        self.frame();
        wait(Duration::from_millis(ms), &self.cx);
        self.frame();
    }

    pub(super) fn see(&mut self) -> Seen {
        wait(Duration::from_millis(150), &self.cx);
        self.frame();
        self.seen()
    }

    pub(super) fn press_field(&mut self, selector: &'static str) {
        let at = self.cx.debug_bounds(selector).unwrap().center();
        self.cx.simulate_click(at, Default::default());
        self.settle(300);
    }
}

async fn on_the_disk(desk: &mut Desk, text: &str) {
    desk.comes_in(text).await;
    wait(SETTLED, &desk.cx);
    desk.settle(200);
    assert_eq!(page(&desk.editor, &desk.cx), text);
}

/// A formula and a callout title use the note's own cursor. Escape keeps
/// what was typed. A close or a lock ends the visit at the first letter.
async fn check_cursor(cx: &mut TestAppContext, place: Place, note: &str, before: &str) {
    let at = note.find(before).unwrap() + before.len();
    let mut faults = vec![];
    for way in ways(place) {
        let mut desk = open_note(note, cx, Desk::settle).await;
        let other = (way == OtherSheet).then(|| split(&mut desk));
        desk.select(&[at..at]);
        desk.one_key("j");
        let mut wanted = note.to_owned();
        wanted.insert(at, 'j');
        assert_eq!(page(&desk.editor, &desk.cx), wanted, "{place:?} {way:?}");
        match way {
            CloseWindow | Quit => close_window(&mut desk, way).await,
            CloseTab => desk.one_key("ctrl-w"),
            Lock => desk.editor.update(&mut desk.cx, |editor, cx| {
                editor.set_read_only(true);
                cx.notify();
            }),
            Escape => desk.one_key("escape"),
            Save => desk.one_key("ctrl-s"),
            Source => desk.one_key("f9"),
            Sheet => desk.one_key("f7"),
            OtherSheet => sheet(other.unwrap(), &mut desk),
            Blur => blur(&mut desk),
            ReadTwice | Line => {
                desk.one_key(if way == Line { "ctrl-p" } else { "ctrl-e" });
                desk.settle(400);
                desk.one_key(if way == Line { "escape" } else { "ctrl-e" });
            }
            _ => unreachable!("not a cursor action"),
        }
        if !matches!(way, CloseWindow | Quit | CloseTab) {
            desk.settle(300);
            desk.one_key("z");
            desk.one_key("x");
            if way == Lock {
                desk.editor.update(&mut desk.cx, |editor, cx| {
                    editor.set_read_only(false);
                    cx.notify();
                });
                desk.one_key("ctrl-s");
            } else {
                let next = if way == Escape && place == FormulaRow {
                    // Escape from a formula puts the cursor on the line below.
                    wanted.find("\nEnd.").unwrap()
                } else {
                    at + 1
                };
                wanted.insert_str(next, "zx");
            }
        }
        if way == CloseTab {
            desk.cx.run_until_parked();
            assert!(
                desk.workspace.read_with(&desk.cx, |workspace, cx| {
                    workspace.active_item(cx).is_none()
                }),
                "{place:?} CloseTab: tab stayed open"
            );
            assert_eq!(
                file(&desk.fs).await,
                wanted,
                "{place:?} CloseTab: not saved before closing"
            );
        }
        wait(SETTLED, &desk.cx);
        let saved = file(&desk.fs).await;
        let text = page(&desk.editor, &desk.cx);
        if text != wanted || saved != wanted {
            faults.push(format!("{place:?} {way:?} page {text:?} file {saved:?}"));
        }
        desk.cx.update(|window, _| window.remove_window());
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

/// These words belong to a prompt, never to the note.
async fn check_draft(cx: &mut TestAppContext, place: Place) {
    let mut missing = vec![];
    let note = "First.\n\nAfter it.\n\nEnd.\n";
    for way in ways(place) {
        let mut desk = open_note(note, cx, Desk::settle).await;
        let ask = |desk: &mut Desk| {
            desk.select(&[8..8]);
            if place == Question {
                desk.one_key("shift-f7");
            } else {
                desk.cx.dispatch_action(suzuri_evening::GoodNight);
            }
            desk.settle(350);
        };
        ask(&mut desk);
        desk.cx.simulate_input("jzx");
        let seen = desk.see();
        assert_eq!(seen.text, note);
        assert!(seen.in_sight, "{place:?} {seen:?}");
        assert_eq!(seen.field.unwrap().0, "jzx");
        match way {
            Escape => {
                desk.one_key("escape");
                desk.settle(300);
                ask(&mut desk);
                // Ask me later retains the draft on this line until W8.
                let expected = if place == Question { "jzx" } else { "" };
                assert_eq!(desk.see().field.unwrap().0, expected);
            }
            Blur => {
                blur(&mut desk);
                assert_eq!(desk.see().field.unwrap().0, "jzx");
            }
            CloseTab | CloseWindow | Quit => {
                if way == CloseTab {
                    desk.workspace
                        .update_in(&mut desk.cx, |workspace, window, cx| {
                            workspace.active_pane().update(cx, |pane, cx| {
                                pane.close_active_item(
                                    &workspace::CloseActiveItem::default(),
                                    window,
                                    cx,
                                )
                            })
                        })
                        .await
                        .unwrap();
                } else {
                    close_window(&mut desk, way).await;
                }
                let fs = desk.fs.clone();
                desk.cx.update(|window, _| window.remove_window());
                drop(desk);
                cx.run_until_parked();
                desk = Desk::reopen(fs, path!("/notes"), "note.md", cx).await;
                desk.cx.update(|window, _| window.activate_window());
                desk.settle(400);
                let found = if place == Question {
                    ask(&mut desk);
                    desk.see().field.unwrap().0
                } else {
                    desk.editor
                        .read_with(&desk.cx, |editor, cx| editor.evening_place(cx).1)
                        .unwrap_or_default()
                };
                if found != "jzx" {
                    assert!(found.is_empty(), "{place:?} {way:?} {found:?}");
                    missing.push(way);
                }
            }
            _ => unreachable!("not a draft action"),
        }
        assert_eq!(file(&desk.fs).await, note);
        desk.cx.update(|window, _| window.remove_window());
    }
    // W8. Ask me later stores an unfinished question only in the open editor.
    // Once it survives a close, remove these rows from KNOWN.
    const KNOWN: &[Way] = &[CloseWindow, Quit, CloseTab];
    let known = if place == Question { KNOWN } else { &[] };
    assert_eq!(missing, known, "{place:?} lost {missing:?}");
}

async fn close_window(desk: &mut Desk, way: Way) {
    let intent = if way == CloseWindow {
        CloseIntent::CloseWindow
    } else {
        CloseIntent::Quit
    };
    prepare_to_close(intent, &desk.workspace, &mut desk.cx).await;
}

pub(super) fn split(desk: &mut Desk) -> Entity<Editor> {
    desk.trigger(workspace::SplitRight::default());
    desk.workspace.read_with(&desk.cx, |workspace, cx| {
        workspace
            .active_item(cx)
            .unwrap()
            .downcast::<Editor>()
            .unwrap()
    })
}

fn sheet(other: Entity<Editor>, desk: &mut Desk) {
    other.update_in(&mut desk.cx, |editor, window, cx| {
        markdown_live_preview::lay_sheet(editor, multi_buffer::Anchor::Min, window, cx)
    });
}

fn blur(desk: &mut Desk) {
    desk.cx.deactivate_window();
    desk.settle(200);
    desk.cx.update(|window, _| window.activate_window());
}
