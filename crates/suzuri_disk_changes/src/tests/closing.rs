//! An answer covers only the words in the question.

use super::starts::{Program, open_file};
use super::*;
use anyhow::ensure;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    Tab,
    Tabs,
    Window,
    WindowWithUntitled,
    Twice,
    Autosave,
    ForceQuit,
    WriteAndQuit,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum During {
    Nothing,
    Type,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Outcome {
    AskAgain,
    Stay,
    Discard,
    Written,
}

#[gpui::test]
async fn nothing_is_closed_unasked_and_nothing_asked_twice(cx: &mut TestAppContext) {
    use During::*;
    use Outcome::*;
    use Way::*;

    let mut faults = vec![];
    for (way, during, outcome) in [
        (Tabs, Type, AskAgain),
        (Window, Type, AskAgain),
        (WindowWithUntitled, Type, AskAgain),
        (Tab, Type, Stay),
        (Twice, Nothing, AskAgain),
        (Tabs, Nothing, Discard),
        (Window, Nothing, Discard),
        (WindowWithUntitled, Nothing, Discard),
        (Tab, Nothing, Discard),
        (Autosave, Type, Written),
        (ForceQuit, Nothing, Discard),
        (WriteAndQuit, Nothing, Written),
    ] {
        let mut app = cx.new_app();
        if let Err(error) = close(way, during, outcome, &mut app).await {
            faults.push(format!("{way:?} {during:?}: {error:#}"));
        }
        app.quit();
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

async fn close(way: Way, during: During, outcome: Outcome, app: &mut TestAppContext) -> Result<()> {
    use Way::*;

    let program = Program::new(app).await;
    let is_window = matches!(way, Window | WindowWithUntitled);
    app.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.workspace.autosave = Some(if way == Autosave {
                    AutosaveSetting::AfterDelay {
                        milliseconds: settings::DelayMs(1000),
                    }
                } else {
                    AutosaveSetting::Off
                });
                // A window that can restore its dirty buffers needs no question.
                if is_window {
                    settings
                        .session
                        .get_or_insert_default()
                        .restore_unsaved_buffers = Some(false);
                }
            });
        });
    });
    let (workspace, mut cx) = program.open(&[path!("/notes")], app).await;
    let pane = workspace.read_with(&cx, |workspace, _| workspace.active_pane().clone());
    let other = open_file(&workspace, path!("/notes/other.md"), &mut cx).await;
    write(&other, "Second.", "Other.", &mut cx);
    let note = if way == WindowWithUntitled {
        workspace
            .update_in(&mut cx, |workspace, window, cx| {
                Editor::new_in_workspace(workspace, window, cx)
            })
            .await?
    } else {
        open_file(&workspace, path!("/notes/note.md"), &mut cx).await
    };
    let original = if way == WindowWithUntitled { "" } else { NOTE };
    write(&note, "", "Mine. ", &mut cx);
    if way == Twice {
        // A pane coalesces tabs with the same file entry. An untitled note
        // can have two tabs, each of which initially sees the other.
        let third = workspace
            .update_in(&mut cx, |workspace, window, cx| {
                Editor::new_in_workspace(workspace, window, cx)
            })
            .await?;
        write(&third, "", "Shared.", &mut cx);
        let copy = third
            .update_in(&mut cx, |editor, window, cx| {
                editor.clone_on_split(None, window, cx)
            })
            .await
            .unwrap();
        pane.update_in(&mut cx, |pane, window, cx| {
            pane.add_item(Box::new(copy), true, true, None, window, cx);
        });
        ensure!(pane.read_with(&cx, |pane, _| pane.items_len()) == 4);
    }
    cx.run_until_parked();
    ensure!(page(&note, &cx) == format!("Mine. {original}"));
    ensure!(page(&other, &cx) == NOTE.replace("Second.", "Other."));
    if is_window {
        let window = cx.windows()[0].downcast::<MultiWorkspace>().unwrap();
        window.update(&mut cx, |multi, window, cx| {
            multi.close_window(&workspace::CloseWindow, window, cx);
        })?;
    } else if way == Tab {
        let task = close_tab(&workspace, &mut cx);
        cx.read(|cx| task.detach_and_log_err(cx));
    } else {
        if way == Autosave {
            // Type in the active (last) tab while the first is being saved.
            program.fs.set_flushing_takes(Duration::from_millis(100));
        }
        let intent = match way {
            ForceQuit => SaveIntent::Skip,
            WriteAndQuit => SaveIntent::SaveAll,
            _ => SaveIntent::Close,
        };
        workspace.update_in(&mut cx, |workspace, window, cx| {
            workspace.close_all_items_and_panes(
                &workspace::CloseAllItemsAndPanes {
                    save_intent: Some(intent),
                },
                window,
                cx,
            );
        });
    }
    cx.run_until_parked();
    let question = cx.pending_prompt();
    match way {
        Autosave | ForceQuit | WriteAndQuit => {
            ensure!(question.is_none(), "unexpected {question:?}")
        }
        Tab => ensure!(
            question
                .as_ref()
                .is_some_and(|(message, _)| message.contains("note.md")),
            "{question:?}"
        ),
        _ => {
            let names = if way == WindowWithUntitled {
                "other.md\nuntitled"
            } else {
                "note.md\nother.md"
            };
            ensure!(
                question.as_ref().is_some_and(|(_, detail)| detail == names),
                "{question:?}"
            );
        }
    }
    let latest = format!("Mine. Later. {original}");
    if during == During::Type {
        write(&note, "Mine. ", "Mine. Later. ", &mut cx);
        ensure!(page(&note, &cx) == latest);
    }
    if question.is_some() {
        cx.simulate_prompt_answer(if way == Tab {
            "Don't Save"
        } else {
            "Discard all"
        });
        cx.run_until_parked();
    }
    if outcome == Outcome::AskAgain {
        ensure!(
            cx.has_pending_prompt(),
            "no question about the remaining text"
        );
        let active = workspace
            .read_with(&cx, |ws, cx| ws.active_item_as::<Editor>(cx))
            .unwrap();
        let wanted = if way == Twice { "Shared." } else { &latest };
        ensure!(page(&active, &cx) == wanted, "asked about the wrong text");
        if !is_window {
            ensure!(pane.read_with(&cx, |pane, _| pane.items_len()) == 1);
        }
        cx.simulate_prompt_answer("Don't Save");
    }
    wait(SETTLED, &cx);
    ensure!(
        !cx.has_pending_prompt(),
        "extra question {:?}",
        cx.pending_prompt()
    );
    if is_window {
        ensure!(cx.windows().is_empty(), "window stayed open");
    } else {
        let stays = outcome == Outcome::Stay;
        let count = pane.read_with(&cx, |pane, _| pane.items_len());
        let expected = if way == Tab {
            1 + usize::from(stays)
        } else {
            0
        };
        ensure!(count == expected, "{count} tabs left, wanted {expected}");
        if stays {
            ensure!(page(&note, &cx) == latest, "lost the new words");
        }
    }
    let (store, fs) = app.update(|cx| KeptVersions::store(cx)).unwrap();
    let saves = outcome == Outcome::Written;
    for (path, changed) in [
        (
            path!("/notes/note.md"),
            if way == Autosave {
                latest
            } else {
                format!("Mine. {NOTE}")
            },
        ),
        (path!("/notes/other.md"), NOTE.replace("Second.", "Other.")),
    ] {
        let text = fs.load(path.as_ref()).await?;
        ensure!(
            text == if saves { &changed } else { NOTE },
            "{path}: {text:?}"
        );
        ensure!(
            store.versions(fs.as_ref(), path.as_ref()).await?.is_empty(),
            "kept {path}"
        );
    }
    ensure!(kept_lines(&cx).is_empty(), "showed a line");
    Ok(())
}
