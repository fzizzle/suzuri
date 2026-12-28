//! Page shapes apply to every occurrence in a note. No bitmap or player
//! needs to be requested to give distant pages their current size.
use super::*;
use crate::{frames_page, pdf_page};

pub(super) fn sizes(
    editor: &Editor,
    addon: &LivePreviewAddon,
    setting: Setting,
    cx: &mut App,
) -> HashMap<CustomBlockId, (f64, Status)> {
    let line = setting.line_height;
    let mut pages = HashMap::default();
    for block in &addon.applied_blocks {
        if !matches!(
            block.kind,
            BlockRenderKind::PdfPage { .. } | BlockRenderKind::SliderPage(_)
        ) {
            continue;
        }
        let id = block.block_id;
        let above = line * room_above(editor, id);
        // Page renderers subtract the source indentation themselves. In a book it can
        // differ from the indentation of the finished page.
        let width = setting.width - stands_in(editor, block, setting.em, cx)
            + setting.em * block.indent_columns as f32;
        let metrics = pdf_page::TextMetrics {
            text_width: f32::from(width.max(px(1.))),
            em_width: f32::from(setting.em),
            line_height: f32::from(line),
        };
        let (parts, status) = if let Some(page) =
            pdf_page::PageBlock::new(&block.kind, block.image_file.as_ref(), block.indent_columns)
        {
            let Some((height, numbered, status)) =
                addon.pdf_pages.read(cx).dimensions(metrics, &page)
            else {
                // Error text can wrap. Measure the actual message.
                continue;
            };
            let note = if numbered { line } else { px(0.) };
            ([above, height, note], status)
        } else if let Some(page) = frames_page::PageBlock::of(block) {
            let (height, status) = addon
                .diagrams
                .update(cx, |diagrams, cx| diagrams.dimensions(&page, metrics, cx));
            ([above, height, px(0.)], status)
        } else {
            // A missing file shows its name.
            continue;
        };
        pages.insert(id, (setting.rows(&parts), status));
    }
    pages
}

pub(crate) fn changed_pages(
    editor: &mut Editor,
    cx: &mut Context<Editor>,
) -> HashMap<CustomBlockId, f64> {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return HashMap::default();
    };
    let Some(setting) = addon.heights.setting else {
        return HashMap::default();
    };
    let pages = sizes(editor, addon, setting, cx);
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return HashMap::default();
    };
    let heights = &mut addon.heights;
    let mut changed = HashMap::default();
    let mut dirty = false;
    for block in &addon.applied_blocks {
        if !matches!(
            block.kind,
            BlockRenderKind::PdfPage { .. } | BlockRenderKind::SliderPage(_)
        ) {
            continue;
        }
        let id = block.block_id;
        let Some(input) = heights.inputs.get_mut(&id) else {
            continue;
        };
        let Some(&(rows, status)) = pages.get(&id) else {
            dirty |= heights.measured.remove(&id).is_some();
            dirty |= heights.given.remove(&id).is_some();
            heights.install.remove(&id);
            input.page = None;
            continue;
        };
        // A box around it is kept until its drawing is there, also where the height stays the same.
        dirty |= input.page.replace(status) != Some(status);
        if heights.given.insert(id, rows) != Some(rows) {
            heights.install.remove(&id);
            heights.measured.remove(&id);
            changed.insert(id, rows);
            dirty = true;
        }
    }
    if dirty {
        heights.version.changed();
    }
    changed
}

pub(crate) fn pages_arrived(editor: &mut Editor, cx: &mut Context<Editor>) {
    let heights = changed_pages(editor, cx);
    if !heights.is_empty() {
        editor.set_block_heights_ahead(heights, cx);
    }
}
