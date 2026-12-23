//! Diagrams with a slider: a page that holds one finished drawing for each
//! setting is read as data, and the drawings are painted in the note.
//!
//! Such a page is an HTML file with a script element whose id is `frames`. Its
//! JSON gives the settings and an SVG for each. Nothing in the page is run.
//!
//! A page without them is one quiet line that opens it in the browser.

mod block;
mod colors;
mod diagram;
mod drawing;
mod geometry;
mod glide;
mod lines;
mod on_paper;
mod playing;
mod reading;
mod slider;
mod speed;
mod store;
mod view;

pub(crate) use block::{
    NoteDiagrams, PageBlock, files_changed, look_beside_picture, register, render_page_block,
    replace_pictures,
};
pub(crate) use lines::{PageLine, iframes};
pub use on_paper::ExportedPage;

#[cfg(test)]
pub(crate) use {
    colors::note_colors,
    diagram::{Color, Diagram, Kind},
    drawing::{DiagramPainter, Mark, Surroundings, height_at},
    geometry::Command,
    glide::{Between, shapes_at},
    lines::PageSource,
    reading::{Unusable, drawing_as_written, read_diagram},
    speed::Speed,
    store::{DiagramState, DiagramStore, ShownPage, has_store, kept_pages},
    view::DiagramView,
};
