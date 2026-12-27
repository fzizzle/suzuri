use super::*;
use std::fs;

fn save_after_delay(cx: &mut TestAppContext) {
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
async fn the_note_undoes_one_visit_even_after_an_autosave(cx: &mut TestAppContext) {
    save_after_delay(cx);
    for field in ["mdlp-cell-0-0", "mdlp-property-field-0"] {
        let mut desk = open(FIELDS, cx).await;
        desk.click(field);
        desk.one_key("end");
        desk.one_key("a");
        desk.pause(1500);
        desk.one_key("b");
        desk.one_key("left");
        desk.one_key("x");
        assert!(desk.look().text.contains("axb"));
        desk.one_key("enter");
        desk.pause(150);
        desk.one_key("ctrl-z");
        assert_eq!(desk.look().text, FIELDS);
        desk.one_key("ctrl-y");
        assert!(desk.look().text.contains("axb"));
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

#[gpui::test]
async fn the_words_of_a_field_are_never_lost_in_a_cell(cx: &mut TestAppContext) {
    check_field(cx, "mdlp-cell-0-0", "| 1 |", "| 1j |", 43).await;
}

#[gpui::test]
async fn the_words_of_a_field_are_never_lost_in_an_empty_cell(cx: &mut TestAppContext) {
    check_field(cx, "mdlp-cell-1-0", "|   |", "| j |", 42).await;
}

#[gpui::test]
async fn the_words_of_a_field_are_never_lost_in_a_property_value(cx: &mut TestAppContext) {
    check_field(cx, "mdlp-property-field-0", "Rods", "Rodsj", 29).await;
}

#[gpui::test]
async fn the_words_of_a_field_are_never_lost_in_a_new_property_name(cx: &mut TestAppContext) {
    check_field(cx, "mdlp-add-property", "Rods\n", "Rods\nj: \n", 43).await;
}

/// Where these keys can write, including the two letters after the interruption.
/// Check the whole file: finding the letters somewhere in it is not enough.
async fn check_field(
    cx: &mut TestAppContext,
    field: &'static str,
    old: &str,
    with_letter: &str,
    expected_cases: usize,
) {
    save_after_delay(cx);
    let note = "---\ntitle: Rods\n---\n\nTop.\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n|   | 3 |\n\n## Question 1\n\nState the law.\n\n### Answer\n\nIt is $q = k T$.\n";
    let list = note.replace("title:", "tags: [red, blue]\ntitle:");
    let tall = note.replace(
        "|   | 3 |",
        &format!("|   | 3 |{}", "\n| 4 | 5 |".repeat(22)),
    );
    let near_end = note.replace(
        "| 1 | 2 |",
        &format!("{}| 1 | 2 |", "| 4 | 5 |\n".repeat(36)),
    );
    let heading = note
        .replace("---\n\nTop.", "---\n# Law\n\nTop.")
        .replacen("\n\n##", "\n##", 1);
    let text = note
        .replace("---\n\nTop.", "---\nTop.")
        .replacen("\n\n##", "\nBelow.\n\n##", 1);
    let picture = note.replace("Top.", "Top.\n\n![Rod](rod.png)");
    let short = note.replace("|   | 3 |", "|   | 3 |\n| short |");
    let mut faults = vec![];
    let mut completed = 0;
    let cell = field.contains("cell");
    let name = field == "mdlp-add-property";
    let last = note.split_once("\n\n##").unwrap().0;
    let long = last.replace("Top.", &"A beam carries a load.\n\n".repeat(2500));
    for way in [
        "undo cell",
        "menu",
        "menu copy",
        "paste cells",
        "plus",
        "erase below",
        "fast last",
        "fast long",
        "fast accent",
        "fast undo",
        "fast below",
        "heading below",
        "text below",
        "short row",
        "f7 below",
        "last",
        "read twice",
        "question",
        "focus away",
        "line",
        "menu on cell",
        "menu on picture",
        "menu on words",
        "list click",
        "list value",
        "list f7",
        "list f9",
        "list read",
        "list tab",
        "separator",
        "duplicate colon",
        "hash",
        "dash",
        "unclosed",
        "list",
        "colon",
        "late lock",
        "f7",
        "other sheet",
        "exam",
        "ctrl-e",
        "lock",
        "file lock",
        "f9",
        "click",
        "tab",
        "shift-tab",
        "enter",
        "escape",
        "ctrl-w",
        "ctrl-s",
        "blur",
        "words",
        "row",
        "block",
        "split",
        "duplicate",
    ] {
        let at_end = matches!(
            way,
            "last" | "fast last" | "fast long" | "fast accent" | "fast undo"
        );
        if (way == "erase below" && field != "mdlp-cell-0-0")
            || (!name
                && (way.starts_with("list")
                    || matches!(
                        way,
                        "duplicate"
                            | "colon"
                            | "duplicate colon"
                            | "separator"
                            | "hash"
                            | "dash"
                            | "unclosed"
                    )))
            || (!cell
                && (at_end
                    || matches!(
                        way,
                        "question"
                            | "undo cell"
                            | "menu"
                            | "menu copy"
                            | "paste cells"
                            | "plus"
                            | "focus away"
                            | "short row"
                    )))
        {
            continue;
        }
        let off_screen =
            cell && matches!(way, "question" | "focus away" | "line" | "enter" | "escape");
        let note = if off_screen {
            tall.as_str()
        } else if way == "erase below" {
            near_end.as_str()
        } else if way == "menu on picture" {
            picture.as_str()
        } else if way == "heading below" {
            heading.as_str()
        } else if matches!(way, "text below" | "fast below") {
            text.as_str()
        } else if way == "short row" {
            short.as_str()
        } else if way.starts_with("list") {
            list.as_str()
        } else if way == "fast long" {
            long.as_str()
        } else if at_end {
            last
        } else {
            note
        };
        let mut desk = open(note, cx).await;
        let mut other = if matches!(way, "other sheet" | "focus away") {
            desk.does(workspace::SplitRight::default());
            let other = desk.workspace.read_with(&desk.cx, |workspace, cx| {
                workspace
                    .active_item(cx)
                    .unwrap()
                    .downcast::<Editor>()
                    .unwrap()
            });
            Some(other)
        } else {
            None
        };
        if matches!(way, "f7 below" | "erase below") {
            desk.one_key("ctrl-end");
        } else if way == "fast long" {
            // Centre the table so the bottom cell can be clicked too.
            let table = note.find("| a |").expect("the last table");
            desk.select(&[table..table]);
        }
        desk.click(if way == "erase below" {
            "mdlp-cell-36-0"
        } else {
            field
        });
        desk.one_key("end");
        desk.one_key("j");
        let mut expected = note.replacen(old, with_letter, 1);
        assert_eq!(
            desk.editor
                .read_with(&desk.cx, |editor, cx| editor.text(cx)),
            expected,
            "{way} {field}"
        );
        if let Some(other) = &mut other
            && desk
                .cx
                .update(|window, cx| other.read(cx).focus_handle(cx).contains_focused(window, cx))
        {
            std::mem::swap(other, &mut desk.editor);
        }
        let scroll = off_screen.then(|| desk.look().scroll);
        match way {
            "undo cell" => {
                desk.one_key("tab");
                desk.pause(150);
                desk.one_key("ctrl-z");
            }
            "menu" | "menu copy" => {
                let at = desk.cx.debug_bounds(field).unwrap().center();
                let right = gpui::MouseButton::Right;
                desk.cx.simulate_mouse_down(at, right, Default::default());
                desk.cx.simulate_mouse_up(at, right, Default::default());
                desk.pause(200);
                if way == "menu copy" {
                    desk.click("MENU_ITEM-Copy");
                } else {
                    let row = desk.cx.debug_bounds("MENU_ITEM-Row").unwrap().center();
                    desk.cx.simulate_mouse_move(row, None, Default::default());
                    desk.pause(250);
                    desk.click("MENU_ITEM-Add Below");
                }
            }
            "plus" => desk.click("mdlp-add-row"),
            "paste cells" => {
                let from = desk.cx.debug_bounds("mdlp-cell-1-1").unwrap().center();
                let to = desk.cx.debug_bounds("mdlp-cell-0-0").unwrap().center();
                let left = gpui::MouseButton::Left;
                desk.cx.simulate_mouse_down(from, left, Default::default());
                desk.pause(150);
                desk.cx.simulate_mouse_move(to, left, Default::default());
                desk.cx.simulate_mouse_up(to, left, Default::default());
                desk.pause(150);
                desk.cx.update(|_, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string("u\tv\nw\ty".into()))
                });
                desk.one_key("ctrl-v");
                let pasted = note.replace("| 1 | 2 |\n|   | 3 |", "| u | v |\n| w | y |");
                assert_eq!(desk.look().text, pasted, "{field}");
            }
            "erase below" => desk.one_key("escape"),
            "heading below" | "fast last" | "fast long" | "fast accent" | "fast undo"
            | "fast below" => desk.one_key(if name { "shift-tab" } else { "enter" }),
            "f7 below" | "last" | "short row" => desk.one_key("f7"),
            "focus away" => {
                let other = other.expect("second pane");
                other.update_in(&mut desk.cx, |editor, window, cx| {
                    window.focus(&editor.focus_handle(cx), cx);
                });
                if Some(desk.look().scroll) != scroll {
                    faults.push(format!("{field}: the note scrolled on losing focus"));
                }
                desk.editor.update_in(&mut desk.cx, |editor, window, cx| {
                    window.focus(&editor.focus_handle(cx), cx);
                });
            }
            "question" | "line" | "read twice" | "text below" => {
                desk.one_key(match way {
                    "question" => "shift-f7",
                    "line" | "text below" => "ctrl-p",
                    _ => "ctrl-e",
                });
                desk.pause(400);
                // Ctrl+P makes room in the page until Escape. The question floats above it.
                if way == "question" {
                    if Some(desk.look().scroll) != scroll {
                        faults.push(format!("{field}: the note scrolled on asking"));
                    }
                    let row = desk.cx.debug_bounds(field).expect("the cell");
                    let input = desk
                        .cx
                        .debug_bounds("mdlp-question-box")
                        .expect("the question");
                    if input.bottom() > row.center().y
                        || input.bottom() < row.top() - row.size.height
                    {
                        faults.push(format!(
                            "{field}: the question at {input:?} left its row at {row:?}"
                        ));
                    }
                }
                desk.one_key(if way == "read twice" {
                    "ctrl-e"
                } else {
                    "escape"
                });
                desk.pause(300);
            }
            "menu on cell" | "menu on picture" | "menu on words" => {
                desk.pause(150);
                let at = match way {
                    "menu on cell" => desk
                        .cx
                        .debug_bounds("mdlp-cell-0-1")
                        .expect("another cell")
                        .center(),
                    "menu on picture" => desk
                        .cx
                        .debug_bounds("MDLP-IMAGE-rod.png")
                        .expect("picture")
                        .center(),
                    _ => on_words("Top.", &mut desk),
                };
                let button = gpui::MouseButton::Right;
                desk.cx.simulate_mouse_down(at, button, Default::default());
                desk.cx.simulate_mouse_up(at, button, Default::default());
                desk.pause(400);
                if !desk
                    .editor
                    .read_with(&desk.cx, |editor, _| editor.has_mouse_context_menu())
                {
                    faults.push(format!("{field} {way}: the menu closed"));
                }
                desk.one_key("escape");
                desk.pause(150);
            }
            "other sheet" => {
                let other = other.expect("second pane");
                other.update_in(&mut desk.cx, |editor, window, cx| {
                    markdown_live_preview::lay_sheet(editor, multi_buffer::Anchor::Min, window, cx)
                });
            }
            "exam" => {
                desk.does(ToggleReadingMode);
                desk.does(suzuri_clock::AnExam);
                desk.one_key("enter");
                desk.pause(1000);
                assert!(
                    desk.editor
                        .read_with(&desk.cx, |editor, _| suzuri_clock::is_under_way(editor))
                );
            }
            "late lock" => {}
            "file lock" => desk.editor.update(&mut desk.cx, |editor, cx| {
                let buffer = editor.buffer().read(cx).as_singleton().unwrap();
                buffer.update(cx, |buffer, cx| {
                    buffer.set_capability(language::Capability::ReadOnly, cx)
                });
            }),
            "lock" => desk.editor.update(&mut desk.cx, |editor, cx| {
                editor.set_read_only(true);
                cx.notify();
            }),
            "click" => desk.click(if cell {
                "mdlp-property-field-0"
            } else {
                "mdlp-cell-0-0"
            }),
            "split" => desk.does(workspace::SplitRight::default()),
            "blur" => {
                desk.cx.deactivate_window();
                desk.pause(200);
                desk.cx.update(|window, _| window.activate_window());
            }
            "words" | "row" | "block" => {
                let target = match way {
                    "words" => "j",
                    "row" => expected.lines().find(|line| line.contains('j')).unwrap(),
                    _ if cell => {
                        &expected[expected.find('|').unwrap()..expected.find("\n\n##").unwrap()]
                    }
                    _ => &expected[..expected.find("\n\nTop").unwrap()],
                };
                let replacement = if way == "words" { "fresh" } else { "" };
                let start = MultiBufferOffset(expected.find(target).unwrap());
                desk.editor.update(&mut desk.cx, |editor, cx| {
                    editor.buffer().update(cx, |buffer, cx| {
                        buffer.edit([(start..start + target.len(), replacement)], None, cx)
                    });
                });
                expected = expected.replacen(target, replacement, 1);
                if way != "words" {
                    // The source is gone. Resume at an explicit cursor (see outside_field_removed).
                    desk.pause(200);
                    desk.one_key("ctrl-end");
                }
            }
            "duplicate" | "duplicate colon" | "separator" | "hash" | "dash" | "unclosed" => {
                desk.one_key("backspace");
                desk.cx.simulate_input(match way {
                    "separator" => "status:",
                    "duplicate colon" => "title:",
                    "hash" => "#idea",
                    "dash" => "- idea",
                    "unclosed" => r#""abc"#,
                    _ => "title",
                });
                desk.one_key("enter");
                expected = note.into();
            }
            key if key.starts_with("list") => {
                desk.one_key("backspace");
                for key in ["t", "a", "g", "s"] {
                    desk.one_key(key);
                }
                desk.one_key(if way == "list tab" { "tab" } else { "enter" });
                desk.pause(150);
                match way {
                    "list click" | "list value" => {
                        desk.click(if way == "list click" {
                            "mdlp-cell-0-0"
                        } else {
                            "mdlp-property-field-1"
                        });
                        desk.one_key("end");
                    }
                    "list f7" => desk.one_key("f7"),
                    "list f9" => desk.one_key("f9"),
                    "list read" => {
                        desk.one_key("ctrl-e");
                        desk.pause(300);
                        desk.one_key("ctrl-e");
                    }
                    _ => {}
                }
                expected = note.into();
            }
            "colon" => {
                desk.cx.simulate_input(":b");
                desk.one_key("ctrl-s");
                desk.one_key("enter");
            }
            key => desk.one_key(key),
        }
        if matches!(way, "escape" | "erase below") {
            expected = note.into();
        }
        let before = desk.look();
        if matches!(way, "heading below" | "text below" | "short row") {
            assert_eq!(
                before.text, expected,
                "{field} {way}: leaving alone changed the note"
            );
        }
        if let Some(scroll) = scroll {
            let moves = matches!(way, "enter" | "escape");
            if (before.scroll != scroll) != moves {
                faults.push(format!(
                    "{field} {way}: scroll {scroll} to {}",
                    before.scroll
                ));
            }
        }
        let open = before.field.as_ref().map(|(words, _)| words.as_str());
        if way == "late lock" {
            // A last key arrives before the lock notification reaches the field.
            desk.editor
                .update(&mut desk.cx, |editor, _| editor.set_read_only(true));
        }
        if way == "short row" {
            desk.one_key("space");
        }
        if way.starts_with("fast ") {
            // Let the entire word arrive before the first letter can be parsed.
            desk.editor.update(&mut desk.cx, |editor, cx| {
                let buffer = editor.buffer().read(cx).as_singleton().expect("one note");
                buffer.update(cx, |buffer, _| buffer.set_sync_parse_timeout(None));
            });
            if way == "fast accent" {
                use gpui::EntityInputHandler as _;
                let marked = if field == "mdlp-cell-0-0" { "´" } else { "e" };
                desk.editor.update_in(&mut desk.cx, |editor, window, cx| {
                    editor.replace_and_mark_text_in_range(None, marked, None, window, cx);
                    editor.replace_text_in_range(None, "é", window, cx);
                });
                desk.cx.simulate_input("lan");
            } else {
                if way == "fast undo" {
                    desk.editor.update(&mut desk.cx, |editor, cx| {
                        editor.finalize_last_transaction(cx)
                    });
                    desk.one_key("h");
                    desk.one_key("ctrl-z");
                }
                desk.cx.simulate_input("hello");
            }
        } else if way == "erase below" {
            desk.one_key("a");
            desk.one_key("b");
            desk.one_key("backspace");
        } else {
            desk.one_key("z");
            if off_screen && Some(desk.look().scroll) == scroll {
                faults.push(format!("{field} {way}: the first letter stayed off screen"));
            }
            desk.one_key("x");
        }
        if way == "late lock" {
            for key in ["enter", "f7", "f9", "ctrl-e"] {
                desk.one_key(key);
                let pending = desk.look();
                assert_eq!(pending.text, expected, "{field} {key}");
                assert!(
                    pending
                        .field
                        .as_ref()
                        .is_some_and(|(text, _)| text.ends_with("jzx")),
                    "{field} {key} {:?}",
                    pending.field
                );
                assert!(pending.covered.is_none());
                desk.cx.update(|window, cx| {
                    assert!(
                        !markdown_live_preview::reading::is_window_reading(
                            window.window_handle().window_id(),
                            cx
                        ),
                        "{field} {key}"
                    );
                });
            }
            desk.editor.update(&mut desk.cx, |editor, cx| {
                editor.set_read_only(false);
                cx.notify();
            });
            desk.one_key("enter");
            expected = expected.replacen("j", "jzx", 1);
        }
        let seen = desk.look();
        let here = seen.field.as_ref().map(|(words, _)| words.as_str());
        let after = if cell {
            if way == "last" {
                format!("{expected}\n\nzx")
            } else {
                // Words below a table need a blank line on both sides.
                expected.replacen("\n\n##", "\n\nzx\n\n##", 1)
            }
        } else {
            expected.replacen("---\n\nTop.", "---\nzx\nTop.", 1)
        };
        let wanted = match way {
            "undo cell" => note.replacen(old, &with_letter.replace('j', "zx"), 1),
            "menu" | "plus" => {
                let cell = if way == "menu" && field == "mdlp-cell-0-0" {
                    " 2 |"
                } else {
                    " 3 |"
                };
                expected.replacen(cell, &format!("{cell}\n| zx |   |"), 1)
            }
            "paste cells" => note.replace("| 1 | 2 |\n|   | 3 |", "| zx |  |\n|  |  |"),
            "erase below" => expected.replacen("\n\n##", "\n\na\n\n##", 1),
            "fast last" | "fast long" | "fast undo" => format!("{expected}\n\nhello"),
            "fast accent" => format!("{expected}\n\nélan"),
            "fast below" if cell => expected.replace("\nBelow.", "\n\nhello\n\nBelow."),
            "fast below" => expected.replace("\nTop.", "\nhello\n\nTop."),
            "heading below" if cell => expected.replacen("\n##", "\n\nzx\n\n##", 1),
            "heading below" => expected.replace("\n# Law", "\nzx\n\n# Law"),
            "text below" if cell => expected.replace("\nBelow.", "\n\nzx\n\nBelow."),
            "text below" => expected.replace("\nTop.", "\nzx\n\nTop."),
            "short row" => expected.replacen("\n\n##", "\n\n zx\n\n##", 1),
            "ctrl-w" => {
                assert!(desk.workspace.read_with(&desk.cx, |workspace, cx| {
                    workspace.active_item(cx).is_none()
                }));
                expected.clone()
            }
            "lock" | "file lock" | "exam" | "ctrl-e" => {
                assert!(
                    desk.editor
                        .read_with(&desk.cx, |editor, cx| editor.read_only(cx)),
                    "{field} {way}"
                );
                expected.clone()
            }
            "late lock" => expected.clone(),
            "split" => expected.replacen("---\n\nTop.", "---\nzx\n\nTop.", 1),
            "menu on words" => expected.replace("Top.", "Top.zx"),
            "row" | "block" => format!("{expected}zx"),
            "click" | "list click" | "list value" => {
                let target = if cell || way == "list value" {
                    "Rods"
                } else {
                    "1"
                };
                expected.replacen(target, &format!("{target}zx"), 1)
            }
            "tab" | "shift-tab" if cell => {
                let target = match (field, way) {
                    ("mdlp-cell-0-0", "tab") => "2",
                    ("mdlp-cell-0-0", _) => "b",
                    (_, "tab") => "3",
                    _ => "2",
                };
                expected.replacen(target, &format!("{target}zx"), 1)
            }
            "enter" if name => expected.replace("j: ", "j: zx"),
            "list" | "list tab" => expected.replace("Rods\n", "Rods\ntagszx: \n"),
            "duplicate" | "duplicate colon" => expected.replace("Rods", "Rodszx"),
            "colon" => expected.replace("j: ", r#""j:b": zx"#),
            "separator" | "hash" | "dash" | "unclosed" => {
                let key = match way {
                    "separator" => "status",
                    "hash" => r##""#idea""##,
                    "dash" => r#""- idea""#,
                    _ => r#""\"abc""#,
                };
                expected.replace("Rods\n", &format!("Rods\n{key}: zx\n"))
            }
            "ctrl-s" | "blur" => expected.replacen("j", "jzx", 1),
            "words" => expected.replacen("fresh", "freshzx", 1),
            _ => after,
        };
        // The locked file cannot be saved until the lock is lifted.
        if way == "file lock" {
            desk.editor.update(&mut desk.cx, |editor, cx| {
                let buffer = editor.buffer().read(cx).as_singleton().unwrap();
                buffer.update(cx, |buffer, cx| {
                    buffer.set_capability(language::Capability::ReadWrite, cx)
                });
            });
            desk.one_key("ctrl-s");
        }
        if way == "lock" {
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
            || (matches!(way, "list" | "list tab") && open != Some("tags"))
            // A sheet treats the properties and the first paragraph as one piece.
            || (way == "f7" && before.covered != Some(if cell { 11 } else if name { 7 } else { 6 }))
            || (matches!(way, "lock" | "file lock" | "other sheet" | "f7" | "ctrl-e")
                && open.is_some_and(|text| text != before.text))
        {
            faults.push(format!(
                "{field} {way}: {:?} {:?} -> {:?}, saved {}",
                before.selections,
                before.covered,
                seen.text,
                filed(&saved) == filed(&seen.text)
            ));
        }
        if !cell && !name && matches!(way, "enter" | "tab" | "shift-tab" | "escape") {
            desk.one_key("ctrl-end");
            desk.one_key("z");
            assert_eq!(desk.look().text, format!("{}z", seen.text), "{way}");
        }
        desk.cx.update(|window, _| window.remove_window());
        completed += 1;
    }
    assert_eq!(completed, expected_cases, "{field}");
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}
