use super::beside::set_note;
use super::column::{draw, open};
use super::note_files::Vault;
use super::*;
use editor::actions::{Backspace, Delete, DeleteToNextWordEnd, DeleteToPreviousWordStart};
use workspace::Item as _;

pub(super) async fn save_and_read(vault: &mut Vault<'_>) -> String {
    vault
        .editor
        .update_in(vault.cx, |editor, window, cx| {
            let project = editor.project().expect("a local note").clone();
            editor.save(Default::default(), project, window, cx)
        })
        .await
        .expect("save the note");
    file(vault).await
}

/// What stands on the disk. Saves nothing.
async fn file(vault: &mut Vault<'_>) -> String {
    let fs = vault
        .workspace
        .read_with(vault.cx, |workspace, _| workspace.app_state().fs.clone());
    fs.load(&vault.folder.join("Note.md"))
        .await
        .expect("read the saved file")
}

fn select(vault: &mut Vault, range: Range<usize>) {
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections
                .select_ranges([MultiBufferOffset(range.start)..MultiBufferOffset(range.end)]);
        });
    });
    draw(vault);
}

fn erase(vault: &mut Vault, forward: bool, word: bool) {
    match (forward, word) {
        (true, false) => vault.cx.dispatch_action(Delete),
        (false, false) => vault.cx.dispatch_action(Backspace),
        (true, true) => vault.cx.dispatch_action(DeleteToNextWordEnd::default()),
        (false, true) => vault
            .cx
            .dispatch_action(DeleteToPreviousWordStart::default()),
    }
    draw(vault);
}

#[gpui::test]
async fn deleting_to_the_start_or_end_of_a_line_keeps_a_drawn_fence(cx: &mut TestAppContext) {
    let source = "# Before\n$$\nx\n$$\n# After\n";
    let mut vault = open(cx, source).await;
    let after = source.find("# After").expect("after");
    select(&mut vault, after..after);
    vault
        .cx
        .dispatch_action(editor::actions::DeleteToBeginningOfLine::default());
    draw(&mut vault);
    assert_eq!(save_and_read(&mut vault).await, source);
    let before = "# Before".len();
    select(&mut vault, before..before);
    vault.cx.dispatch_action(editor::actions::DeleteToEndOfLine);
    draw(&mut vault);
    assert_eq!(save_and_read(&mut vault).await, source);
}

#[gpui::test]
async fn the_properties_survive_deletion_at_either_edge(cx: &mut TestAppContext) {
    let source = "---\ntitle: Test\n---\n# First\n";
    let mut vault = open(cx, source).await;
    let body = source.find('#').expect("heading");
    for word in [false, true] {
        for (forward, range) in [
            (true, 0..0),
            (false, body..body),
            (true, 0..1),
            (false, body - 1..body),
        ] {
            select(&mut vault, range.clone());
            erase(&mut vault, forward, word);
            assert_eq!(
                save_and_read(&mut vault).await,
                source,
                "{range:?} word {word}"
            );
        }
    }
}

#[gpui::test]
async fn a_drawn_block_keeps_the_line_breaks_it_needs(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    for block in [
        "| a | b |\n| - | - |\n| 1 | 2 |",
        "![a](a.png)",
        "![[x.html]]",
        "```mermaid\ngraph TD\nA-->B\n```",
        "$$\nx=1\n$$",
        "> [!note] Title\n> text",
        "> [!note]- Title\n> text",
    ] {
        let source = format!("# Before\n{block}\n# After\n");
        set_note(&mut vault, &source);
        let after = source.find("# After").expect("after");
        for word in [false, true] {
            for (forward, at) in [(false, after), (true, 8)] {
                select(&mut vault, at..at);
                assert!(
                    vault.editor.read_with(vault.cx, |editor, _| {
                        let addon = editor.addon::<LivePreviewAddon>().expect("a note");
                        addon
                            .applied_blocks
                            .iter()
                            .any(|drawn| !drawn.below && drawn.source.contains(block))
                    }),
                    "missing drawing for {block}"
                );
                erase(&mut vault, forward, word);
                assert_eq!(
                    save_and_read(&mut vault).await,
                    source,
                    "{block} {at} word {word}"
                );
            }
        }
    }
}

#[gpui::test]
async fn deleting_a_whole_table_still_works(cx: &mut TestAppContext) {
    let source = "First\n\n| a | b |\n| - | - |\n| 1 | 2 |\n\nLast\n";
    let mut vault = open(cx, source).await;
    let start = source.find('|').expect("first bar");
    let end = source.rfind('|').expect("last bar") + 1;
    select(&mut vault, start..start + 1);
    erase(&mut vault, true, true);
    assert_eq!(save_and_read(&mut vault).await, source);
    select(&mut vault, start..end + 1);
    erase(&mut vault, false, false);
    assert_eq!(save_and_read(&mut vault).await, "First\n\n\nLast\n");
}

#[gpui::test]
async fn deletion_opens_inline_math_before_touching_a_dollar(cx: &mut TestAppContext) {
    let source = "Limit $x = 8$ mm.\n";
    let mut vault = open(cx, source).await;
    let place = source.find("mm").expect("units");
    select(&mut vault, place..place);
    erase(&mut vault, false, false);
    erase(&mut vault, false, false);
    assert_eq!(save_and_read(&mut vault).await, "Limit $x = 8$mm.\n");
    vault.cx.simulate_input("0");
    draw(&mut vault);
    assert_eq!(save_and_read(&mut vault).await, "Limit $x = 80$mm.\n");
}

#[gpui::test]
async fn erasing_at_either_edge_enters_the_visible_words(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    for marked in [
        "$é$",
        "$$é$$",
        r"\(é\)",
        "**é**",
        "*é*",
        "_é_",
        "~~é~~",
        "`é`",
        "``é``",
        "[é](target)",
        "[é][ref]",
        "[[city|é]]",
        "[[é]]",
    ] {
        let source = format!("Before {marked} after.\n");
        for forward in [true, false] {
            for word in [false, true] {
                set_note(&mut vault, &source);
                let place = "Before ".len() + if forward { 0 } else { marked.len() };
                select(&mut vault, place..place);
                erase(&mut vault, forward, word);
                vault.cx.simulate_input("x");
                draw(&mut vault);
                assert_eq!(
                    save_and_read(&mut vault).await,
                    source.replace('é', if forward { "xé" } else { "éx" }),
                    "{marked} forward {forward} word {word}"
                );
            }
        }
    }
}
