use super::*;

/// Reads `«…»` as selections and `ˇ` as cursors, presses the key, and writes
/// the note with where they are then.
fn press(marked: &str, emphasis: Emphasis) -> String {
    let mut text = String::new();
    let mut selections = Vec::new();
    let mut start = 0;
    for character in marked.chars() {
        match character {
            'ˇ' => selections.push(text.len()..text.len()),
            '«' => start = text.len(),
            '»' => selections.push(start..text.len()),
            _ => text.push(character),
        }
    }
    let toggle = toggle(&text, &selections, emphasis).unwrap_or(Toggle {
        edits: Vec::new(),
        selections,
    });
    for (range, replacement) in toggle.edits.into_iter().rev() {
        text.replace_range(range, &replacement);
    }
    for selection in toggle.selections.into_iter().rev() {
        if selection.is_empty() {
            text.insert(selection.start, 'ˇ');
        } else {
            text.insert(selection.end, '»');
            text.insert(selection.start, '«');
        }
    }
    text
}

fn bold(marked: &str) -> String {
    press(marked, Emphasis::Bold)
}

fn italic(marked: &str) -> String {
    press(marked, Emphasis::Italic)
}

#[test]
fn text_becomes_bold_and_the_same_key_takes_it_off() {
    for (plain, emphasized) in [
        ("a «word» here", "a **«word»** here"),
        ("a woˇrd here", "a **woˇrd** here"),
        ("a wordˇ", "a **wordˇ**"),
        ("naïˇve", "**naïˇve**"),
        ("«one\ntwo»", "**«one\ntwo»**"),
        ("## A tiˇtle", "## A **tiˇtle**"),
        ("«`code` and text»", "**«`code` and text»**"),
        (
            "Intro\n\n---\na «word» here\n---\n",
            "Intro\n\n---\na **«word»** here\n---\n",
        ),
    ] {
        assert_eq!(bold(plain), emphasized);
        assert_eq!(bold(emphasized), plain);
    }
    // Triple-click and select-all take the line break along.
    assert_eq!(bold("«hello world\n»"), "**«hello world»**\n");
    assert_eq!(bold("a «word »here"), "a **«word»** here");
}

#[test]
fn anywhere_in_a_bold_passage_takes_it_off_as_a_whole() {
    let plain = "x Oxygen makes up air. y";
    for note in [
        "x **Oxyˇgen makes up air.** y",
        "x **Oxygen makes ˇup air.** y",
        "x **ˇOxygen makes up air.** y",
        "x ˇ**Oxygen makes up air.** y",
        "x *ˇ*Oxygen makes up air.** y",
        "x **Oxygen makes up air.ˇ** y",
        "x **Oxygen makes up air.**ˇ y",
        "x **«Oxygen» makes up air.** y",
        "x **Oxygen «makes up» air.** y",
        "x «**Oxygen makes up air.**» y",
        "x «**Oxygen makes up air.**» y",
        "x *«*Oxygen makes up air.*»* y",
        "x« **Oxygen makes up air.** »y",
        "x __Oxygen makes ˇup air.__ y",
        // What the command used to make of it.
        "x ****Oxyˇgen** makes up air.** y",
        "x ****Oxygen** makes ˇup air.** y",
    ] {
        let result = bold(note);
        assert_eq!(result.replace(['ˇ', '«', '»'], ""), plain, "{note}");
    }
    assert_eq!(italic("*one twˇo*"), "one twˇo");
    assert_eq!(italic("_one twˇo_"), "one twˇo");
}

#[test]
fn a_selection_with_bold_in_it_becomes_one_passage() {
    for (note, expected) in [
        ("«**Oxygen** makes up»", "**«Oxygen makes up»**"),
        ("«**one** and **two**»", "**«one and two»**"),
        ("a «b **c** d __e__ f» g", "a **«b c d e f»** g"),
        // It reaches into a passage, whose rest then belongs to it too.
        ("**Oxy«gen** makes» up", "**Oxy«gen makes»** up"),
        ("up «makes **Oxy»gen**", "up **«makes Oxy»gen**"),
        // Side by side the marks would run together.
        ("**Oxy**«gen»", "**Oxy«gen»**"),
        ("«Oxy»**gen**", "**«Oxy»gen**"),
        ("**Oxy**geˇn", "**Oxygeˇn**"),
    ] {
        assert_eq!(bold(note), expected, "{note}");
    }
    assert_eq!(italic("«*one* two»"), "*«one two»*");
}

