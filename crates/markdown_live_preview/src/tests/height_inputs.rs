//! Every block has the same natural height however much room it used to have.

use super::note_files::Vault;
use super::reading_behaviour::{frames, read, switch};
use super::*;
use editor::display_map::{Block, BlockContext, EditorMargins};
use gpui::{AvailableSpace, Pixels, Render, VisualTestContext, div, point, px, size};
use std::collections::{BTreeMap, BTreeSet};

const KINDS: [&str; 15] = [
    "Markdown",
    "Mermaid",
    "PDF",
    "SVG",
    "callout",
    "editable formula",
    "embed",
    "formula",
    "image",
    "properties",
    "quote",
    "references",
    "rule",
    "slider",
    "table",
];

fn name(block: &AppliedBlock) -> &'static str {
    match &block.kind {
        BlockRenderKind::Heading { .. } => panic!("a heading is a native text row"),
        BlockRenderKind::Markdown if block.source.contains("mermaid") => "Mermaid",
        BlockRenderKind::Markdown => "Markdown",
        BlockRenderKind::Quote => "quote",
        BlockRenderKind::Rule => "rule",
        BlockRenderKind::Frontmatter => "properties",
        BlockRenderKind::Table(_) => "table",
        BlockRenderKind::Image { .. } => "image",
        BlockRenderKind::Svg => "SVG",
        BlockRenderKind::PdfPage { .. } => "PDF",
        BlockRenderKind::SliderPage(_) => "slider",
        BlockRenderKind::Embed { .. } => "embed",
        BlockRenderKind::Callout { .. } => "callout",
        BlockRenderKind::References { .. } => "references",
        BlockRenderKind::Math { .. } if block.source.contains("a=b") => "editable formula",
        BlockRenderKind::Math { .. } => "formula",
    }
}

/// Measuring is a view of its own so images and diagrams can ask the window for their resources.
/// Give every renderer the same text metrics, at a new width. In particular this exercises
/// the first measurement of a PDF after a resize, before the next frame can correct it.
struct Measurements {
    editor: Entity<Editor>,
    heights: BTreeMap<&'static str, [Pixels; 3]>,
}

impl Render for Measurements {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (map, style) = self.editor.update(cx, |editor, cx| {
            (editor.display_snapshot(cx), editor.style(cx).clone())
        });
        let editor = self.editor.read(cx);
        let width = editor.last_bounds().expect("note on screen").size.width;
        let blocks = editor
            .addon::<LivePreviewAddon>()
            .expect("a note")
            .applied_blocks
            .iter()
            .map(|block| (name(block), block.block_id))
            .collect::<Vec<_>>();
        let font = window.text_system().resolve_font(&style.text.font());
        let font_size = style.text.font_size.to_pixels(window.rem_size());
        let em_width = window
            .text_system()
            .em_width(font, font_size)
            .expect("font");
        let line_height = style.text.line_height_in_pixels(window.rem_size());
        let margins = EditorMargins {
            viewport_width: width,
            gutter: Default::default(),
            right: width / 4.,
            extended_right: width / 4.,
        };
        for (kind, id) in blocks {
            let block_id = BlockId::Custom(id);
            let Some(Block::Custom(block)) = map.block_for_id(block_id) else {
                panic!("missing {kind}");
            };
            let heights = std::array::from_fn(|index| {
                window.with_id(("measurement", index), |window| {
                    let child = block.render(&mut BlockContext {
                        window,
                        app: cx,
                        anchor_x: px(0.),
                        max_width: width,
                        margins: &margins,
                        em_width,
                        line_height,
                        block_id,
                        height: [1, 1, 100][index],
                        selected: false,
                        editor_style: &style,
                        indent_guide_padding: px(0.),
                    });
                    div()
                        .size_full()
                        .child(child)
                        .into_any_element()
                        .layout_as_root(size(width.into(), AvailableSpace::MinContent), window, cx)
                        .height
                })
            });
            assert!(
                self.heights.insert(kind, heights).is_none(),
                "two {kind} rows"
            );
        }
        div()
    }
}

