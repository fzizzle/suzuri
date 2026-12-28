use super::*;
use std::fs;

pub(super) fn save_after_delay(cx: &mut TestAppContext) {
    init(false, cx);
    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.workspace.autosave = Some(settings::AutosaveSetting::AfterDelay {
                    milliseconds: settings::DelayMs(1000),
                });
            });
        });
    });
}

#[gpui::test]
async fn saving_an_open_field_before_leaving_the_note(cx: &mut TestAppContext) {
    save_after_delay(cx);
    let mut lost = vec![];
    for (field, expected) in [
        ("mdlp-cell-0-0", FIELDS.replace("| 1 |", "| 1q |")),
        ("mdlp-property-field-0", FIELDS.replace("Rods", "Rodsq")),
    ] {
        for way in [
            "ctrl-w", "ctrl-s", "all", "window", "quit", "autosave", "ctrl-p", "split", "mouse",
            "switch", "others", "back", "move", "pane",
        ] {
            let mut desk = open(FIELDS, cx).await;
            let pane = desk
                .workspace
                .read_with(&desk.cx, |workspace, _| workspace.active_pane().clone());
            let other = if matches!(way, "others" | "switch" | "back") {
                desk.fs
                    .insert_file(path!("/notes/other.md"), b"Second".to_vec())
                    .await;
                let other = desk
                    .workspace
                    .update_in(&mut desk.cx, |workspace, window, cx| {
                        workspace.open_abs_path(
                            path!("/notes/other.md").into(),
                            Default::default(),
                            window,
                            cx,
                        )
                    })
                    .await
                    .expect("other note");
                pane.update_in(&mut desk.cx, |pane, window, cx| {
                    pane.activate_item(0, true, true, window, cx)
                });
                desk.pause(150);
                Some(other.item_id())
            } else {
                None
            };
            if way == "pane" {
                desk.does(workspace::SplitRight::default());
                desk.editor.update_in(&mut desk.cx, |editor, window, cx| {
                    window.focus(&editor.focus_handle(cx), cx)
                });
                desk.pause(150);
            }
            desk.click(field);
            desk.one_key("end");
            desk.one_key("q");
            // Do not wait for a frame or let the window lose focus before closing.
            assert_eq!(
                desk.editor
                    .read_with(&desk.cx, |editor, cx| editor.text(cx)),
                expected,
                "{way}"
            );
            match way {
                "window" | "quit" => {
                    let intent = if way == "window" {
                        CloseIntent::CloseWindow
                    } else {
                        CloseIntent::Quit
                    };
                    prepare_to_close(intent, &desk.workspace, &mut desk.cx).await;
                }
                "all" | "pane" | "others" => {
                    pane.update_in(&mut desk.cx, |pane, window, cx| {
                        if way == "others" {
                            pane.close_other_items(&Default::default(), other, window, cx)
                        } else {
                            pane.close_all_items(&Default::default(), window, cx)
                        }
                    })
                    .await
                    .expect("close");
                }
                "switch" => pane.update_in(&mut desk.cx, |pane, window, cx| {
                    pane.activate_item(1, true, true, window, cx)
                }),
                "back" => desk
                    .workspace
                    .update_in(&mut desk.cx, |workspace, window, cx| {
                        workspace.go_back(pane.downgrade(), window, cx)
                    })
                    .await
                    .expect("back"),
                "move" => desk
                    .workspace
                    .update_in(&mut desk.cx, |workspace, window, cx| {
                        workspace.split_and_move(
                            pane.clone(),
                            workspace::SplitDirection::Right,
                            window,
                            cx,
                        )
                    }),
                "mouse" => {
                    let at = desk.cx.debug_bounds("TAB-0").expect("tab").center();
                    desk.cx
                        .simulate_mouse_down(at, gpui::MouseButton::Middle, Default::default());
                    desk.cx
                        .simulate_mouse_up(at, gpui::MouseButton::Middle, Default::default());
                }
                "autosave" => (),
                "split" => desk.cx.dispatch_action(workspace::SplitRight::default()),
                key => desk.one_key(key),
            }
            desk.cx.run_until_parked();
            let wait = if matches!(
                way,
                "autosave" | "ctrl-p" | "split" | "switch" | "back" | "move" | "pane"
            ) {
                2200
            } else {
                350
            };
            desk.cx
                .executor()
                .advance_clock(Duration::from_millis(wait));
            desk.cx.run_until_parked();
            match way {
                "mouse" | "all" | "pane" | "ctrl-w" => assert_eq!(
                    pane.read_with(&desk.cx, |pane, _| pane.items_len()),
                    0,
                    "{way}"
                ),
                "others" | "switch" | "back" => assert_eq!(
                    pane.read_with(&desk.cx, |pane, _| pane
                        .active_item()
                        .map(|item| item.item_id())),
                    other,
                    "{way}"
                ),
                "split" => assert_eq!(
                    desk.workspace
                        .read_with(&desk.cx, |workspace, _| workspace.panes().len()),
                    2
                ),
                "move" => assert_eq!(pane.read_with(&desk.cx, |pane, _| pane.items_len()), 0),
                _ => {}
            }
            let saved = file(&desk.fs).await;
            if saved != expected {
                lost.push((field, way));
            }
        }
    }
    assert!(lost.is_empty(), "{lost:#?}");
}

