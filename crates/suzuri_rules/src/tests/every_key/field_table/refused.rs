//! The last letters can arrive in the same update as a lock or a cover.

use super::super::controls::State;
use super::*;
use markdown_live_preview::{LayerOwner, hide_on_page, set_page_layer};
use suzuri_kept::{KeptEvent, KeptVersions, Why};
use workspace::notifications::NotificationId;

fn says_why(desk: &Desk) -> bool {
    desk.workspace.read_with(&desk.cx, |workspace, _| {
        workspace.has_notification(&NotificationId::Named("unwritten-field".into()))
    })
}

async fn held(desk: &Desk) -> Vec<String> {
    let (store, fs) = desk
        .editor
        .read_with(&desk.cx, |_, cx| KeptVersions::store(cx).unwrap());
    let mut notes = Vec::new();
    for kept in store
        .untold(fs.as_ref(), path!("/notes/note.md").as_ref())
        .await
        .unwrap()
    {
        notes.push(fs.load(&kept.path).await.unwrap());
    }
    notes
}

fn lift(desk: &mut Desk, state: State) {
    desk.editor.update_in(&mut desk.cx, |editor, window, cx| {
        match state {
            State::Exam => hide_on_page(editor, vec![], window, cx),
            State::Paper => set_page_layer(editor, LayerOwner::Paper, None, cx),
            State::Locked => editor.set_read_only(false),
            _ => unreachable!(),
        }
        cx.notify();
    });
}

async fn first_letter(kind: FieldKind, cx: &mut TestAppContext) -> (Desk, String, String) {
    let (selector, old, with_letter) = field_case(kind);
    let note = note_for(Save, false);
    let mut desk = open_note(&note, cx, Desk::settle).await;
    desk.press_field(selector);
    desk.one_key("end");
    desk.one_key("j");
    // Save the first letter so closing a locked file needs no separate decision.
    desk.settle(1600);
    let written = note.replacen(old, with_letter, 1);
    let wanted = written.replacen('j', "jzx", 1);
    assert_eq!(page(&desk.editor, &desk.cx), written);
    (desk, written, wanted)
}

async fn refused(kind: FieldKind, state: State, cx: &mut TestAppContext) -> (Desk, String, String) {
    let (mut desk, written, wanted) = first_letter(kind, cx).await;
    last_letters(&mut desk, state);
    let seen = desk.see();
    assert_eq!(seen.text, written, "{kind:?} {state:?}");
    assert!(
        seen.in_sight
            && seen
                .field
                .as_ref()
                .is_some_and(|(words, _)| words.ends_with("jzx")),
        "{kind:?} {state:?} {seen:?}"
    );
    (desk, written, wanted)
}

fn last_letters(desk: &mut Desk, state: State) {
    let input = desk.focused_input().unwrap();
    desk.cx.update(|window, cx| {
        input.update(cx, |field, cx| field.insert("zx", window, cx));
        desk.editor
            .update(cx, |editor, cx| state.lay(editor, window, cx));
    });
}

#[gpui::test]
async fn refused_words_warn_if_even_a_copy_cannot_be_kept(cx: &mut TestAppContext) {
    save_after_delay(cx);
    let (mut desk, written, _) = first_letter(Cell, cx).await;
    // A file stands where the folder for kept versions should go.
    desk.cx
        .update(|_, cx| KeptVersions::init(path!("/notes/note.md").into(), desk.fs.clone(), cx));
    last_letters(&mut desk, State::Locked);
    let seen = desk.see();
    assert_eq!(seen.text, written);
    assert!(seen.field.is_some_and(|(words, _)| words.ends_with("jzx")));
    assert!(says_why(&desk));
    assert_eq!(
        desk.workspace.read_with(&desk.cx, |workspace, _| workspace
            .notification_views()
            .len()),
        2,
        "the lock and the failed copy"
    );
    desk.one_key("q");
    cx.quit();
}