#[test]
fn bold_and_italic_do_not_undo_each_other() {
    for (note, expected) in [
        ("*«word»*", "***«word»***"),
        ("*word*ˇ", "***word***ˇ"),
        ("«*word*»", "***«word»***"),
        ("***woˇrd***", "*woˇrd*"),
        ("***«word»***", "*«word»*"),
        ("*one «two»*", "*one **«two»***"),
        ("***one** twˇo*", "***one** **twˇo***"),
        // Half of the italic passage cannot be bold together with what is
        // beside it.
        ("*one «two* three»", "***one «two* three»**"),
    ] {
        assert_eq!(
            bold(note).replace('ˇ', ""),
            expected.replace('ˇ', ""),
            "{note}"
        );
    }
    assert_eq!(italic("**«word»**"), "***«word»***");
    assert_eq!(italic("**wordˇ**"), "***wordˇ***");
    assert_eq!(italic("**word**ˇ"), "***word***ˇ");
    assert_eq!(italic("***«word»***"), "**«word»**");
    assert_eq!(italic("**one «two» three**"), "**one *«two»* three**");
}

#[test]
fn code_and_formulas_are_taken_whole() {
    for (note, expected) in [
        ("run `ls -ˇl` now", "run **`ls -ˇl`** now"),
        ("run `ls «-l` now»", "run **`ls «-l` now»**"),
        ("mass $m_«1 + m_2$ here»", "mass **$m_«1 + m_2$ here»**"),
        (r"mass \(m_«1 * 2\) here»", r"mass **\(m_«1 * 2\) here»**"),
        ("**a $x ˇ+ y$ b**", "a $x ˇ+ y$ b"),
        ("[[No«te|alias]] text»", "**[[No«te|alias]] text»**"),
        ("[a laˇbel](http://x.y)", "[a **laˇbel**](http://x.y)"),
        ("[a la«bel](http://x.y) b»", "**[a la«bel](http://x.y) b»**"),
        ("costs $1 or **$«2»**", "costs $1 or $«2»"),
    ] {
        assert_eq!(
            bold(note).replace(['«', '»'], ""),
            expected.replace(['«', '»'], ""),
            "{note}"
        );
    }
}

#[test]
fn nothing_is_written_where_it_would_not_be_bold() {
    for note in [
        "mass $m_ˇ1$ here",
        "mass $«m_1»$ here",
        r"mass \(m_ˇ1\) here",
        "$$\nxˇ = 1\n$$",
        "$$\nx = 1\n- ˇb\n$$",
        "«$$\nx = 1\n$$»",
        "```\ncoˇde\n```",
        "```\nˇ",
        "```\n«code»\n```",
        "---\ntitle: noˇte\n---\n",
        "+++\ntitle = \"noˇte\"\n+++\n",
        "[label](http://exˇample.org)",
        "![piˇcture](a.png)",
        "![[picˇture.png]]",
        "> [!noˇte] Title",
        "| a |\n| -ˇ- |\n| b |",
        "<div>\nteˇxt\n</div>",
        "«  »",
    ] {
        assert_eq!(bold(note), note);
        assert_eq!(italic(note), note);
    }
}

