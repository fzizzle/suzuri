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
