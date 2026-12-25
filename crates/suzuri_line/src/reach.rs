//! Within reach: what a line of a note needs from elsewhere, each open at the right place. Its
//! question, the formula in the formula book, the exercise on its sheet.
//!
//! `blocks` cuts a note into its lines, `find` tells what a line needs, and `sheet` finds an
//! exercise in a PDF.

mod blocks;
mod find;
#[cfg(test)]
pub(crate) mod invented;
mod sheet;