#[test]
fn each_paragraph_item_and_cell_gets_its_own_marks() {
    for (note, expected) in [
        ("«one\n\ntwo»", "**«one**\n\n**two»**"),
        ("«- one\n- [ ] two»\n", "- **«one**\n- [ ] **two»**\n"),
        ("- «one\n  - two» x", "- **«one**\n  - **two»** x"),
        ("> «one\n> two»", "> **«one\n> two»**"),
        (
            "| «a | b |\n| - | - |\n| c» | d |",
            "| **«a** | **b** |\n| - | - |\n| **c»** | d |",
        ),
        (
            "«Take\n$$\nx\n$$\nand so»",
            "**«Take**\n$$\nx\n$$\n**and so»**",
        ),
        ("«one\n![a](a.png)\n»", "**«one»**\n![a](a.png)\n"),
        (
            "«> [!note] Title\n> body»",
            "> [!note] **«Title**\n> **body»**",
        ),
        ("«one\n\n```\ncode\n```»", "**«one»**\n\n```\ncode\n```"),
    ] {
        let result = bold(note);
        assert_eq!(result, expected);
        assert_eq!(
            bold(&result).replace(['«', '»'], ""),
            note.replace(['«', '»'], "")
        );
    }
    // One of them is not bold yet, so all of them are to be.
    assert_eq!(bold("**«one**\n\ntwo»"), "**«one**\n\n**two»**");
}

#[test]
fn several_cursors_are_one_press() {
    assert_eq!(bold("oˇne twˇo"), "**oˇne** **twˇo**");
    assert_eq!(bold("**oˇne** **twˇo**"), "oˇne twˇo");
    assert_eq!(bold("**oˇne** twˇo"), "**oˇne** **twˇo**");
    assert_eq!(bold("**oneˇ twˇo**"), "oneˇ twˇo");
    assert_eq!(bold("oˇnˇe"), "**oˇnˇe**");
    assert_eq!(bold("ˇ\nˇ"), "**ˇ**\n**ˇ**");
}

#[test]
fn between_words_there_is_a_pair_to_type_into() {
    for (empty, pair) in [
        ("a ˇ here", "a **ˇ** here"),
        ("ˇ", "**ˇ**"),
        ("one\n\nˇ\n\ntwo", "one\n\n**ˇ**\n\ntwo"),
        ("- ˇ", "- **ˇ**"),
        ("| a |\n| - |\n| ˇ |", "| a |\n| - |\n| **ˇ** |"),
        ("*ˇ*", "***ˇ***"),
        ("中文，ˇ，文本", "中文，**ˇ**，文本"),
    ] {
        assert_eq!(bold(empty), pair);
        assert_eq!(bold(pair), empty);
    }
    assert_eq!(italic("**ˇ**"), "***ˇ***");
    assert_eq!(italic("***ˇ***"), "**ˇ**");
    // In front of a list mark that would end the list.
    assert_eq!(bold("ˇ- item"), "ˇ- **item**");
}

#[test]
fn marks_stand_where_they_work() {
    assert_eq!(bold("word«, more»"), "word, **«more»**");
    assert_eq!(bold("word«, **more»**"), "word, «more»");
    assert_eq!(bold("«(more), »word"), "**«(more),»** word");
    assert_eq!(bold("«(a»b"), "**«(a»**b");
    assert_eq!(bold("a«(b)»c"), "a(**«b»**)c");
}

/// Every selection in notes that mix everything: no text or formula is
/// harmed, no marks run together, and a second press undoes the first.
#[test]
fn no_selection_harms_a_note() {
    for note in [
        "a **b** *c* d",
        "**b***c* __d__",
        "***a** b* c",
        "x`c*`$y*z$ **w $v$**",
        "- a, **b**\n- c\n\nd",
        "> [!tip]- T\n> a *b*\n> $$\n> x\n> $$\n> c",
        "[l *m*](u) **n**, (o)",
        "|a|**b**|\n|-|-|\n|c||",
        "# h\n![i](j) k\n\n```\nl\n```",
    ] {
        let words = |text: &str| text.replace(['*', '_'], "");
        for emphasis in [Emphasis::Bold, Emphasis::Italic] {
            let offsets: Vec<usize> = note.char_indices().map(|(at, _)| at).collect();
            for &start in &offsets {
                for end in offsets.iter().copied().chain([note.len()]) {
                    if end < start {
                        continue;
                    }
                    let case = format!("{note:?} {start}..{end} {emphasis:?}");
                    let page = Page::read(note);
                    let selection = start..end;
                    let Some(once) = toggle(note, &[start..end], emphasis) else {
                        continue;
                    };
                    let result = edited(note, &once);
                    assert_eq!(words(note), words(&result), "{case}");
                    for formula in ["`c*`", "$y*z$", "$v$", "$$\n> x\n> $$", "![i](j)"] {
                        assert_eq!(
                            note.contains(formula),
                            result.contains(formula),
                            "{case}: {result:?}"
                        );
                    }
                    let is_pair =
                        matches!(target(note, &page, &selection, emphasis), Target::Blank(_));
                    if is_pair {
                        continue;
                    }
                    assert_eq!(long_runs(&result), 0, "{case}: {result:?}");
                    let had = is_all(&page, note, &selection, emphasis);
                    let has = is_all(&Page::read(&result), &result, &once.selections[0], emphasis);
                    assert_ne!(had, has, "{case}: {result:?}");
                }
            }
        }
    }
}