#[gpui::test]
async fn refused_words_still_have_their_warning_when_a_duplicate_name_expires(
    cx: &mut TestAppContext,
) {
    save_after_delay(cx);
    let note = note_for(ListEnter, false);
    let mut desk = open_note(&note, cx, Desk::settle).await;
    desk.press_field("mdlp-add-property");
    desk.cx.simulate_input("tags");
    desk.one_key("enter");
    desk.settle(150);
    last_letters(&mut desk, State::Locked);
    desk.settle(150);
    assert!(says_why(&desk));
    desk.settle(6000);
    assert!(says_why(&desk));
    assert_eq!(
        desk.workspace.read_with(&desk.cx, |workspace, _| workspace
            .notification_views()
            .len()),
        1
    );
    desk.one_key("escape");
    desk.settle(200);
    assert!(!says_why(&desk));
    assert!(held(&desk).await.is_empty());
    assert_eq!(page(&desk.editor, &desk.cx), note);
}

#[gpui::test]
async fn refused_words_follow_their_place_without_taking_back_the_cursor(cx: &mut TestAppContext) {
    save_after_delay(cx);
    let mut faults = vec![];
    for kind in FieldKind::iter() {
        for state in [State::Locked, State::Exam, State::Paper] {
            let (mut desk, _, wanted) = refused(kind, state, cx).await;
            if !says_why(&desk) || held(&desk).await != [wanted.clone()] {
                faults.push(format!("{kind:?} {state:?} missing warning or copy"));
            }
            let at = on_words("Top.", &mut desk);
            desk.cx.simulate_click(at, Default::default());
            let before = desk.see();
            assert!(before.field.is_none(), "{kind:?} {state:?} {before:?}");
            let cursor = before.text.find("Top.").unwrap();
            let offset = before.selections[0].start - cursor;
            assert!(offset <= 4);
            lift(&mut desk, state);
            let seen = desk.see();
            let at = wanted.find("Top.").unwrap() + offset;
            if seen.text != wanted
                || seen.selections != [at..at]
                || says_why(&desk)
                || !held(&desk).await.is_empty()
                || desk
                    .editor
                    .read_with(&desk.cx, |editor, _| open_kind(editor))
                    .is_some()
            {
                faults.push(format!("{kind:?} {state:?} after lifting {seen:?}"));
            }
            desk.cx.update(|window, _| window.remove_window());
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[gpui::test]
async fn refused_words_do_not_replace_another_writers_words(cx: &mut TestAppContext) {
    #[derive(Debug, PartialEq)]
    enum When {
        WhileLocked,
        AtUnlock,
        AsWeType,
    }
    use When::*;

    save_after_delay(cx);
    let mut faults = vec![];
    for kind in FieldKind::iter() {
        for (old, new, when) in [
            ("j", "fresh", WhileLocked),
            ("j", "fresh", AtUnlock),
            ("j", "fresh", AsWeType),
            (" 2 |", " another |", WhileLocked),
        ] {
            let (mut desk, written, wanted) = if when == AsWeType {
                first_letter(kind, cx).await
            } else {
                refused(kind, State::Locked, cx).await
            };
            let at = MultiBufferOffset(written.find(old).unwrap());
            let input = desk.focused_input().unwrap();
            desk.cx.update(|window, cx| {
                desk.editor.update(cx, |editor, cx| {
                    editor.buffer().update(cx, |buffer, cx| {
                        buffer.edit([(at..at + old.len(), new)], None, cx)
                    });
                    if when == AtUnlock {
                        editor.set_read_only(false);
                        cx.notify();
                    }
                });
                if when == AsWeType {
                    input.update(cx, |field, cx| field.insert("zx", window, cx));
                }
            });
            desk.settle(300);
            if when == WhileLocked {
                lift(&mut desk, State::Locked);
            }
            let seen = desk.see();
            let same_place = old == "j";
            let expected = if same_place {
                written.replacen(old, new, 1)
            } else {
                wanted.replacen(old, new, 1)
            };
            if seen.text != expected
                || !seen
                    .field
                    .as_ref()
                    .is_some_and(|(words, _)| words.ends_with("jzx"))
                || !seen.in_sight
                || says_why(&desk) != same_place
            {
                faults.push(format!("{kind:?} {old} {when:?} {seen:?}"));
            }
            if same_place {
                desk.one_key("ctrl-z");
                let undone = desk.see();
                if undone.text != expected
                    || !undone.field.is_some_and(|(words, _)| words.ends_with('j'))
                {
                    faults.push(format!("{kind:?} lost the private Undo"));
                }
                desk.one_key("escape");
                desk.settle(200);
                if says_why(&desk)
                    || !held(&desk).await.is_empty()
                    || page(&desk.editor, &desk.cx) != expected
                {
                    faults.push(format!("{kind:?} Escape"));
                }
            }
            desk.cx.update(|window, _| window.remove_window());
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[gpui::test]
async fn refused_words_outlive_a_lost_row_a_close_or_quitting(cx: &mut TestAppContext) {
    save_after_delay(cx);
    let mut faults = vec![];
    for kind in FieldKind::iter() {
        for way in [RemoveRow, CloseTab, CloseWindow, Quit] {
            let (mut desk, written, wanted) = refused(kind, State::Locked, cx).await;
            let told = Rc::new(RefCell::new(Vec::new()));
            let _watch = desk.cx.update(|_, cx| {
                let told = told.clone();
                cx.subscribe(&KeptVersions::global(cx).unwrap(), move |_, event, _| {
                    if let KeptEvent::Kept(kept) = event {
                        told.borrow_mut().push(kept.why());
                    }
                })
            });
            desk.one_key("q");
            let wanted = wanted.replace("jzx", "jzxq");
            if way == RemoveRow {
                let row = written
                    .split_inclusive('\n')
                    .find(|row| row.contains('j'))
                    .unwrap();
                let start = MultiBufferOffset(written.find(row).unwrap());
                desk.editor.update(&mut desk.cx, |editor, cx| {
                    editor.buffer().update(cx, |buffer, cx| {
                        buffer.edit([(start..start + row.len(), "")], None, cx)
                    });
                });
                desk.settle(300);
                assert_eq!(page(&desk.editor, &desk.cx), written.replace(row, ""));
                assert_eq!(
                    desk.editor
                        .read_with(&desk.cx, |editor, _| open_kind(editor)),
                    None
                );
            } else if way == CloseTab {
                desk.one_key("ctrl-w");
                desk.cx.run_until_parked();
                assert!(desk.workspace.read_with(&desk.cx, |workspace, cx| {
                    workspace.active_item(cx).is_none()
                }));
            } else {
                close_window(&mut desk, way).await;
                desk.cx.update(|window, _| window.remove_window());
                cx.run_until_parked();
            }
            let versions = held(&desk).await;
            let expected = if way == RemoveRow {
                vec![Some(Why::NotWritten)]
            } else {
                vec![]
            };
            if *told.borrow() != expected || versions != [wanted] {
                faults.push(format!("{kind:?} {way:?} {versions:?} told {told:?}"));
            }
            if !matches!(way, CloseWindow | Quit) {
                if says_why(&desk)
                    || desk
                        .editor
                        .read_with(&desk.cx, |editor, _| open_kind(editor))
                        .is_some()
                {
                    faults.push(format!("{kind:?} {way:?} still says the field is open"));
                }
                desk.cx.update(|window, _| window.remove_window());
            }
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[gpui::test]
async fn refused_words_leave_one_notice_after_continued_typing(cx: &mut TestAppContext) {
    for kind in FieldKind::iter() {
        let mut app = cx.new_app();
        save_after_delay(&mut app);
        let (mut desk, _, wanted) = refused(kind, State::Locked, &mut app).await;
        let notices = |desk: &Desk| {
            desk.workspace.read_with(&desk.cx, |workspace, _| {
                workspace
                    .notification_views()
                    .iter()
                    .map(|view| view.entity_id())
                    .collect::<Vec<_>>()
            })
        };
        let first = notices(&desk);
        // A cursor blink already notifies the editor. Checking the lock should
        // ask neither the note nor the workspace for another drawing.
        desk.settle(300);
        let draws = Rc::new(std::cell::Cell::new(0));
        let _watch = desk.cx.update(|_, cx| {
            let note = draws.clone();
            let window = draws.clone();
            [
                cx.observe(&desk.editor, move |_, _| note.set(note.get() + 1)),
                cx.observe(&desk.workspace, move |_, _| window.set(window.get() + 1)),
            ]
        });
        for _ in 0..20 {
            desk.editor.update(&mut desk.cx, |_, cx| cx.notify());
        }
        assert_eq!(draws.get(), 20);
        for i in 1..=14 {
            desk.one_key("q");
            wait(Duration::from_millis(500), &desk.cx);
            if i == 11 {
                let held = held(&desk).await;
                assert_eq!(held.len(), 1);
                assert!(held[0].contains("jzxqqqqqqqqq"));
            }
        }
        wait(Duration::from_secs(2), &desk.cx);
        assert_eq!(notices(&desk), first);
        assert_eq!(
            held(&desk).await,
            [wanted.replace("jzx", &format!("jzx{}", "q".repeat(14)))]
        );
        desk.one_key("x");
        app.quit();
        assert_eq!(
            held(&desk).await,
            [wanted.replace("jzx", &format!("jzx{}x", "q".repeat(14)))]
        );
    }
}

/// "Don't Save" gives up the words in the note. Letters that reached
/// only the field after the question still need their recovery copy.
#[gpui::test]
async fn refused_words_after_a_question_survive_discarding_the_note(cx: &mut TestAppContext) {
    init(false, cx);
    let mut faults = vec![];
    for (kind, all) in [(Cell, false), (Value, true)] {
        for later in [None, Some(State::Free), Some(State::Locked)] {
            let note = note_for(Save, false);
            let mut desk = open_note(&note, cx, Desk::settle).await;
            let pane = desk
                .workspace
                .read_with(&desk.cx, |ws, _| ws.active_pane().clone());
            if all {
                desk.fs
                    .insert_file(path!("/notes/other.md"), b"Second".to_vec())
                    .await;
                let other = desk
                    .workspace
                    .update_in(&mut desk.cx, |ws, window, cx| {
                        ws.open_abs_path(
                            path!("/notes/other.md").into(),
                            Default::default(),
                            window,
                            cx,
                        )
                    })
                    .await
                    .unwrap()
                    .downcast::<Editor>()
                    .unwrap();
                write(&other, "Second", "Other.", &mut desk.cx);
                pane.update_in(&mut desk.cx, |pane, window, cx| {
                    pane.activate_item(0, true, true, window, cx)
                });
                desk.settle(200);
            }
            let (selector, old, with_letter) = field_case(kind);
            desk.press_field(selector);
            desk.one_key("end");
            desk.one_key("j");
            let written = note.replacen(old, with_letter, 1);
            assert_eq!(desk.see().text, written);
            let closing = pane.update_in(&mut desk.cx, |pane, window, cx| {
                pane.close_all_items(&Default::default(), window, cx)
            });
            desk.settle(100);
            assert!(desk.cx.has_pending_prompt());
            let wanted = written.replacen('j', "jzx", 1);
            if let Some(state) = later {
                if desk.focused_input().is_none() {
                    desk.press_field(selector);
                    desk.one_key("end");
                }
                last_letters(&mut desk, state);
                let seen = desk.see();
                assert!(seen.field.is_some_and(|(words, _)| words.ends_with("jzx")));
                assert_eq!(
                    seen.text,
                    if state == State::Free {
                        &wanted
                    } else {
                        &written
                    }
                    .as_str()
                );
            }
            desk.cx
                .simulate_prompt_answer(if all { "Discard all" } else { "Don't Save" });
            desk.cx.run_until_parked();
            let asks = desk.cx.has_pending_prompt();
            if asks != (all && later == Some(State::Free)) {
                faults.push(format!("{kind:?} {later:?} asked again: {asks}"));
            }
            if asks {
                assert_eq!(page(&desk.editor, &desk.cx), wanted);
                desk.cx.simulate_prompt_answer("Don't Save");
            }
            closing.await.unwrap();
            desk.settle(200);
            let open = desk
                .workspace
                .read_with(&desk.cx, |ws, cx| ws.active_item(cx).is_some());
            let stays = !all && later == Some(State::Free);
            if open != stays || (stays && page(&desk.editor, &desk.cx) != wanted) {
                faults.push(format!(
                    "{kind:?} {later:?} tab open: {open}, page {:?}",
                    page(&desk.editor, &desk.cx)
                ));
            }
            let copies = held(&desk).await;
            let expected = if later == Some(State::Locked) {
                vec![wanted]
            } else {
                vec![]
            };
            if copies != expected || file(&desk.fs).await != note {
                faults.push(format!(
                    "{kind:?} {later:?} kept {copies:?}, file {:?}",
                    file(&desk.fs).await
                ));
            }
            desk.cx.update(|window, _| window.remove_window());
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}
