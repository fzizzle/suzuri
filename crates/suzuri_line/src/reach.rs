//! Within reach: what a line of a note needs from elsewhere, each open at the right place. Its
//! question, the formula in the formula book, the exercise on its sheet.
//!
//! `blocks` cuts a note into its lines, `find` tells what a line needs, and `sheet` finds an
//! exercise in a PDF. `pages` and `typeset` cut what is found into pieces that can be laid out,
//! `within` has them ready before they are asked for, and `draw` puts them beside the line.

mod blocks;
mod draw;
mod find;
#[cfg(test)]
pub(crate) mod invented;
mod pages;
mod sheet;
mod typeset;
mod within;

pub use draw::ReachLayer;
pub use within::{MOST_PICTURES, THINGS, Thing, WithinReach};