fn edited(text: &str, toggle: &Toggle) -> String {
    let mut text = text.to_string();
    for (range, replacement) in toggle.edits.iter().rev() {
        text.replace_range(range.clone(), replacement);
    }
    text
}

fn is_all(page: &Page, text: &str, selection: &Range<usize>, emphasis: Emphasis) -> bool {
    let Target::Text(covered) = target(text, page, selection, emphasis) else {
        return false;
    };
    !covered.is_empty()
        && covered
            .iter()
            .all(|range| page.passage_around(range, emphasis).is_some())
}

#[gpui::test]
async fn one_undo_brings_the_note_back(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        let store = settings::SettingsStore::test(cx);
        cx.set_global(store);
        theme_settings::init(theme::LoadThemes::JustBase, cx);
        editor::init(cx);
        crate::init(cx);
    });
    let mut cx = editor::test::editor_test_context::EditorTestContext::new(cx).await;
    cx.update_buffer(|buffer, cx| buffer.set_language(Some(language::markdown_lang()), cx));
    let note = "«**Oxygen** makes up\n\n__one__ fifth of ˇ»air.\n";
    cx.set_state(note);
    cx.executor().run_until_parked();
    cx.dispatch_action(crate::ToggleBold);
    cx.assert_editor_state("**«Oxygen makes up**\n\n**one fifth ofˇ»** air.\n");
    cx.dispatch_action(editor::actions::Undo);
    cx.assert_editor_state(note);
}

/// The side bar's key works in a note as everywhere else. On macOS bold takes the
/// branch picker's key, but only in a note.
#[gpui::test]
fn the_side_bar_keeps_its_key_in_a_note(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        let contexts_of_file = |extension: &str| -> Vec<gpui::KeyContext> {
            let editor = format!("Editor mode=full extension={extension} vim_mode=insert");
            ["Workspace os=any", "Pane", editor.as_str()]
                .into_iter()
                .map(|context| gpui::KeyContext::parse(context).unwrap())
                .collect()
        };
        let note = contexts_of_file("md");
        let code = contexts_of_file("rs");
        for (platform, side_bar, bold, bold_key_in_code) in [
            ("macos", "cmd-b", "cmd-ctrl-b", Some("git::Branch")),
            ("linux", "ctrl-b", "alt-b", None),
            ("windows", "ctrl-b", "alt-b", None),
        ] {
            let bindings = settings::KeymapFile::load_asset_allow_partial_failure(
                &format!("keymaps/default-{platform}.json"),
                cx,
            )
            .unwrap();
            let keymap = gpui::Keymap::new(bindings);
            let action = |key: &'static str, contexts: &[gpui::KeyContext]| {
                let (bindings, _) =
                    keymap.bindings_for_input(&[gpui::Keystroke::parse(key).unwrap()], contexts);
                bindings.first().map(|binding| binding.action().name())
            };
            assert_eq!(action(side_bar, &note), Some("workspace::ToggleLeftDock"));
            assert_eq!(action(bold, &note), Some("markdown::ToggleBold"));
            assert_eq!(action(bold, &code), bold_key_in_code);
        }
    });
}