#[gpui::test]
async fn quit_with_a_second_cell_open(cx: &mut TestAppContext) {
    save_after_delay(cx);
    let mut desk = open(FIELDS, cx).await;
    desk.click("mdlp-cell-0-0");
    for key in ["end", "x", "tab", "end", "y"] {
        desk.one_key(key);
    }
    desk.pause(300);
    prepare_to_close(CloseIntent::Quit, &desk.workspace, &mut desk.cx).await;
    assert_eq!(
        file(&desk.fs).await,
        FIELDS.replace("| 1 | 2 |", "| 1x | 2y |")
    );
}

#[gpui::test]
async fn escape_in_a_field_stops_at_the_last_manual_save_and_can_be_undone(
    cx: &mut TestAppContext,
) {
    save_after_delay(cx);
    // Keep Markdown's trailing spaces. Otherwise saving a new name adds a formatting step.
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
    let pause = |desk: &mut Desk| {
        desk.cx.run_until_parked();
        wait(Duration::from_millis(1400), &desk.cx);
    };
    let mut faults = vec![];
    for (field, initial, old, with_words, below) in [
        ("mdlp-cell-0-0", "1", "| 1 |", "| 1@ |", "After it."),
        ("mdlp-property-field-0", "Rods", "Rods", "Rods@", "- one"),
        ("mdlp-add-property", "", "Rods\n", "Rods\n@: \n", "- one"),
    ] {
        let note = |words: &str| {
            if words.is_empty() {
                FIELDS.to_owned()
            } else {
                FIELDS.replace(old, &with_words.replace('@', words))
            }
        };
        for (way, keys, kept, undone) in [
            ("unsaved", "x y", "", "xy"),
            ("autosaved", "x wait y", "", "xy"),
            ("saved", "x ctrl-s", "x", ""),
            ("continued", "x ctrl-s y", "x", "xy"),
            ("after typing", "x y", "", "xy"),
            ("twice", "x ctrl-s y ctrl-s z", "xy", "xyz"),
            ("save all", "x all y", "x", "xy"),
            ("without formatting", "x plain y", "x", "xy"),
            ("with formatting", "x format y", "x", "xy"),
        ] {
            let mut desk = open(FIELDS, cx).await;
            // As in the app, letters typed together and their new paragraph form one step.
            desk.editor.update(&mut desk.cx, |editor, cx| {
                editor.buffer().update(cx, |buffer, cx| {
                    buffer.set_group_interval(Duration::from_secs(5), cx)
                });
            });
            desk.click(field);
            desk.one_key("end");
            let mut typed = String::new();
            for key in keys.split_whitespace() {
                match key {
                    "wait" => pause(&mut desk),
                    "all" => desk.does(workspace::SaveAll { save_intent: None }),
                    "plain" => desk.does(workspace::SaveWithoutFormat),
                    "format" => desk.does(workspace::FormatAndSave),
                    "ctrl-s" => {
                        desk.one_key(key);
                        desk.pause(100);
                    }
                    _ => {
                        desk.one_key(key);
                        typed.push_str(key);
                        continue;
                    }
                }
                let saved = file(&desk.fs).await;
                if saved != note(&typed) {
                    faults.push(format!("{field} {way} after {key}: {saved:?}"));
                }
                if way == "continued" && field == "mdlp-cell-0-0" {
                    desk.click(field);
                    desk.one_key("end");
                }
            }
            let seen = desk.look();
            let words = format!("{initial}{typed}");
            let end = words.len();
            if seen.field != Some((words, vec![end..end])) || seen.text != note(&typed) {
                faults.push(format!("{field} {way} before Escape: {seen:?}"));
            }
            desk.one_key("escape");
            pause(&mut desk);
            let seen = desk.look();
            let saved = file(&desk.fs).await;
            let expected = note(kept);
            let cursor = expected.find(below).unwrap() - 1;
            if seen.text != expected
                || saved != expected
                || seen.field.is_some()
                || seen.selections != [cursor..cursor]
            {
                faults.push(format!("{field} {way} Escape: {seen:?}, file {saved:?}"));
            }
            if way == "after typing" {
                desk.one_key("a");
                desk.one_key("b");
                let after = desk.look();
                desk.one_key("ctrl-z");
                if !after.text.contains("ab") || desk.look().text != expected {
                    faults.push(format!("{field} undoing the letters after Escape"));
                }
            }
            // With no new words since Save, Escape adds no step. Undo then takes back Save's words.
            desk.one_key("ctrl-z");
            pause(&mut desk);
            let seen = desk.look();
            let saved = file(&desk.fs).await;
            let expected = note(undone);
            if seen.text != expected || saved != expected {
                faults.push(format!(
                    "{field} {way} Undo: {:?}, file {saved:?}",
                    seen.text
                ));
            }
            desk.one_key("q");
            let written = if field == "mdlp-cell-0-0" {
                expected.replace("After it.", "q\n\nAfter it.")
            } else {
                expected.replace("---\n\n- one", "---\nq\n- one")
            };
            let seen = desk.look();
            desk.one_key("ctrl-z");
            if seen.text != written || desk.look().text != expected {
                faults.push(format!("{field} {way} typing below and undoing: {seen:?}"));
            }
            if kept != typed {
                desk.one_key("ctrl-z");
                if desk.look().text != note(kept) {
                    faults.push(format!("{field} {way} undoing the visit"));
                }
            }
            desk.cx.update(|window, _| window.remove_window());
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[gpui::test]
async fn autosave_keeps_the_same_undo_steps_as_plain_typing(cx: &mut TestAppContext) {
    save_after_delay(cx);
    for pause in [false, true] {
        for (field, before) in [
            (None, "After it."),
            (Some("mdlp-cell-0-0"), " 1"),
            (Some("mdlp-property-field-0"), "Rods"),
        ] {
            let mut desk = open(FIELDS, cx).await;
            // Grouping uses wall time, independent of the test clock that drives autosave.
            desk.editor.update(&mut desk.cx, |editor, cx| {
                editor.buffer().update(cx, |buffer, cx| {
                    buffer.set_group_interval(Duration::from_secs(5), cx)
                });
            });
            if let Some(field) = field {
                desk.click(field);
                desk.one_key("end");
            } else {
                let at = FIELDS.find(before).unwrap() + before.len();
                desk.select(&[at..at]);
            }
            desk.one_key("a");
            desk.pause(1500);
            let first = FIELDS.replace(before, &format!("{before}a"));
            assert_eq!(file(&desk.fs).await, first);
            if pause {
                desk.editor.update(&mut desk.cx, |editor, cx| {
                    editor.finalize_last_transaction(cx)
                });
            }
            desk.one_key("b");
            let both = FIELDS.replace(before, &format!("{before}ab"));
            assert_eq!(desk.look().text, both);
            if field.is_some() {
                desk.one_key("enter");
                desk.pause(150);
            }
            if pause {
                desk.one_key("ctrl-z");
                assert_eq!(desk.look().text, first);
            }
            desk.one_key("ctrl-z");
            assert_eq!(desk.look().text, FIELDS);
            desk.one_key("ctrl-y");
            if pause {
                assert_eq!(desk.look().text, first);
                desk.one_key("ctrl-y");
            }
            assert_eq!(desk.look().text, both);
        }
    }
}

#[gpui::test]
async fn a_formula_row_is_saved_before_closing(cx: &mut TestAppContext) {
    save_after_delay(cx);
    let note = "Top\n\n$$\nF = 6\n$$\n\nEnd\n";
    let mut desk = open(note, cx).await;
    let place = note.find('6').expect("value");
    desk.select(&[place..place]);
    desk.one_key("2");
    desk.one_key("ctrl-w");
    desk.cx.run_until_parked();
    assert_eq!(file(&desk.fs).await, note.replace('6', "26"));
}

#[gpui::test]
async fn a_click_in_a_missing_cell_of_a_short_row(cx: &mut TestAppContext) {
    init(false, cx);
    let note = "| a | b | c |\n| --- | --- | --- |\n| 1 |\n| 2 | 3 | 4 |\n\nAfter it.\n";
    let mut desk = open(note, cx).await;
    desk.click("mdlp-cell-0-2");
    assert_eq!(desk.look().field.expect("editing the empty cell").0, "");
    desk.one_key("x");
    desk.one_key("enter");
    assert_eq!(desk.look().text, note.replace("| 1 |", "| 1 |   | x |"));
}

const ROWS: &str =
    "---\ntitle: Rods\n---\n\n| a | b |\n| --- | --- |\n| red | one |\n| blue | two |\n\nEnd.\n";

fn disk(cx: &mut TestAppContext) -> TempTree {
    save_after_delay(cx);
    cx.executor().allow_parking();
    TempTree::new(json!({}))
}

async fn on_disk(folder: &TempTree, cx: &mut TestAppContext) -> (PathBuf, Desk<RealFs>) {
    let root = folder.path();
    let dir = root.join(format!("case-{}", fs::read_dir(root).unwrap().count()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("note.md");
    fs::write(&path, ROWS).unwrap();
    let fs = RealFs::new(None, cx.executor());
    let mut desk = Desk::undrawn(fs, dir.to_str().unwrap(), "note.md", cx).await;
    desk.cx.update(|window, _| window.activate_window());
    desk.pause(400);
    (path, desk)
}

async fn until(desk: &mut Desk<RealFs>, ready: impl Fn(&Desk<RealFs>) -> bool) {
    for _ in 0..200 {
        desk.pause(100);
        if ready(desk) {
            return;
        }
        desk.cx
            .background_executor
            .spawn(async { std::thread::sleep(Duration::from_millis(5)) })
            .await;
    }
    // Looking at the desk draws another frame. Capture both texts before that can change them.
    desk.editor.read_with(&desk.cx, |editor, cx| {
        let handle = editor.buffer().read(cx).as_singleton().unwrap();
        let buffer = handle.read(cx);
        let file = buffer.file().unwrap();
        let path = file.as_local().unwrap().abs_path(cx);
        panic!(
            "file and page did not agree. File {:?}, page {:?}, last saved {:?}, \
             unsaved {}, saving {}, conflict {}, file state {:?}, saved time {:?}",
            fs::read_to_string(path),
            buffer.text(),
            buffer.rope_for_version(buffer.saved_version()).to_string(),
            buffer.is_dirty(),
            buffer.is_being_saved(),
            buffer.has_conflict(),
            file.disk_state(),
            buffer.saved_mtime(),
        );
    });
}

#[gpui::test]
async fn outside_field_change(cx: &mut TestAppContext) {
    let folder = disk(cx);
    let (path, mut desk) = on_disk(&folder, cx).await;
    for (field, old) in [
        ("mdlp-cell-0-0", "red"),
        ("mdlp-property-field-0", "Rods"),
        ("mdlp-add-property", ""),
    ] {
        desk.click(field);
        desk.one_key("end");
        desk.one_key("x");
        let typed = desk.look().text;
        assert!(typed.contains(&format!("{old}x")));
        until(&mut desk, |_| fs::read_to_string(&path).unwrap() == typed).await;
        let fresh = format!("fresh{}", old.len());
        let outside = typed
            .replace(&format!("{old}x"), &fresh)
            .replace(": \n", ":\n");
        fs::write(&path, &outside).unwrap();
        until(&mut desk, |desk| page(&desk.editor, &desk.cx) == outside).await;
        assert_eq!(
            desk.look().field,
            Some((fresh.clone(), vec![fresh.len()..fresh.len()])),
            "{field}"
        );
        desk.one_key("ctrl-z");
        assert_eq!(
            desk.look().field,
            Some((fresh.clone(), vec![fresh.len()..fresh.len()])),
            "{field}"
        );
        desk.one_key("y");
        let written = outside.replace(&fresh, &format!("{fresh}y"));
        assert_eq!(desk.look().text, written, "{field}");
        desk.one_key("ctrl-s");
        until(&mut desk, |_| fs::read_to_string(&path).unwrap() == written).await;
        // The outside words and the letter saved by hand both precede this visit.
        desk.one_key("z");
        assert_eq!(
            desk.look().text,
            outside.replace(&fresh, &format!("{fresh}yz")),
            "{field}"
        );
        desk.one_key("escape");
        assert_eq!(desk.look().text, written, "{field}");
        until(&mut desk, |_| fs::read_to_string(&path).unwrap() == written).await;
    }
}

#[gpui::test]
async fn outside_field_before_typing_and_before_leaving(cx: &mut TestAppContext) {
    let folder = disk(cx);
    for (field, old) in [
        ("mdlp-cell-0-0", "red"),
        ("mdlp-property-field-0", "Rods"),
        ("mdlp-add-property", "x: "),
    ] {
        for key in ["enter", "ctrl-w", "ctrl-s"] {
            let (path, mut desk) = on_disk(&folder, cx).await;
            desk.click(field);
            if old == "x: " {
                desk.one_key("x");
                desk.pause(1600);
            } else {
                desk.one_key("home");
                desk.one_key("right");
            }
            let saved = desk.look().text;
            until(&mut desk, |_| fs::read_to_string(&path).unwrap() == saved).await;
            let outside = saved
                .replace(old, &format!("{}new{}", &old[..1], &old[1..]))
                .replace(": \n", ":\n");
            fs::write(&path, &outside).unwrap();
            until(&mut desk, |desk| page(&desk.editor, &desk.cx) == outside).await;
            desk.pause(400);
            let seen = desk.look();
            assert_eq!(seen.text, outside);
            let expected = format!("{}new{}", &old[..1], &old[1..]);
            assert_eq!(
                seen.field,
                Some((expected.trim_end_matches(": ").into(), vec![1..1])),
                "{field}"
            );
            desk.one_key(key);
            desk.pause(1600);
            assert_eq!(fs::read_to_string(&path).unwrap(), outside, "{field} {key}");
        }
    }
}

#[gpui::test]
async fn outside_field_follows_its_row_and_another_views_undo(cx: &mut TestAppContext) {
    let folder = disk(cx);
    let (path, mut desk) = on_disk(&folder, cx).await;
    desk.does(workspace::SplitRight::default());
    desk.pause(300);
    let other = desk.workspace.read_with(&desk.cx, |workspace, cx| {
        workspace
            .active_item(cx)
            .unwrap()
            .downcast::<Editor>()
            .unwrap()
    });
    assert_ne!(desk.editor, other);
    desk.click("mdlp-cell-0-0");
    desk.one_key("end");
    let above = ROWS.replace("| red", "| green | three |\n| red");
    fs::write(&path, &above).unwrap();
    until(&mut desk, |desk| page(&desk.editor, &desk.cx) == above).await;
    desk.pause(400);
    assert_eq!(desk.look().text, above);
    desk.one_key("x");
    assert_eq!(desk.look().text, above.replace("red", "redx"));
    let sibling = desk.cx.update(|window, cx| {
        if desk
            .editor
            .read(cx)
            .focus_handle(cx)
            .contains_focused(window, cx)
        {
            other
        } else {
            desk.editor.clone()
        }
    });
    write(&sibling, "redx", "brown", &mut desk.cx);
    assert_eq!(desk.look().field, Some(("brown".into(), vec![5..5])));
    sibling.update_in(&mut desk.cx, |editor, window, cx| {
        editor.undo(&editor::actions::Undo, window, cx)
    });
    assert_eq!(desk.look().field, Some(("redx".into(), vec![4..4])));
    desk.one_key("z");
    assert_eq!(desk.look().text, above.replace("red", "redxz"));
}

#[gpui::test]
async fn outside_field_before_the_new_name(cx: &mut TestAppContext) {
    let folder = disk(cx);
    let (path, mut desk) = on_disk(&folder, cx).await;
    desk.click("mdlp-add-property");
    let outside = ROWS.replace("Rods", "Rods\ncolour: red");
    fs::write(&path, &outside).unwrap();
    until(&mut desk, |desk| page(&desk.editor, &desk.cx) == outside).await;
    desk.pause(400);
    desk.one_key("x");
    assert_eq!(
        desk.look().text,
        outside.replace("colour: red", "colour: red\nx: ")
    );
    desk.one_key("ctrl-s");
    desk.pause(400);
    desk.one_key("y");
    desk.one_key("enter");
    desk.one_key("a");
    let expected = outside.replace("colour: red", "colour: red\nxy: a");
    until(&mut desk, |_| {
        fs::read_to_string(&path).unwrap() == expected
    })
    .await;
}

#[gpui::test]
async fn outside_field_row_removed_on_disk(cx: &mut TestAppContext) {
    let folder = disk(cx);
    let (path, mut desk) = on_disk(&folder, cx).await;
    desk.click("mdlp-cell-0-0");
    desk.one_key("end");
    desk.one_key("x");
    let typed = ROWS.replace("red", "redx");
    until(&mut desk, |_| fs::read_to_string(&path).unwrap() == typed).await;
    let outside = ROWS.replace("| red | one |\n", "");
    fs::write(&path, &outside).unwrap();
    until(&mut desk, |desk| page(&desk.editor, &desk.cx) == outside).await;
    desk.one_key("q");
    desk.one_key("enter");
    desk.pause(1600);
    assert_eq!(desk.look().text, outside);
    assert_eq!(fs::read_to_string(path).unwrap(), outside);
}

#[gpui::test]
async fn outside_field_removed(cx: &mut TestAppContext) {
    let folder = disk(cx);
    for (field, gone, replacement) in [
        ("mdlp-cell-0-0", "| redx | one |\n", ""),
        (
            "mdlp-cell-0-0",
            "| a | b |\n| --- | --- |\n| redx | one |\n| blue | two |\n",
            "| b |\n| --- |\n| one |\n| two |\n",
        ),
        (
            "mdlp-cell-0-0",
            "| a | b |\n| --- | --- |\n| redx | one |\n| blue | two |\n",
            "",
        ),
        ("mdlp-property-field-0", "title: Rodsx\n", ""),
        ("mdlp-property-field-0", "title:", "date:"),
        ("mdlp-add-property", "x: \n", ""),
        ("mdlp-add-property", "---\ntitle: Rods\nx: \n---\n", ""),
    ] {
        let (path, mut desk) = on_disk(&folder, cx).await;
        desk.cx
            .update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("pasted".into())));
        desk.click(field);
        desk.one_key("end");
        desk.one_key("x");
        desk.pause(1600);
        let saved = desk.look().text;
        until(&mut desk, |_| fs::read_to_string(&path).unwrap() == saved).await;
        assert!(saved.contains(gone), "{saved}");
        let outside = saved.replace(gone, replacement);
        fs::write(&path, &outside).unwrap();
        until(&mut desk, |desk| page(&desk.editor, &desk.cx) == outside).await;
        desk.pause(500);
        assert_eq!(desk.look().text, outside);
        assert_eq!(desk.look().field, None, "{field} {gone}");
        for key in [
            "q",
            "enter",
            "tab",
            "shift-tab",
            "backspace",
            "delete",
            "ctrl-v",
        ] {
            desk.one_key(key);
            assert_eq!(desk.look().text, outside, "{field} {key}");
        }
        desk.one_key("ctrl-end");
        desk.one_key("z");
        assert_eq!(desk.look().text, format!("{outside}z"));
    }
}
