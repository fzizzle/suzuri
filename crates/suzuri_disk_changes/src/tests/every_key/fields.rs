use super::*;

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
async fn escape_after_autosave_gives_up_the_whole_visit(cx: &mut TestAppContext) {
    save_after_delay(cx);
    for field in [
        "mdlp-cell-0-0",
        "mdlp-property-field-0",
        "mdlp-add-property",
    ] {
        let mut desk = open(FIELDS, cx).await;
        desk.click(field);
        desk.one_key("end");
        desk.one_key("x");
        desk.pause(1400);
        assert!(file(&desk.fs).await.contains('x'));
        assert!(desk.look().field.is_some());
        desk.one_key("y");
        desk.one_key("escape");
        desk.pause(1400);
        assert_eq!(desk.look().text, FIELDS);
        assert_eq!(file(&desk.fs).await, FIELDS);
    }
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
async fn typing_after_enter_in_a_property_does_not_make_a_line(cx: &mut TestAppContext) {
    init(false, cx);
    for leave in ["enter", "tab", "shift-tab", "escape"] {
        let mut desk = open(FIELDS, cx).await;
        desk.click("mdlp-property-field-0");
        desk.one_key("end");
        desk.one_key("q");
        desk.one_key(leave);
        desk.pause(150);
        desk.one_key("z");
        let expected = if leave == "escape" {
            FIELDS.to_owned()
        } else {
            FIELDS.replace("Rods", "Rodsq")
        };
        assert_eq!(desk.look().text, expected, "{leave}");
        desk.one_key("ctrl-end");
        desk.one_key("z");
        assert_eq!(desk.look().text, format!("{expected}z"), "{leave}");
    }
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
