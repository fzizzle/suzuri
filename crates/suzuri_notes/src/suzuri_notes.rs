//! What a folder of notes is, and what follows from it for finding and making
//! notes. The finder, the file list and the command list ask here, so that they
//! agree, and a folder of code keeps Zed's behaviour in all three.

mod folder;
mod new_note;

pub use folder::{is_folder_of_notes, newest_notes};
pub use new_note::{name_from_line, new_note_path, numbered_path, with_note_ending};
pub use suzuri_note_text::is_note_ending;
