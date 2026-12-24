//! Reading mode looks at the second file of a note, `note.study`, which names
//! the signs of its formulas and tells which row comes from the one above it.
//!
//! [`read`] turns the note and that file into plain data to draw from. It does
//! no work on any page and keeps nothing, so it can run on another thread.

mod read;

pub use read::{Formula, Mark, Name, Row, RowAt, Step, Study, read};
