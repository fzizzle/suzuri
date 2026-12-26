//! What a letter does again in a note: nothing for the whole of it, unless it changes a mark.

use std::time::Duration;

use gpui::TestAppContext;

use super::note_files::Vault;
use super::reading_behaviour::{active, put_cursor, read};
use super::*;
use std::ops::Range;

/// One lesson of an invented course, with some of everything a note is made of.
fn lesson(number: usize) -> String {
    let mut note = format!(
        "## Lesson {number}: a shelf with {number} loads\n\n\
         A shelf is held at the wall. Its length is $L_{{{number}}}$ and the load at its free end is\n\
         $F$, which is **known** and *small*. See [[Other]] and ==the drawing== of `shelf`.\n\n\
         - The wall holds the shelf at $x = 0$.\n- Its own weight is left out:\n  it is small.\n\
         - [ ] Measure the length.\n\n\
         | Name | Value |\n| --- | --- |\n| $L$ | {number} m |\n| $F$ | 1200 N |\n\n"
    );
    for step in 1..=4 {
        note += &format!(
            "**Step {step}.** Take the moment about the wall.\n\n$$\nM_{{{step}}} = {number} F L\n$$\n\n"
        );
    }
    note + &format!(
        "> [!note] Check {number}\n> The moment is largest at the wall, where $x = 0$.\n>\n\
         > $$\n> M = {number} F L\n> $$\n\n\
         ### Exercise {number}\n\n**1.** Give the moment at the *middle* of the shelf.\n\n\
         **2.** Give the load for which it breaks.\n\n\
         #### Solution {number}\n\n**1.** The moment falls to nothing at the free end.\n\n\
         $$\n\\begin{{aligned}}\nM &= F \\frac{{L}}{{2}} \\\\\n&= {number} F\n\\end{{aligned}}\n$$\n\n\
         **2.** The load follows from the stress at the wall.\n\n"
    )
}

/// Everything the page shows by the marks of the note.
fn page(vault: &mut Vault) -> Vec<String> {
    active(vault).read_with(vault.cx, |editor, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let offsets = |range: &Range<Anchor>| {
            range.start.to_offset(&snapshot).0..range.end.to_offset(&snapshot).0
        };
        let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
        let concealed = addon.concealments.iter().filter_map(|concealment| {
            let range = offsets(&concealment.range);
            let key = concealment.content_key;
            (!range.is_empty()).then(|| format!("concealed {range:?} {key}"))
        });
        let blocks = addon.applied_blocks.iter();
        let blocks =
            blocks.map(|block| format!("block {:?} {}", offsets(&block.range), block.source));
        let kinds = (0..20).chain(HEADING_STYLE_BASE..HEADING_STYLE_BASE + 7);
        let marked = kinds.flat_map(|kind| {
            let marks = editor.text_highlights(HighlightKey::MarkdownLivePreview(kind), cx);
            let ranges = marks.map(|(_, ranges)| ranges.iter().map(offsets).collect::<Vec<_>>());
            let ranges = ranges.unwrap_or_default().into_iter();
            ranges.map(move |range| format!("mark {kind} {range:?}"))
        });
        let mut page = concealed.chain(blocks).chain(marked).collect::<Vec<_>>();
        page.sort();
        page
    })
}

fn is_waiting(vault: &mut Vault) -> bool {
    active(vault).read_with(vault.cx, |editor, _| {
        let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
        addon.quiet_letters.is_waiting()
    })
}

