//! Draws a single page, for showing it somewhere other than in the viewer.

use std::{fmt, ops::Range, sync::Arc};

use anyhow::{Context as _, Result, anyhow, ensure};
use gpui::RenderImage;
use hayro::{RenderSettings, hayro_interpret::InterpreterSettings, vello_cpu::color::palette};

use crate::{
    MAX_GPU_TILE_PX,
    pdf_item::is_complete_pdf,
    pdf_renderer::{self, TextGlyph},
};

pub struct PageImage {
    pub image: Arc<RenderImage>,
    /// In PDF points, as is `height`.
    pub width: f32,
    pub height: f32,
    pub page_count: usize,
}

/// The document is fine, but ends before the page asked for.
#[derive(Debug, PartialEq)]
pub struct NoSuchPage {
    pub page_index: usize,
    pub page_count: usize,
}

impl fmt::Display for NoSuchPage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let pages = if self.page_count == 1 {
            "page"
        } else {
            "pages"
        };
        write!(
            formatter,
            "the document has {} {pages}, no page {}",
            self.page_count,
            self.page_index + 1
        )
    }
}

impl std::error::Error for NoSuchPage {}

/// Draws one page, counted from 0, on white. The image is `pixel_width` wide
/// unless the page is so tall that no texture could hold it.
///
/// This reads the document and blocks until the page is drawn. A page the
/// document does not have is a [`NoSuchPage`] error.
pub fn render_page_image(
    pdf_bytes: &[u8],
    page_index: usize,
    pixel_width: u32,
) -> Result<PageImage> {
    // Cut off, a document can still be read, only with fewer pages.
    ensure!(is_complete_pdf(pdf_bytes), "the document is incomplete");
    on_deep_stack("draw the page", || {
        draw_page(pdf_bytes, page_index, pixel_width)
    })
}

/// The text of some pages of a document.
pub struct ReadPages {
    pub page_count: usize,
    pub pages: Vec<PageGlyphs>,
}

/// The letters of a page and where they stand.
pub struct PageGlyphs {
    /// In PDF points, as is `height`.
    pub width: f32,
    pub height: f32,
    /// From top to bottom, and from left to right.
    pub glyphs: Vec<TextGlyph>,
}

/// Reads the text of the pages in `range`, counted from 0, as far as the document has them. Blocks
/// until it is done.
pub fn page_glyphs(pdf_bytes: &[u8], range: Range<usize>) -> Result<ReadPages> {
    ensure!(is_complete_pdf(pdf_bytes), "the document is incomplete");
    on_deep_stack("read the document", || {
        let pdf = pdf_renderer::open_pdf(pdf_bytes)?;
        let pages = pdf.pages();
        let page_count = pages.len();
        let read = |index: usize| {
            let (width, height) = pages.get(index)?.render_dimensions();
            Some(
                pdf_renderer::extract_page_text(&pdf, index).map(|text| PageGlyphs {
                    width,
                    height,
                    glyphs: text.glyphs,
                }),
            )
        };
        Ok(ReadPages {
            page_count,
            pages: range.map_while(read).collect::<Result<_>>()?,
        })
    })
}

/// The interpreter recurses through nested forms and overflows the stack of an executor's thread,
/// which is why the viewer has a thread of its own too.
fn on_deep_stack<T: Send>(purpose: &str, work: impl FnOnce() -> Result<T> + Send) -> Result<T> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("pdf-page-image".into())
            .stack_size(8 * 1024 * 1024)
            .spawn_scoped(scope, work)
            .with_context(|| format!("failed to start a thread to {purpose}"))?
            .join()
            .map_err(|_| anyhow!("a panic, while it should {purpose}"))?
    })
}

