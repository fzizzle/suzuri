use super::*;
use serde_yaml::Value;

#[gpui::test]
async fn the_property_i_press_is_the_only_one_that_changes(cx: &mut TestAppContext) {
    fields::save_after_delay(cx);
    let mut faults = vec![];
    // Only scalar fields have an exit key. Ticks act on click, and a source row
    // hands the next letter to the note, where we can undo it immediately.
    for (row, press, input, expected) in [
        ("title: first", "first", "last", "last"),
        ("title:", "", "filled", "filled"),
        ("title: first", "first", "a: b # c", "'a: b # c'"),
        ("title:   'a: b'", "a: b", "[text]", "'[text]'"),
        ("title: \"true\"", "true", "false", "'false'"),
        ("title:   'two''s'", "two's", "", "untouched"),
        ("title: 12", "12", "24", "24"),
        ("title: true", "tick", "", "false"),
        ("title: first\ntitle: second", "second", "last", "last"),
        ("title: first # 'keep'", "space", "first", ""),
        ("title: &name 'first'", "space", "&name", ""),
        ("tags: [one, two]", "pill", "[one", ""),
        ("tags: [one, two]", "space", "[one", ""),
        ("tags:\n  - one\n  - two", "space", "- one", ""),
        ("title: |\n  a\n  b", "space", "|", ""),
        ("title: >-\n  a\n\n  b", "space", ">-", ""),
        ("title:\n  child: one", "space", "child", ""),
        ("title = \"a: b\"", "toml", "\"a:", ""),
        ("title = true", "toml", "true", ""),
    ] {
        let source = expected.is_empty();
        let duplicate = row.starts_with("title: first\n");
        let (head, tail) = if press == "toml" {
            ("+++\n", "\nother = 'kept'\n+++\nBody.\n")
        } else {
            ("---\n", "\nother:   'kept'\n---\nBody.\n")
        };
        let note = format!("{head}{row}{tail}");
        let exits: &[&str] = if source || press == "tick" {
            &["click"]
        } else {
            &["type", "tab", "enter", "escape", "beside"]
        };
        for &exit in exits {
            let mut desk = open_note(&note, cx, Desk::settle).await;
            // The test buffer normally separates every letter. Use the app's
            // grouping for words typed together, also in the open field.
            let group = |editor: &Entity<Editor>, cx: &mut VisualTestContext| {
                editor.update(cx, |editor, cx| {
                    editor.buffer().update(cx, |buffer, cx| {
                        buffer.set_group_interval(Duration::from_secs(5), cx)
                    });
                });
            };
            group(&desk.editor, &mut desk.cx);
            let name = if duplicate {
                "mdlp-property-field-1"
            } else {
                "mdlp-property-field-0"
            };
            let field = desk.cx.debug_bounds(name).unwrap();
            let at = if matches!(press, "tick" | "pill" | "toml") {
                gpui::point(field.left() + px(14.), field.center().y)
            } else {
                field.center()
            };
            desk.cx.simulate_click(at, Default::default());
            let opened = desk.see();
            let case = format!("{row:?} {press} {exit}");
            if source {
                let offset = note.find(input).unwrap();
                if opened.field.is_some()
                    || opened.selections != [offset..offset]
                    || desk.cx.debug_bounds("mdlp-add-property").is_some()
                {
                    faults.push(format!(
                        "{case} opened {:?} at {:?}",
                        opened.field, opened.selections
                    ));
                    continue;
                }
                desk.cx.simulate_input("jzx");
                let mut typed = note.clone();
                typed.insert_str(offset, "jzx");
                if desk.see().text != typed {
                    faults.push(format!("{case} typed {:?}", desk.see().text));
                }
                desk.one_key("ctrl-z");
            } else if press != "tick" {
                if opened.field.as_ref().map(|(text, _)| text.as_str()) != Some(press) {
                    faults.push(format!("{case} opened {:?}", opened.field));
                    continue;
                }
                if let Some(editor) = desk.focused_input() {
                    group(&editor, &mut desk.cx);
                }
                if !input.is_empty() {
                    desk.one_key("ctrl-a");
                    desk.cx.simulate_input(input);
                }
                match exit {
                    "type" => {}
                    "beside" => desk.press_field(if duplicate {
                        "mdlp-property-field-2"
                    } else {
                        "mdlp-property-field-1"
                    }),
                    key => desk.one_key(key),
                }
            }
            let seen = desk.see();
            desk.settle(1600);
            let saved = file(&desk.fs).await;
            let unchanged = source || exit == "escape" || expected == "untouched";
            // YAML rejects duplicate keys. Check the first row byte for byte,
            // then give it a distinct name only in the reader's copy.
            let prefix = if duplicate {
                "---\ntitle: first\n"
            } else {
                head
            };
            let correct = if unchanged {
                saved == note
            } else {
                saved
                    .strip_prefix(prefix)
                    .and_then(|s| s.strip_suffix(tail))
                    .is_some_and(|line| {
                        let wanted: Value =
                            serde_yaml::from_str(&format!("title: {expected}")).unwrap();
                        serde_yaml::from_str::<Value>(line).ok() == Some(wanted)
                    })
            };
            let readable = press == "toml"
                || saved
                    .strip_prefix("---\n")
                    .and_then(|s| s.split_once("\n---\n"))
                    .is_some_and(|(yaml, _)| {
                        serde_yaml::from_str::<Value>(&yaml.replacen(
                            "title: first\n",
                            "before: first\n",
                            usize::from(duplicate),
                        ))
                        .is_ok()
                    });
            if !correct || !readable || saved != seen.text {
                faults.push(format!("{case} saw {:?}, saved {saved:?}", seen.text));
            }
            if !unchanged {
                desk.one_key("ctrl-z");
                if desk.see().text != note {
                    faults.push(format!("{case} undo left {:?}", desk.see().text));
                }
            }
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[gpui::test]
async fn an_unreadable_property_name_stays_in_the_field(cx: &mut TestAppContext) {
    fields::save_after_delay(cx);
    let mut faults = vec![];
    for (body, name) in [
        (r#""title": one"#, "title"),
        ("first: one", ",x"),
        ("  first: one\n  second: two", "third"),
        ("{title: one}", "third"),
    ] {
        let note = format!("---\n{body}\n---\nBody.\n");
        let mut desk = open_note(&note, cx, Desk::settle).await;
        desk.press_field("mdlp-add-property");
        desk.cx
            .update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string(name.into())));
        desk.one_key("ctrl-v");
        desk.one_key("enter");
        desk.settle(1600);
        let seen = desk.see();
        let notices = desk.workspace.read_with(&desk.cx, |workspace, _| {
            workspace.notification_views().len()
        });
        if seen.field.as_ref().map(|(text, _)| text.as_str()) != Some(name)
            || notices == 0
            || seen.text != note
            || file(&desk.fs).await != note
        {
            faults.push(format!(
                "{body:?} + {name}: {:?}, {:?}, {notices} messages",
                seen.text, seen.field
            ));
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[gpui::test]
async fn a_property_keeps_its_kind_in_other_readers(cx: &mut TestAppContext) {
    fields::save_after_delay(cx);
    let mut faults = vec![];
    for (old, input, spelling) in [
        ("3 kg", "5 kg", "5 kg"),
        ("3 kg", "5.2 kg", "5.2 kg"),
        ("3 kg", "5 km/h", "5 km/h"),
        ("", "true", "true"),
        ("", "12", "12"),
        ("", "2026-05-31", "2026-05-31"),
        ("True", "False", "False"),
        (
            "2026-05-31 10:30:00",
            "2026-06-01 11:00:00",
            "2026-06-01 11:00:00",
        ),
        (
            "2026-05-31T10:30:00",
            "2026-06-01T11:00:00",
            "2026-06-01T11:00:00",
        ),
        ("'one'", "it's", "'it''s'"),
        ("\"one\"", "two", "\"two\""),
    ]
    .into_iter()
    .chain(
        [
            "yes",
            "No",
            "ON",
            "off",
            "y",
            "N",
            "1_000",
            "2026-05-31",
            "12:30",
            "0b11",
        ]
        .map(|word| ("first", word, "quoted")),
    ) {
        let note = format!("---\ntitle: {old}\nother: 'kept'\n---\nBody.\n");
        let mut desk = open_note(&note, cx, Desk::settle).await;
        desk.press_field("mdlp-property-field-0");
        desk.one_key("ctrl-a");
        desk.cx.simulate_input(input);
        desk.one_key("enter");
        desk.settle(1600);
        let saved = file(&desk.fs).await;
        let raw = saved
            .strip_prefix("---\ntitle: ")
            .and_then(|s| s.strip_suffix("\nother: 'kept'\n---\nBody.\n"))
            .unwrap_or_default();
        let correct = if spelling == "quoted" {
            raw.starts_with(['\'', '"'])
                && serde_yaml::from_str::<Value>(raw).ok() == Some(Value::String(input.into()))
        } else {
            raw == spelling
        };
        if !correct || saved != desk.see().text {
            faults.push(format!("{old:?} -> {input:?} saved {saved:?}"));
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[gpui::test]
async fn a_last_letter_in_a_renamed_property_stays_out_of_the_new_row(cx: &mut TestAppContext) {
    init(false, cx);
    let note = "---\ntitle: first\n---\nBody.\n";
    let mut desk = open_note(note, cx, Desk::settle).await;
    desk.press_field("mdlp-property-field-0");
    let field = desk.focused_input().unwrap();
    // Another view renames the property between the keystroke and its notification.
    desk.cx.update(|window, cx| {
        field.update(cx, |field, cx| field.insert("z", window, cx));
        desk.editor
            .read(cx)
            .buffer()
            .clone()
            .update(cx, |buffer, cx| {
                buffer.edit(
                    [(MultiBufferOffset(4)..MultiBufferOffset(9), "other")],
                    None,
                    cx,
                )
            });
    });
    assert_eq!(desk.see().text, note.replace("title", "other"));
}

#[gpui::test]
async fn undo_shows_the_words_of_the_property_i_edited(cx: &mut TestAppContext) {
    init(false, cx);
    let mut faults = vec![];
    for (row, field, words, next) in [
        ("title: 'two''s'", "mdlp-property-field-0", "two's", false),
        (
            "title: first\ntitle: second",
            "mdlp-property-field-1",
            "second",
            true,
        ),
    ] {
        let note = format!("---\n{row}\nother: kept\n---\nBody.\n");
        let mut desk = open_note(&note, cx, Desk::settle).await;
        desk.press_field(field);
        desk.one_key("end");
        desk.one_key("x");
        assert_ne!(desk.see().text, note);
        if next {
            desk.one_key("tab");
            assert_eq!(desk.see().field.unwrap().0, "kept");
        }
        desk.one_key("ctrl-z");
        let undone = desk.see();
        if undone.text != note
            || undone.field.as_ref().map(|(text, _)| text.as_str()) != Some(words)
        {
            faults.push(format!(
                "{row:?} left {:?} in {:?}",
                undone.field, undone.text
            ));
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}
