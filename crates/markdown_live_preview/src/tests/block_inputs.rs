//! A widget is made anew when something it is made from has changed, and never otherwise.

use editor::test::editor_test_context::EditorTestContext;
use gpui::{SharedString, TestAppContext};
use multi_buffer::{MultiBufferOffset, MultiBufferSnapshot, ToOffset as _};
use text::Point;

use super::markdown_test_context;
use crate::{
    LivePreviewAddon, blocks::BlockInputs, callout_block::toggle_callout, embeds::EmbedState,
    line_pictures::Place, markers::BlockRenderKind, note_files::Lookup,
};

fn place(row: u32, order: usize, snapshot: &MultiBufferSnapshot) -> Option<Place> {
    let under = snapshot.anchor_after(Point::new(row, 0));
    Some(Place { under, order })
}

fn own_section(body: &str) -> Option<Box<EmbedState>> {
    let body = SharedString::from(body.to_string());
    Some(Box::new(EmbedState::OwnSection { body }))
}

fn inputs(snapshot: &MultiBufferSnapshot) -> BlockInputs {
    BlockInputs {
        kind: BlockRenderKind::Quote,
        source: "> words".into(),
        drawn_math: None,
        is_covered: false,
        embed: Some(Box::new(EmbedState::Loading)),
        image_file: Some(Lookup::Searching),
        place: place(1, 0, snapshot),
        below: false,
        collapsed: false,
        held: false,
        is_open: false,
        height_estimate: 1,
        indent_columns: 0,
    }
}

type Change = fn(&mut BlockInputs, &MultiBufferSnapshot);

const MADE_ANEW: [(&str, Change); 14] = [
    ("the kind", |it, _| it.kind = BlockRenderKind::Rule),
    ("the text", |it, _| it.source.push('x')),
    ("a step", |it, _| it.drawn_math = Some("x".into())),
    ("the sheet", |it, _| it.is_covered = true),
    ("a note that is read", |it, _| {
        it.embed = Some(Box::new(EmbedState::Missing))
    }),
    ("a section in its place", |it, _| {
        it.embed = own_section("one")
    }),
    ("a file that is not there", |it, _| {
        it.image_file = Some(Lookup::Missing)
    }),
    ("another line", |it, text| it.place = place(2, 0, text)),
    ("another order", |it, text| it.place = place(1, 1, text)),
    ("under its source", |it, _| it.below = true),
    ("folded", |it, _| it.collapsed = true),
    ("held", |it, _| it.held = true),
    ("a guess of its height", |it, _| it.height_estimate = 2),
    ("an indent", |it, _| it.indent_columns = 2),
];

const STAYS: [(&str, Change); 3] = [
    ("nothing", |_, _| ()),
    ("a row that is open", |it, _| it.is_open = true),
    // Somewhere else in the line.
    ("the end of the line", |it, text| {
        it.place = Some(Place {
            under: text.anchor_after(Point::new(1, 2)),
            order: 0,
        })
    }),
];

#[gpui::test]
async fn test_each_input_of_a_widget_makes_it_anew(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state("ˇone\ntwo\nthree\n");
    let snapshot = cx.update_editor(|editor, _, cx| editor.buffer().read(cx).snapshot(cx));
    let is_same = |change: Change| {
        let mut changed = inputs(&snapshot);
        change(&mut changed, &snapshot);
        let as_before = inputs(&snapshot);
        let is_same = as_before.is_same_widget(&changed, &snapshot);
        let is_same_back = changed.is_same_widget(&as_before, &snapshot);
        assert_eq!(is_same, is_same_back);
        is_same
    };
    let wrong = MADE_ANEW.iter().filter(|(_, change)| is_same(*change));
    let wrong = wrong.map(|(what, _)| format!("{what}: it stays"));
    let gone = STAYS.iter().filter(|(_, change)| !is_same(*change));
    let gone = gone.map(|(what, _)| format!("{what}: it is made anew"));
    let wrong = wrong.chain(gone).collect::<Vec<_>>();
    assert!(wrong.is_empty(), "{wrong:#?}");

    // The body of the card follows the note by itself.
    let [mut one, mut two] = [inputs(&snapshot), inputs(&snapshot)];
    one.embed = own_section("one");
    two.embed = own_section("two");
    assert!(one.is_same_widget(&two, &snapshot));
}

