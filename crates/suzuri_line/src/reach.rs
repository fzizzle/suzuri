//! Within reach: what a line of a note needs from elsewhere, each open at the right place. Its
//! question, the formula in the formula book, the exercise on its sheet.
//!
//! `blocks` cuts a note into its lines, `find` tells what a line needs, and `sheet` finds an
//! exercise in a PDF. `pages` and `typeset` cut what is found into pieces that can be laid out,
//! `within` has them ready before they are asked for, `moving` says how far each has come, `draw`
//! puts them beside the line, and `hold` is what a held Space does with them.

mod blocks;
mod draw;
mod find;
mod hold;
#[cfg(test)]
pub(crate) mod invented;
mod moving;
mod pages;
mod sheet;
mod typeset;
mod within;

pub use find::{book_near_path, finds_formulas, is_book_file, names_a_book, study_places};
pub(crate) use hold::init;