fn draw_page(pdf_bytes: &[u8], page_index: usize, pixel_width: u32) -> Result<PageImage> {
    let pdf = pdf_renderer::open_pdf(pdf_bytes)?;
    let pages = pdf.pages();
    let page_count = pages.len();
    let page = pages.get(page_index).ok_or(NoSuchPage {
        page_index,
        page_count,
    })?;
    let (width, height) = page.render_dimensions();
    ensure!(
        width > 0.0 && height > 0.0,
        "page {} has no size",
        page_index + 1
    );

    let scale = (pixel_width as f32 / width)
        .min(MAX_GPU_TILE_PX / width)
        .min(MAX_GPU_TILE_PX / height);
    let pixels = |points: f32| (points * scale).round().max(1.0) as u16;
    let settings = RenderSettings {
        x_scale: scale,
        y_scale: scale,
        // Left to itself the renderer rounds down, a pixel short of the width.
        width: Some(pixels(width)),
        height: Some(pixels(height)),
        bg_color: palette::css::WHITE,
    };
    let pixmap = hayro::render(page, &InterpreterSettings::default(), &settings);
    Ok(PageImage {
        image: pdf_renderer::pixmap_to_render_image(&pixmap)?,
        width,
        height,
        page_count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::navigation_tests::blank_pdf;
    use gpui::{DevicePixels, size};

    #[test]
    fn a_page_renders_at_the_asked_width() {
        // The first page on its side, so that the pages can be told apart.
        let pdf = blank_pdf(2).replacen("[0 0 612 792]", "[0 0 792 612]", 1);
        for (page_index, width, height, pixel_height) in
            [(0, 792.0, 612.0, 773), (1, 612.0, 792.0, 1294)]
        {
            let page = render_page_image(pdf.as_bytes(), page_index, 1000)
                .expect("the document has this page");
            assert_eq!((page.width, page.height), (width, height));
            assert_eq!(page.page_count, 2);
            assert_eq!(
                page.image.size(0),
                size(DevicePixels(1000), DevicePixels(pixel_height))
            );
            let pixels = page.image.as_bytes(0).expect("the image has a frame");
            assert!(pixels.iter().all(|byte| *byte == 255), "paper is white");
        }
    }

    #[test]
    fn a_page_past_the_end_is_an_error() {
        let error = render_page_image(blank_pdf(4).as_bytes(), 8, 100)
            .err()
            .expect("there is no page 9");
        assert_eq!(
            error.downcast_ref::<NoSuchPage>(),
            Some(&NoSuchPage {
                page_index: 8,
                page_count: 4
            })
        );
        assert_eq!(error.to_string(), "the document has 4 pages, no page 9");

        assert!(render_page_image(b"not a document", 0, 100).is_err());
    }

    /// The parser makes do with what it gets, which here is two pages.
    #[test]
    fn a_document_cut_off_is_not_a_shorter_one() {
        let pdf = blank_pdf(3);
        let last_page = pdf.rfind("/Type /Page ").expect("the document has pages");
        let error = render_page_image(&pdf.as_bytes()[..last_page], 2, 100)
            .err()
            .expect("the third page is missing");
        assert!(error.downcast_ref::<NoSuchPage>().is_none(), "{error:#}");
    }

    #[test]
    fn the_pages_that_are_there_are_read() {
        let pdf = blank_pdf(3).replacen("[0 0 612 792]", "[0 0 792 612]", 1);
        let read = page_glyphs(pdf.as_bytes(), 0..2).expect("the document can be read");
        assert_eq!(read.page_count, 3);
        let sizes = |read: &ReadPages| {
            let pages = read.pages.iter();
            pages
                .map(|page| (page.width, page.height, page.glyphs.len()))
                .collect::<Vec<_>>()
        };
        assert_eq!(sizes(&read), [(792., 612., 0), (612., 792., 0)]);
        let read = page_glyphs(pdf.as_bytes(), 2..9).expect("the document can be read");
        assert_eq!(sizes(&read), [(612., 792., 0)]);
        assert!(page_glyphs(&pdf.as_bytes()[..pdf.len() / 2], 0..2).is_err());
    }
}
