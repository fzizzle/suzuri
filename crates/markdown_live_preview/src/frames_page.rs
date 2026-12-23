//! Diagrams with a slider: a page that holds one finished drawing for each
//! setting is read as data, and the drawings are painted in the note.
//!
//! Such a page is an HTML file with a script element whose id is `frames`. Its
//! JSON gives the settings and an SVG for each. Nothing in the page is run.

mod colors;
mod diagram;
mod drawing;
mod geometry;
mod glide;
mod reading;
mod store;

#[cfg(test)]
pub(crate) use colors::note_colors;
pub(crate) use diagram::Diagram;
#[cfg(test)]
pub(crate) use diagram::{Color, Kind};
#[cfg(test)]
pub(crate) use drawing::Mark;
pub(crate) use drawing::{DiagramPainter, Surroundings, height_at};
#[cfg(test)]
pub(crate) use geometry::Command;
#[cfg(test)]
pub(crate) use glide::{Between, shapes_at};
pub(crate) use reading::{Unusable, read_diagram};
pub(crate) use store::{DiagramState, DiagramStore, ShownPage};