pub(super) fn measure(
    editor: &Entity<Editor>,
    cx: &mut VisualTestContext,
) -> BTreeMap<&'static str, [Pixels; 3]> {
    let view = cx.update(|_, cx| {
        cx.new(|_| Measurements {
            editor: editor.clone(),
            heights: BTreeMap::new(),
        })
    });
    cx.draw(point(px(0.), px(0.)), size(px(800.), px(600.)), |_, _| {
        view.clone().into_any_element()
    });
    view.read_with(cx, |measured, _| measured.heights.clone())
}

fn measure_at(vault: &mut Vault, scroll: f64) -> (f64, BTreeMap<&'static str, [Pixels; 3]>) {
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        editor.set_scroll_position(point(0., scroll), window, cx);
    });
    vault.cx.run_until_parked();
    let actual = vault
        .editor
        .update(vault.cx, |editor, cx| editor.scroll_position(cx).y);
    (actual, measure(&vault.editor, vault.cx))
}

async fn blocks<'a>(cx: &'a mut TestAppContext, container: &str, tail: &str) -> Vault<'a> {
    let svg = crate::tests::frames_page::svg(r#"<circle r="30" cx="70" cy="50"/>"#);
    let body = format!(
        r#"# Text

Compare [@force].

$$a=b$$

```text
two
lines
```

```mermaid
flowchart LR
  Load --> Stress
  Stress --> Strain
```

> Quoted words.

---

| Name | Load |
| --- | --- |
| Bar | 15 |

![Sketch](force.svg)

{svg}

![[sheet.pdf#page=1|200]]

![[move.html]]

![[Inside]]

> [!note]+ Keep
> One paragraph.

$$\frac{{x}}{{y}}$$

## References"#,
    );
    let mut note = "---\ntitle: A trial\ncsl: apa\n---\n\n".to_owned();
    match container {
        "note" => note.push_str(&body),
        "quote" | "callout" => {
            note.push_str("Start.\n\n");
            if container == "callout" {
                note.push_str("> [!note] Outer\n");
            }
            for line in body.lines() {
                note.push_str(&format!("> {line}\n"));
            }
        }
        _ => unreachable!(),
    }
    note.push_str("\n\n");
    note.push_str(tail);
    let diagram = crate::tests::slider_page::five("load");
    let pdf = crate::tests::pdf_page::sheet(&[(200, 150)]);
    let files = [
        ("Blocks.md", note.as_str()),
        ("force.svg", &svg),
        ("Inside.md", "Embedded text.\n"),
        ("move.html", &diagram),
        ("sheet.pdf", &pdf),
        (
            "refs.bib",
            "@book{force, title={Forces}, date={2001}, publisher={Press}}",
        ),
    ];
    read(cx, &files, "Blocks.md").await
}

#[gpui::test]
async fn a_height_depends_only_on_its_inputs(cx: &mut TestAppContext) {
    let mut vault = blocks(cx, "note", &"More words.\n".repeat(90)).await;
    vault.cx.update(|_, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings
                    .markdown_live_preview
                    .get_or_insert_default()
                    .open_row = Some(true);
            });
        });
    });
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        let start = Point::new(9, 3);
        editor.change_selections(
            editor::SelectionEffects::no_scroll(),
            window,
            cx,
            |selections| {
                selections.select_ranges([start..start]);
            },
        );
    });
    frames(&mut vault);
    assert!(vault.editor.read_with(vault.cx, |editor, _| {
        crate::open_row::open_now(editor).is_some()
    }));

    let mut differences = Vec::new();
    for look in ["writing", "reading"] {
        if look == "reading" {
            switch(&mut vault);
        }
        let (top, first) = measure_at(&mut vault, 0.);
        let (away, second) = measure_at(&mut vault, 18.);
        assert_ne!(top, away);
        assert_eq!(first.keys().copied().collect::<Vec<_>>(), KINDS);
        assert_eq!(first.len(), second.len());
        for (kind, heights) in first {
            let other = second[kind];
            if heights != [heights[0]; 3] || heights != other {
                differences.push(format!("{look} {kind}: {heights:?} vs {other:?}"));
            }
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

/// Watch the change and one extra frame after the app has stopped asking for them.
fn at_rest(vault: &mut Vault, after: &str) {
    at_rest_with(vault, after, 0);
}

/// The size of what is on the screen may only be known as it is drawn: a gap that opens in a box, a
/// diagram that is zoomed. The boxes around it then get their heights within the same frame.
fn at_rest_with(vault: &mut Vault, after: &str, new_heights: usize) {
    frames(vault);
    let during = editor::page_counts::take();
    vault.cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    let rest = editor::page_counts::take();
    assert!(rest.contains_key(&vault.editor.entity_id()));
    assert!(
        during
            .values()
            .all(|count| count.new_heights <= new_heights)
            && rest
                .values()
                .all(|count| count.new_heights == 0 && count.layouts == 1),
        "after {after}, during the change: {during:?}, at rest: {rest:?}"
    );
}

/// The innermost editor that draws the line with the citation, and the line.
fn compared(vault: &mut Vault) -> (Entity<Editor>, Anchor) {
    vault.cx.update(|_, cx| {
        let snapshot = vault.editor.read(cx).buffer().read(cx).snapshot(cx);
        let at = snapshot.text().find("Compare [").unwrap();
        let at = snapshot.anchor_after(MultiBufferOffset(at));
        crate::page::drawn_in(&vault.editor, at, cx)
    })
}

/// What opens below a line, as for a question about it, leaves the line where it is.
fn open_a_gap(vault: &mut Vault, may_move: Pixels) {
    let (editor, at) = compared(vault);
    for (after, gap) in [("opening a gap", Some((at, 2.5))), ("closing a gap", None)] {
        let before = super::book::place_of(vault, "Compare [").top();
        editor.update(vault.cx, |editor, cx| editor.set_opening(gap, cx));
        at_rest_with(vault, after, 1);
        let moved = super::book::place_of(vault, "Compare [").top() - before;
        assert!(moved.abs() <= may_move, "{after} moved the line {moved:?}");
    }
}

async fn check_page(cx: &mut TestAppContext, container: &str) {
    editor::page_counts::take();
    let mut vault = blocks(cx, container, super::book::EXERCISE).await;
    // Keep every kind on screen, including the labelled steps beside their reasons.
    vault.cx.simulate_resize(size(px(800.), px(9000.)));
    at_rest(&mut vault, "opening");
    // The diagram just fits at some widths. Check it before any zoom gesture.
    vault.cx.simulate_scale_factor_change(1.);
    vault.cx.simulate_resize(size(px(560.), px(9000.)));
    at_rest(&mut vault, "a 560 px window");
    vault.cx.simulate_scale_factor_change(2.);
    vault.cx.simulate_resize(size(px(800.), px(9000.)));
    at_rest(&mut vault, "widening again");
    let (editor, _) = compared(&mut vault);
    assert_eq!(editor == vault.editor, container == "note");
    let kinds = editor.read_with(vault.cx, |editor, _| {
        editor
            .addon::<LivePreviewAddon>()
            .unwrap()
            .applied_blocks
            .iter()
            .map(name)
            .collect::<BTreeSet<_>>()
    });
    // Only the note has properties. A body starting with dashes has a rule.
    let mut expected = BTreeSet::from(KINDS);
    if container != "note" {
        expected.remove("properties");
    }
    assert_eq!(kinds, expected, "{container}");

    for (after, folded) in [("folding", true), ("unfolding", false)] {
        let title = vault
            .cx
            .debug_bounds("mdlp-callout-title-Keep")
            .expect("a foldable box");
        vault.cx.simulate_click(title.center(), Modifiers::none());
        at_rest(&mut vault, after);
        assert!(editor.read_with(vault.cx, |editor, _| {
            editor
                .addon::<LivePreviewAddon>()
                .unwrap()
                .applied_blocks
                .iter()
                .any(|block| name(block) == "callout" && block.collapsed == folded)
        }));
    }
    // A box is a whole number of rows while it is written, and shares what is over above and below.
    let line_height = vault.editor.update_in(vault.cx, |editor, window, cx| {
        let text = &editor.style(cx).text;
        text.line_height_in_pixels(window.rem_size())
    });
    let may_move = if container == "note" {
        px(0.)
    } else {
        line_height / 2.
    };
    open_a_gap(&mut vault, may_move);
    let before = super::book::place_of(&mut vault, "Load --> Stress");
    zoom_mermaid(vault.cx, before.center());
    at_rest_with(&mut vault, "zooming", 1);
    let zoomed = super::book::place_of(&mut vault, "Load --> Stress");
    assert!(zoomed.size.height > before.size.height);
    assert!((zoomed.top() - before.top()).abs() <= may_move);

    vault.editor.update_in(vault.cx, |editor, window, cx| {
        let p = Point::new(5, 2);
        editor.change_selections(
            editor::SelectionEffects::no_scroll(),
            window,
            cx,
            |selections| {
                selections.select_ranges([p..p]);
            },
        );
        editor.handle_input("x", window, cx);
    });
    at_rest(&mut vault, "typing");
    for (after, covered) in [("covering", true), ("uncovering", false)] {
        vault.cx.dispatch_action(ToggleSheet);
        at_rest(&mut vault, after);
        assert_eq!(
            vault.editor.read_with(vault.cx, |editor, _| editor
                .addon::<LivePreviewAddon>()
                .unwrap()
                .sheet
                .is_some()),
            covered
        );
    }
    switch(&mut vault);
    at_rest(&mut vault, "reading");
    let steps = vault
        .editor
        .read_with(vault.cx, crate::reading::book::testing::steps);
    assert!(steps.iter().any(|step| step.form == "beside"), "{steps:?}");
    open_a_gap(&mut vault, px(0.));
    vault.cx.simulate_resize(size(px(665.), px(9000.)));
    at_rest(&mut vault, "a new width");
    switch(&mut vault);
    at_rest(&mut vault, "writing");
    let text_size = |vault: &mut Vault| {
        vault.editor.update_in(vault.cx, |editor, window, cx| {
            editor.style(cx).text.font_size.to_pixels(window.rem_size())
        })
    };
    let before = text_size(&mut vault);
    vault.cx.update(|_, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.theme.buffer_font_size = Some(20.0.into());
            });
        });
    });
    at_rest(&mut vault, "a new text size");
    assert_ne!(before, text_size(&mut vault));
    for scale in [1., 1.1, 1.25, 1.5, 1.75, 2.] {
        vault.cx.simulate_scale_factor_change(scale);
        for width in [560., 700., 1100.] {
            vault.cx.simulate_resize(size(px(width), px(9000.)));
            at_rest(&mut vault, &format!("{width} px at scale {scale}"));
        }
        for look in ["reading", "writing"] {
            switch(&mut vault);
            at_rest(&mut vault, &format!("{look} at scale {scale}"));
        }
    }
}