/// Whatever is typed and wherever, the page is the one that reading the whole note gives.
#[gpui::test(iterations = 4)]
async fn test_a_letter_leaves_the_page_as_a_whole_pass_does(
    cx: &mut TestAppContext,
    mut rng: rand::rngs::StdRng,
) {
    use rand::Rng as _;

    const MORE: &str = "A [link](Other.md) and [[Other|a name]], ~~out~~, `code`, #tag and \\(y\\).\n\
        A second line with *slanted **and bold** words* costs 5 $ and 6 $ more.\n\n\
        %% a remark %% after it ^mark\n\nA note[^1] of [@key, p. 3].\n\n[^1]: Below the text.\n\n\
        1. One thing\n2. Another thing\n\n> Plain quote\n> of two lines\n\nLast words";
    const TYPED: [&str; 24] = [
        "a",
        "b",
        "e",
        "s",
        "t",
        " ",
        " ",
        ".",
        ",",
        "7",
        "-",
        "(",
        "*",
        "$",
        "=",
        "[",
        "]",
        "#",
        "`",
        ">",
        "|",
        "%",
        "enter",
        "backspace",
    ];

    let note = lesson(1) + MORE;
    let files = [("Term.md", note.as_str()), ("Other.md", "Other\n")];
    let mut vault = read(cx, &files, "Term.md").await;
    let mut waited = 0;
    for _ in 0..70 {
        active(&mut vault).update_in(vault.cx, |editor, window, cx| {
            let end = editor.buffer().read(cx).snapshot(cx).len().0;
            let place = editor::MultiBufferOffset(rng.random_range(0..=end));
            let effects = editor::SelectionEffects::no_scroll();
            editor.change_selections(effects, window, cx, |selections| {
                selections.select_ranges([place..place]);
            });
        });
        vault.cx.run_until_parked();
        for _ in 0..rng.random_range(1..4) {
            let key = TYPED[rng.random_range(0..TYPED.len())];
            match key {
                "enter" | "backspace" => vault.cx.simulate_keystrokes(key),
                _ => vault.cx.simulate_input(key),
            }
            vault.cx.run_until_parked();
            if !is_waiting(&mut vault) {
                continue;
            }
            waited += 1;
            let before = page(&mut vault);
            active(&mut vault).update(vault.cx, |editor, cx| recompute(editor, cx));
            vault.cx.run_until_parked();
            let after = page(&mut vault);
            pretty_assertions::assert_eq!(before, after, "after {key:?}");
        }
    }
    assert!(waited > 15, "only {waited} letters did not need a pass");
}

/// Only the words of a paragraph wait. What is drawn from its own text is drawn again at once.
#[gpui::test]
async fn test_what_is_drawn_from_its_text_does_not_wait(cx: &mut TestAppContext) {
    let note = format!(
        "{}Plain words and **bold words here** and [[Other|a long name]] end.\n",
        lesson(1)
    );
    let files = [("Term.md", note.as_str()), ("Other.md", "Other\n")];
    let mut vault = read(cx, &files, "Term.md").await;
    for (before, waits) in [
        ("Take the mom", true),
        ("Plain wo", true),
        ("**bold wo", true),
        ("a lo", false),
        ("The moment is lar", false),
        ("Exer", false),
        ("Na", false),
        ("Its own wei", true),
        ("F L", false),
    ] {
        let place = note.find(before).expect("it is there") + before.len();
        active(&mut vault).update_in(vault.cx, |editor, window, cx| {
            let place = editor::MultiBufferOffset(place);
            editor.change_selections(Default::default(), window, cx, |selections| {
                selections.select_ranges([place..place]);
            });
        });
        vault.cx.run_until_parked();
        vault.cx.simulate_input("b");
        vault.cx.run_until_parked();
        assert_eq!(is_waiting(&mut vault), waits, "{before:?}");
        vault.cx.simulate_keystrokes("backspace");
        vault.cx.executor().advance_clock(Duration::from_secs(1));
    }
}

/// What follows from the words of the note waits a moment, and is not forgotten.
#[gpui::test]
async fn test_the_note_is_read_again_when_typing_rests(cx: &mut TestAppContext) {
    let mut vault = read(cx, &[("Term.md", &lesson(1))], "Term.md").await;
    let passes = |vault: &mut Vault| {
        active(vault).read_with(vault.cx, |editor, _| {
            let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
            let passes = (addon.emphasis_passes, addon.decoration_passes);
            (passes, addon.quiet_letters.is_waiting())
        })
    };
    put_cursor(&mut vault, 2);
    let (before, _) = passes(&mut vault);
    vault.cx.simulate_keystrokes("right right right");
    for _ in 0..5 {
        vault.cx.simulate_input("a");
        vault
            .cx
            .executor()
            .advance_clock(Duration::from_millis(100));
        assert_eq!(passes(&mut vault), (before, true));
    }
    vault
        .cx
        .executor()
        .advance_clock(Duration::from_millis(500));
    let (after, is_waiting) = passes(&mut vault);
    assert_eq!((after.0, is_waiting), (before.0 + 1, false));
}

