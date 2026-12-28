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