#[gpui::test]
async fn a_page_at_rest_corrects_no_height(cx: &mut TestAppContext) {
    for container in ["note", "quote", "callout"] {
        check_page(&mut cx.clone(), container).await;
    }
}

/// Whether a diagram has a scroll bar is only known once it is laid out. It must not be higher for
/// it, or the page is laid out anew each time the bar comes or goes.
#[gpui::test]
async fn a_diagram_that_just_fits_comes_to_rest(cx: &mut TestAppContext) {
    let nodes = ["Load", "Stress", "Strain", "Length", "Angle"];
    for count in 2..=nodes.len() {
        let chain = nodes[..count].join(" --> ");
        let note = format!("Loads.\n\n```mermaid\nflowchart LR\n  {chain}\n```\n\nBelow.\n");
        let mut cx = cx.clone();
        let mut vault = read(&mut cx, &[("Diagram.md", &note)], "Diagram.md").await;
        vault.cx.simulate_scale_factor_change(1.);
        let mut heights = BTreeMap::<_, Vec<_>>::new();
        for width in (300..=1100).step_by(100) {
            vault.cx.simulate_resize(size(px(width as f32), px(600.)));
            for look in ["writing", "reading"] {
                at_rest(&mut vault, &format!("{look} {count} at {width} px"));
                let height = super::book::place_of(&mut vault, "Load -->").size.height;
                heights.entry(look).or_default().push(height);
                switch(&mut vault);
            }
        }
        for (look, heights) in heights {
            let first = heights[0];
            assert!(heights.iter().all(|it| *it == first), "{look}: {heights:?}");
        }
    }
}