fn at_words(vault: &mut Vault, after: &str) {
    active(vault).update_in(vault.cx, |editor, window, cx| {
        let offset = editor::MultiBufferOffset(editor.text(cx).find(after).unwrap() + after.len());
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([offset..offset])
        });
    });
    vault.cx.run_until_parked();
}

fn written(vault: &mut Vault) -> String {
    active(vault).read_with(vault.cx, |editor, cx| editor.text(cx))
}

#[gpui::test]
async fn test_quiet_composition_and_undo(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler as _;
    let text = "The caf is here.\n\n$$x=y$$\n";
    let mut vault = read(cx, &[("Term.md", text)], "Term.md").await;
    at_words(&mut vault, "caf");
    active(&mut vault).update_in(vault.cx, |editor, window, cx| {
        editor.replace_and_mark_text_in_range(None, "e", None, window, cx)
    });
    vault.cx.run_until_parked();
    assert!(is_waiting(&mut vault));
    active(&mut vault).update_in(vault.cx, |editor, window, cx| {
        editor.replace_text_in_range(None, "é", window, cx)
    });
    vault.cx.run_until_parked();
    let expected = text.replace("caf", "café");
    assert_eq!(written(&mut vault), expected);
    vault.cx.dispatch_action(editor::actions::Undo);
    vault.cx.run_until_parked();
    assert_eq!(written(&mut vault), text);
    vault.cx.dispatch_action(editor::actions::Redo);
    vault.cx.run_until_parked();
    assert_eq!(written(&mut vault), expected);
    vault
        .cx
        .executor()
        .advance_clock(Duration::from_millis(450));
    assert_eq!(written(&mut vault), expected);
}

#[gpui::test]
async fn test_quiet_letter_then_a_mark(cx: &mut TestAppContext) {
    let text = "Before words.\n\nabc\n\nA link [word](Other.md) and $x$.\n";
    let mut vault = read(cx, &[("Term.md", text), ("Other.md", "Here.")], "Term.md").await;
    for mark in [
        "# ",
        "- ",
        "1. ",
        "| a | b |\n|---|---|\n",
        "$$x$$",
        "[a](Other.md)",
        "**bold**",
        "---\n",
        "    ",
        "中é",
    ] {
        at_words(&mut vault, "Before wo");
        vault.cx.simulate_input("n");
        vault.cx.run_until_parked();
        assert!(is_waiting(&mut vault));
        at_words(&mut vault, "\n\n");
        vault.cx.simulate_input(mark);
        vault.cx.run_until_parked();
        let before = page(&mut vault);
        active(&mut vault).update(vault.cx, |editor, cx| recompute(editor, cx));
        vault.cx.run_until_parked();
        assert_eq!(before, page(&mut vault), "{mark:?}");
        active(&mut vault).update_in(vault.cx, |editor, window, cx| {
            let end = editor::MultiBufferOffset(editor.text(cx).len());
            editor.change_selections(Default::default(), window, cx, |sel| {
                sel.select_ranges([editor::MultiBufferOffset(0)..end])
            });
            editor.insert(text, window, cx);
        });
        vault.cx.run_until_parked();
    }
}

