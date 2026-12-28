use std::{sync::Arc, time::Duration};

use gpui::{AppContext as _, Entity, TestAppContext};
use rand::prelude::*;
use tree_sitter::Node;

use crate::{Buffer, Language, LanguageRegistry, markdown_lang};

const NOTE: &str = "## Above\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n|   |   |\n\nText.\n\n## Below\n\n> | a | b |\n> | - | - |\n> |   |   |\n> quoted\n\n- one\n\n## Last\n\n> [!hint]- What falls?\n> first\n\n```markdown\n|   |   |\n\n## Shown\n\n| a |\n| - |\n|   |\n```\n";

fn read(text: String, language: &Arc<Language>, cx: &mut TestAppContext) -> Entity<Buffer> {
    // With itself known, a note written out in a note is read as one too.
    let registry = Arc::new(LanguageRegistry::test(cx.executor()));
    registry.add(language.clone());
    let buffer = cx.new(|cx| {
        let mut buffer = Buffer::local(text, cx);
        buffer.set_language_registry(registry);
        buffer.set_language(Some(language.clone()), cx);
        buffer
    });
    cx.run_until_parked();
    buffer
}

/// Every node of every layer, with its place.
fn tree(buffer: &Entity<Buffer>, cx: &mut TestAppContext) -> Vec<String> {
    fn walk(node: Node, depth: usize, nodes: &mut Vec<String>) {
        nodes.push(format!("{depth} {} {:?}", node.kind(), node.byte_range()));
        for child in node.children(&mut node.walk()) {
            walk(child, depth + 1, nodes);
        }
    }
    buffer.read_with(cx, |buffer, _| {
        let mut nodes = Vec::new();
        for layer in buffer.snapshot().syntax_layers() {
            walk(layer.node(), 0, &mut nodes);
        }
        nodes
    })
}

#[gpui::test]
fn the_outline_goes_on_below_a_table_with_an_empty_row(cx: &mut TestAppContext) {
    let buffer = read(NOTE.to_string(), &markdown_lang(), cx);
    let headings = buffer.read_with(cx, |buffer, _| {
        let outline = buffer.snapshot().outline(None);
        outline
            .items
            .iter()
            .map(|item| item.text.clone())
            .collect::<Vec<_>>()
    });
    assert_eq!(headings, ["## Above", "## Below", "## Last", "## Shown"]);
    // The letters are for the parser alone.
    assert_eq!(buffer.read_with(cx, |buffer, _| buffer.text()), NOTE);
}

#[gpui::test]
fn windows_line_ends_and_a_table_of_one_empty_row(cx: &mut TestAppContext) {
    for table in ["|   |   |\n", "| 1 | 2 |\n|   |   |\n"] {
        let note = format!("| A | B |\n| --- | --- |\n{table}\n## Below\n");
        for note in [note.replace('\n', "\r\n"), note] {
            let buffer = read(note.clone(), &markdown_lang(), cx);
            let headings =
                buffer.read_with(cx, |buffer, _| buffer.snapshot().outline(None).items.len());
            assert_eq!(headings, 1, "{note:?}");
        }
    }
}

/// The old tree is read again only where the text changed, but typing into one cell of an empty row
/// changes what the parser is told about another.
#[gpui::test(iterations = 8)]
fn after_every_edit_the_tree_is_that_of_a_fresh_reading(cx: &mut TestAppContext, mut rng: StdRng) {
    let language = markdown_lang();
    let buffer = read(NOTE.to_string(), &language, cx);
    buffer.update(cx, |buffer, _| buffer.set_group_interval(Duration::ZERO));
    let pasted = [
        "a",
        " ",
        "  ",
        "|",
        "\n",
        "> ",
        "|   |   |\n",
        "| x |   |\n",
        "## ",
        "- ",
        "é",
        "```\n",
    ];
    let mut history = Vec::new();
    for _ in 0..40 {
        let undo = rng.random_bool(0.15);
        buffer.update(cx, |buffer, cx| {
            if undo {
                buffer.undo(cx);
                return;
            }
            // Several places at once, as with several cursors, before the parser is asked.
            for _ in 0..rng.random_range(1..=3) {
                let text = buffer.text();
                let rows = text
                    .match_indices('|')
                    .map(|(at, _)| at)
                    .collect::<Vec<_>>();
                let mut at = match rows.choose(&mut rng) {
                    Some(&pipe) if rng.random_bool(0.8) => {
                        (pipe + rng.random_range(0..5)).min(text.len())
                    }
                    _ => rng.random_range(0..=text.len()),
                };
                while !text.is_char_boundary(at) {
                    at -= 1;
                }
                let mut end = at;
                let mut new = "";
                if rng.random_bool(0.45) {
                    end = (at + rng.random_range(1..6)).min(text.len());
                    while !text.is_char_boundary(end) {
                        end += 1;
                    }
                }
                if end == at || rng.random_bool(0.3) {
                    new = pasted.choose(&mut rng).unwrap();
                }
                buffer.edit([(at..end, new)], None, cx);
            }
        });
        cx.run_until_parked();
        let text = buffer.read_with(cx, |buffer, _| buffer.text());
        let got = tree(&buffer, cx);
        let fresh = read(text.clone(), &language, cx);
        let expected = tree(&fresh, cx);
        history.push(text);
        assert_eq!(
            got,
            expected,
            "after {:?}",
            history.iter().rev().take(2).rev().collect::<Vec<_>>()
        );
    }
}
