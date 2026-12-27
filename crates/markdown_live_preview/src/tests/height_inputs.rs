//! Every block has the same natural height however much room it used to have.

use super::note_files::Vault;
use super::reading_behaviour::{frames, read, switch};
use super::*;
use editor::display_map::{Block, BlockContext, EditorMargins};
use gpui::{AvailableSpace, Pixels, Render, VisualTestContext, div, point, px, size};
use std::collections::BTreeMap;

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

#[gpui::test]
async fn a_height_depends_only_on_its_inputs(cx: &mut TestAppContext) {
    let svg = crate::tests::frames_page::svg(r#"<circle r="30" cx="70" cy="50"/>"#);
    let note = format!(
        r#"---
title: A trial
csl: apa
---

# Text

Compare [@force].

$$a=b$$

```text
two
lines
```

```mermaid
graph TD
A --> B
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

> [!note] Keep
> One paragraph.

$$\frac{{x}}{{y}}$$

## References

{}"#,
        "More words.\n".repeat(90)
    );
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
    let mut vault = read(cx, &files, "Blocks.md").await;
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
        assert_eq!(
            first.keys().copied().collect::<Vec<_>>(),
            [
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
            ]
        );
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