#[gpui::test]
async fn test_quiet_letter_then_cover_every_frame(cx: &mut TestAppContext) {
    let text = "Rain can fall.\n\nThe secret is 478.\n\n$$x=478$$\n";
    let mut vault = read(cx, &[("Term.md", text)], "Term.md").await;
    at_words(&mut vault, "Rain ca");
    vault.cx.simulate_input("é");
    vault.cx.run_until_parked();
    assert!(is_waiting(&mut vault));
    vault.cx.simulate_keystrokes("f7");
    for frame in 0..32 {
        super::reading_behaviour::frame(&mut vault);
        let visible = active(&mut vault).update(vault.cx, |editor, cx| {
            assert_eq!(
                crate::sheet::covered_from(editor, cx),
                Some(Point::new(2, 0)),
                "frame {frame}"
            );
            editor.display_text(cx)
        });
        assert!(
            !visible.contains("secret") && !visible.contains("478"),
            "frame {frame}: {visible}"
        );
    }
    assert_eq!(written(&mut vault), text.replace("can", "caén"));
}

#[gpui::test]
async fn test_quiet_letter_then_close_before_timer(cx: &mut TestAppContext) {
    let text = "Here are words.\n\n$$x=2$$\n";
    let mut vault = read(cx, &[("Term.md", text)], "Term.md").await;
    at_words(&mut vault, "Here ar");
    vault.cx.simulate_input("字");
    vault.cx.run_until_parked();
    assert!(is_waiting(&mut vault));
    let fs = vault.workspace.read_with(vault.cx, |workspace, cx| {
        workspace.project().read(cx).fs().clone()
    });
    let saved = vault
        .workspace
        .update_in(vault.cx, |workspace, window, cx| {
            workspace.save_active_item(workspace::SaveIntent::Save, window, cx)
        });
    saved.await.unwrap();
    vault
        .cx
        .dispatch_action(workspace::CloseActiveItem::default());
    vault.cx.run_until_parked();
    assert!(!vault.cx.has_pending_prompt());
    vault.cx.executor().advance_clock(Duration::from_secs(1));
    assert_eq!(
        fs.load(&vault.folder.join("Term.md")).await.unwrap(),
        text.replace("are", "ar字e")
    );
}

#[gpui::test]
async fn test_quiet_letter_before_paste_and_list_keys(cx: &mut TestAppContext) {
    let text = "- First word\n- Last word\n\n$$x=y$$\n";
    let mut vault = read(cx, &[("Term.md", text)], "Term.md").await;
    at_words(&mut vault, "Last wo");
    vault.cx.simulate_input("é");
    vault.cx.run_until_parked();
    assert!(is_waiting(&mut vault));
    vault.cx.simulate_keystrokes("enter tab");
    vault.cx.run_until_parked();
    let after = written(&mut vault);
    assert!(
        after.contains("Last woé\n") && after.contains("- rd\n"),
        "{after:?}"
    );
    vault.cx.simulate_keystrokes("backspace");
    vault.cx.run_until_parked();
    let before = written(&mut vault);
    vault
        .cx
        .update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("虎🦋".into())));
    vault.cx.dispatch_action(editor::actions::Paste);
    vault.cx.run_until_parked();
    assert_eq!(
        written(&mut vault),
        before.replacen("rd\n\n", "虎🦋rd\n\n", 1)
    );
}

#[gpui::test]
async fn test_quiet_letter_then_a_disk_change(cx: &mut TestAppContext) {
    let text = "Here are words.\n\n$$x=2$$\n";
    let mut vault = read(cx, &[("Term.md", text)], "Term.md").await;
    at_words(&mut vault, "Here ar");
    vault.cx.simulate_input("字");
    vault.cx.run_until_parked();
    assert!(is_waiting(&mut vault));
    vault.write("Term.md", "Over there.\n").await;
    for _ in 0..35 {
        super::reading_behaviour::frame(&mut vault);
        assert_eq!(written(&mut vault), text.replace("are", "ar字e"));
    }
}