const NOTE: &str = "\
plain

| a | b |
| --- | --- |
| 1 | 2 |

$$
x^2
$$

> [!note] Box
> words

> A quote.

```rust
let a = 1;
```

***

See ![[one.svg]] here

end
";

#[derive(Clone, Copy)]
enum Happens {
    /// The first text becomes the second one.
    Written(&'static str, &'static str),
    CursorAt(&'static str),
    BoxFolded,
}

/// The first line of each widget that was not there before.
fn made_anew(happens: Happens, cx: &mut EditorTestContext) -> Vec<String> {
    let widgets = |cx: &mut EditorTestContext| {
        cx.run_until_parked();
        cx.update_editor(|editor, _, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let addon = editor.addon::<LivePreviewAddon>().expect("it is a note");
            let widgets = addon.applied_blocks.iter().map(|block| {
                let text = snapshot.text_for_range(block.range.clone());
                let text = text.collect::<String>();
                let line = text.lines().next().unwrap_or_default().to_string();
                let start = block.range.start.to_offset(&snapshot);
                (start, line, block.block_id, block.range.clone())
            });
            let mut widgets = widgets.collect::<Vec<_>>();
            widgets.sort_by_key(|(start, ..)| *start);
            widgets
        })
    };
    cx.set_state(&format!("ˇ{NOTE}"));
    let before = widgets(cx);
    assert_eq!(before.len(), 7, "each kind is drawn");
    match happens {
        Happens::Written(old, new) => cx.update_editor(|editor, _, cx| {
            let start = editor.text(cx).find(old).expect("it is in the note");
            let old = MultiBufferOffset(start)..MultiBufferOffset(start + old.len());
            editor.edit([(old, new)], cx);
        }),
        Happens::CursorAt(place) => cx.update_editor(|editor, window, cx| {
            let start = editor.text(cx).find(place).expect("it is in the note");
            let start = MultiBufferOffset(start);
            editor.change_selections(Default::default(), window, cx, |selections| {
                selections.select_ranges([start..start]);
            });
        }),
        Happens::BoxFolded => {
            let is_box = |line: &str| line.starts_with("> [!note]");
            let found = before.iter().find(|(_, line, ..)| is_box(line));
            let range = found.expect("the box is drawn").3.clone();
            let editor = cx.editor.downgrade();
            cx.cx
                .update(|_, cx| toggle_callout(&editor, &range, false, cx));
        }
    }
    let after = widgets(cx).into_iter();
    after
        .filter(|(_, _, id, _)| before.iter().all(|(_, _, other, _)| other != id))
        .map(|(_, line, ..)| line)
        .collect()
}

#[gpui::test]
async fn test_a_widget_is_made_anew_only_for_what_is_in_it(cx: &mut TestAppContext) {
    let rows: [(&str, Happens, &[&str]); 11] = [
        ("a letter", Happens::Written("plain", "plains"), &[]),
        ("lines above", Happens::Written("plain", "a\n\nb\n\nc"), &[]),
        ("the cursor in text", Happens::CursorAt("end"), &[]),
        ("the cursor in a table", Happens::CursorAt("1 |"), &[]),
        ("a cell", Happens::Written("1 |", "7 |"), &["| a | b |"]),
        ("a formula", Happens::Written("x^2", "x^3"), &["$$"]),
        (
            "a box",
            Happens::Written("words", "word"),
            &["> [!note] Box"],
        ),
        ("a quote", Happens::Written("quote", "q"), &["> A q."]),
        ("code", Happens::Written("a = 1", "a = 2"), &["```rust"]),
        (
            "a picture before another",
            Happens::Written("See ", "See ![[two.svg]] "),
            &["![[two.svg]]", "![[one.svg]]"],
        ),
        ("a box is folded", Happens::BoxFolded, &["> [!note] Box"]),
    ];
    let mut cx = markdown_test_context(cx).await;
    let mut wrong = Vec::new();
    for (what, happens, expected) in rows {
        let anew = made_anew(happens, &mut cx);
        if anew != expected {
            wrong.push(format!("{what}: {anew:?} instead of {expected:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
