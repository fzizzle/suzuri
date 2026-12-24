use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use util::rel_path::RelPath;
use worktree::Snapshot;

/// Where a file made from `typed` goes in a folder of notes. A folder named in
/// `typed` is the nearest one of that name, looked for beside the open note and
/// then upwards, so `Lectures/L06` lands in the lectures of the open course. A
/// name without an ending becomes a note.
pub fn new_note_path(
    typed: &RelPath,
    open_note: Option<&RelPath>,
    worktree: &Snapshot,
) -> Arc<RelPath> {
    let typed = with_note_ending(typed);
    let start = open_note
        .and_then(|note| note.parent())
        .unwrap_or(RelPath::empty());
    let typed_folder = typed.parent().unwrap_or(RelPath::empty());
    // Of `Lectures/Week 3`, `Lectures` may exist and `Week 3` be new.
    for named in typed_folder.ancestors().filter(|named| !named.is_empty()) {
        let Ok(rest) = typed.strip_prefix(named) else {
            continue;
        };
        if let Some(found) = start
            .ancestors()
            .find_map(|base| folder_in(base, named, worktree))
        {
            return found.join(rest).into();
        }
    }
    typed
}

/// The folder `named` inside `base`. Capitals count only when two folders differ
/// in nothing else.
fn folder_in(base: &RelPath, named: &RelPath, worktree: &Snapshot) -> Option<Arc<RelPath>> {
    let mut folder: Arc<RelPath> = base.into();
    for name in named.components() {
        let exact = folder.join(RelPath::from_unix_str(name).ok()?);
        let found = worktree
            .entry_for_path(&exact)
            .filter(|entry| entry.is_dir())
            .or_else(|| {
                let name = name.to_lowercase();
                worktree.child_entries(&folder).find(|entry| {
                    entry.is_dir()
                        && entry
                            .path
                            .file_name()
                            .is_some_and(|candidate| candidate.to_lowercase() == name)
                })
            })?
            .path
            .clone();
        folder = found;
    }
    Some(folder)
}

/// `path` as the note it was meant to be: with `.md`, unless it names an ending.
pub fn with_note_ending(path: &RelPath) -> Arc<RelPath> {
    let name = path.file_name().unwrap_or_default();
    if name.is_empty() || has_ending(name) {
        return path.into();
    }
    let dot = if name.ends_with('.') { "" } else { "." };
    let path_with_ending = format!("{}{dot}md", path.as_unix_str());
    RelPath::from_unix_str(&path_with_ending)
        .map(Arc::from)
        .unwrap_or_else(|_| path.into())
}

/// What a note that begins with `line` can be called, without an ending: its words, without the
/// marks of a heading, of bold and the like, and without what some system refuses in a name.
pub fn name_from_line(line: &str) -> Option<String> {
    const LONGEST: usize = 60;
    let plain = line
        .chars()
        .filter(|character| !matches!(character, '*' | '`' | '$' | '"' | '?'))
        .map(|character| match character {
            '#' | '/' | '\\' | ':' | '<' | '>' | '|' | '[' | ']' | '^' => ' ',
            _ if character.is_control() => ' ',
            _ => character,
        })
        .collect::<String>();
    let mut name = String::new();
    let mut length = 0;
    for word in plain.split_whitespace() {
        let word_length = word.chars().count();
        if name.is_empty() {
            name.extend(word.chars().take(LONGEST));
        } else if length + 1 + word_length <= LONGEST {
            name.push(' ');
            name.push_str(word);
        } else {
            break;
        }
        length += 1 + word_length;
    }
    // A dot in front hides a file, and Windows drops one at the end.
    let name = name.trim_matches(['.', ' ']);
    name.chars()
        .any(char::is_alphanumeric)
        .then(|| name.to_string())
}

/// `path` with a number behind the name: `L05 2.pdf` beside `L05.pdf`.
pub fn numbered_path(path: &Path, number: usize) -> PathBuf {
    let mut name = path.file_stem().unwrap_or_default().to_os_string();
    name.push(format!(" {number}"));
    if let Some(ending) = path.extension() {
        name.push(".");
        name.push(ending);
    }
    path.with_file_name(name)
}

/// Whether what follows the last dot is an ending, and not a part of the name as
/// in `1. Shape functions`, `Chapter 1.2` or `TD4 Ex. 2`.
fn has_ending(name: &str) -> bool {
    const LONGEST: usize = "excalidraw".len();
    let Some((stem, ending)) = name.rsplit_once('.') else {
        return false;
    };
    // `.gitignore` is a whole name.
    stem.is_empty()
        || ((1..=LONGEST).contains(&ending.len())
            && ending
                .chars()
                .all(|character| character.is_ascii_alphanumeric())
            && ending
                .chars()
                .any(|character| character.is_ascii_alphabetic()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use util::rel_path::rel_path;

    #[test]
    fn test_a_name_without_an_ending_is_a_note() {
        for (typed, expected) in [
            ("L06", "L06.md"),
            ("Lectures/L06 Gauss points", "Lectures/L06 Gauss points.md"),
            ("1. Shape functions", "1. Shape functions.md"),
            ("Chapter 1.2", "Chapter 1.2.md"),
            ("TD4 Ex. 2", "TD4 Ex. 2.md"),
            ("Loads, springs etc.", "Loads, springs etc.md"),
            ("Résumé", "Résumé.md"),
            ("v2.0/README", "v2.0/README.md"),
        ] {
            assert_eq!(with_note_ending(rel_path(typed)).as_unix_str(), expected);
        }
    }

    #[test]
    fn test_an_ending_that_was_typed_stays() {
        for typed in [
            "L06.md",
            "paper.qmd",
            "solve.py",
            "data.h5",
            "sketch.excalidraw",
            ".gitignore",
            "Lectures/beam.svg",
        ] {
            assert_eq!(with_note_ending(rel_path(typed)).as_unix_str(), typed);
        }
    }

    #[test]
    fn test_a_note_is_called_what_its_first_line_says() {
        for (line, expected) in [
            ("# Gauss points", Some("Gauss points")),
            ("  ## **Bold** `code` and $x^2$ ", Some("Bold code and x 2")),
            ("TD4: Exercise 2 / [[L05]]", Some("TD4 Exercise 2 L05")),
            ("Loads, springs etc.", Some("Loads, springs etc")),
            ("1. Résumé", Some("1. Résumé")),
            ("What is a \"mode\"?", Some("What is a mode")),
            (".hidden", Some("hidden")),
            ("---", None),
            ("#", None),
            ("", None),
        ] {
            assert_eq!(name_from_line(line).as_deref(), expected, "{line}");
        }
        let long = "stiffness ".repeat(20);
        let name = name_from_line(&long).unwrap();
        assert!(name.len() <= 60 && name.ends_with("stiffness"), "{name}");
        assert_eq!(
            name_from_line(&"é".repeat(200)).unwrap().chars().count(),
            60
        );
    }

    #[test]
    fn test_a_number_goes_before_the_ending() {
        for (path, expected) in [
            ("notes/L05.pdf", "notes/L05 2.pdf"),
            ("notes/Chapter 1.2.md", "notes/Chapter 1.2 2.md"),
            ("notes/README", "notes/README 2"),
        ] {
            assert_eq!(numbered_path(Path::new(path), 2), Path::new(expected));
        }
    }
}