#[gpui::test]
async fn test_quiet_letter_then_replace_previous_matches(cx: &mut TestAppContext) {
    let text = "Some blue ink.\n\nA blue lake and $F$.\n";
    let mut vault = read(cx, &[("Term.md", text)], "Term.md").await;
    let editor = active(&mut vault);
    let matches = editor.read_with(vault.cx, |editor, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        text.match_indices("blue")
            .map(|(start, word)| {
                snapshot.anchor_before(MultiBufferOffset(start))
                    ..snapshot.anchor_after(MultiBufferOffset(start + word.len()))
            })
            .collect::<Vec<_>>()
    });
    at_words(&mut vault, "Som");
    vault.cx.simulate_input("é");
    vault.cx.run_until_parked();
    assert!(is_waiting(&mut vault));
    let query = project::search::SearchQuery::text(
        "blue",
        false,
        false,
        false,
        Default::default(),
        Default::default(),
        false,
        None,
    )
    .unwrap()
    .with_replacement("緑".to_string());
    editor.update_in(vault.cx, |editor, window, cx| {
        editor.replace_all(&mut matches.iter(), &query, Default::default(), window, cx)
    });
    vault.cx.run_until_parked();
    let expected = text.replace("Som", "Somé").replace("blue", "緑");
    assert_eq!(written(&mut vault), expected);
}

#[gpui::test]
async fn test_quiet_letter_in_two_panes_then_quit(cx: &mut TestAppContext) {
    let text = "Some blue ink.\n\nA blue lake and $F$.\n";
    let mut vault = read(cx, &[("Term.md", text)], "Term.md").await;
    let path = vault.folder.join("Term.md");
    let fs = vault.workspace.read_with(vault.cx, |workspace, cx| {
        workspace.project().read(cx).fs().clone()
    });
    let first = active(&mut vault);
    let other = vault
        .workspace
        .update_in(vault.cx, |workspace, window, cx| {
            if workspace.database_id().is_none() {
                workspace.set_random_database_id();
            }
            SettingsStore::update_global(cx, |store, cx| {
                store.update_user_settings(cx, |settings| {
                    settings.workspace.autosave = Some(settings::AutosaveSetting::AfterDelay {
                        milliseconds: settings::DelayMs(1000),
                    });
                })
            });
            workspace.split_abs_path(path.clone(), true, window, cx)
        })
        .await
        .unwrap()
        .downcast::<Editor>()
        .unwrap();
    super::reading_behaviour::frames(&mut vault);
    assert_ne!(other.entity_id(), first.entity_id());
    at_words(&mut vault, "Som");
    vault.cx.simulate_input("字");
    vault.cx.run_until_parked();
    assert!(is_waiting(&mut vault));
    let expected = text.replace("Som", "Som字");
    for editor in [first, other] {
        assert_eq!(
            editor.read_with(vault.cx, |editor, cx| editor.text(cx)),
            expected
        );
    }
    let ready = vault
        .workspace
        .update_in(vault.cx, |workspace, window, cx| {
            workspace.prepare_to_close(workspace::CloseIntent::Quit, window, cx)
        });
    vault.cx.run_until_parked();
    assert!(!vault.cx.has_pending_prompt());
    assert!(ready.await.unwrap());
    assert_eq!(fs.load(&path).await.unwrap(), expected);
}

#[gpui::test]
async fn test_quiet_letter_then_remove_a_mark(cx: &mut TestAppContext) {
    let text = "Before the work.\n\n# Title\n\n- Item\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\nUse $x$ and [a](Other.md).\n";
    let mut vault = read(cx, &[("Term.md", text), ("Other.md", "Here.")], "Term.md").await;
    for end in ["#", "\n-", "|---|", "$x$", "Other.md)"] {
        at_words(&mut vault, "Bef");
        vault.cx.simulate_input("é");
        vault.cx.run_until_parked();
        assert!(is_waiting(&mut vault));
        at_words(&mut vault, end);
        let mut expected = written(&mut vault);
        let at = expected.find(end).unwrap() + end.len() - 1;
        expected.remove(at);
        // A replacement can reach even the source hidden by a table or formula.
        active(&mut vault).update(vault.cx, |editor, cx| {
            editor.edit([(MultiBufferOffset(at)..MultiBufferOffset(at + 1), "")], cx);
        });
        vault.cx.run_until_parked();
        assert_eq!(written(&mut vault), expected, "{end}");
        let before = page(&mut vault);
        active(&mut vault).update(vault.cx, |editor, cx| recompute(editor, cx));
        vault.cx.run_until_parked();
        assert_eq!(before, page(&mut vault), "{end}");
    }
}
