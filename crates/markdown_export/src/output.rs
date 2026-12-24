//! Where an export goes. A file with the document's name may be somebody
//! else's work: a teacher's `L05.pdf` lies beside the student's `L05.md`. An
//! export only replaces what an earlier export of the same note wrote, as long
//! as nobody has changed it since. Anything else is for the user to decide.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use db::kvp::KeyValueStore;
use sha2::{Digest as _, Sha256};
use util::ResultExt as _;

use crate::{Format, pandoc::drawing_folder, preprocess::Drawing};

/// What earlier exports wrote is kept under this name, by path.
const WRITTEN: &str = "markdown_export";

#[derive(Debug, PartialEq)]
pub enum Place {
    /// Nothing is in the way there but an earlier export of the note.
    Ours(PathBuf),
    /// The file called `name` is in the way. Beside it there is room.
    Taken { name: String, beside: PathBuf },
}

/// Where the document goes when it should go to `output`. Reads the files that
/// are there, so it belongs in the background.
pub fn place(
    format: Format,
    output: &Path,
    drawings: &[Drawing],
    note: &Path,
    records: &KeyValueStore,
) -> Place {
    let state = |output: &Path| State::of(&files(format, output, drawings), note, records);
    let State::Foreign(foreign) = state(output) else {
        return Place::Ours(output.to_path_buf());
    };
    let mut number = 2;
    loop {
        let beside = suzuri_notes::numbered_path(output, number);
        match state(&beside) {
            // The user chose to keep both when the note was exported before.
            State::Own => return Place::Ours(beside),
            State::Free => {
                let folder = output.parent().unwrap_or(Path::new(""));
                let name = foreign.strip_prefix(folder).unwrap_or(&foreign);
                return Place::Taken {
                    name: name.display().to_string(),
                    beside,
                };
            }
            State::Foreign(_) => number += 1,
        }
    }
}

/// Remembers that an export of `note` wrote `files`.
pub async fn remember(files: &[PathBuf], note: &Path, records: &KeyValueStore) -> Result<()> {
    for file in files {
        records
            .scoped(WRITTEN)
            .write(key(file), record(file, note)?)
            .await?;
    }
    Ok(())
}

/// Everything an export to `output` may write.
fn files(format: Format, output: &Path, drawings: &[Drawing]) -> Vec<PathBuf> {
    let mut files = vec![output.to_path_buf()];
    if let Some(folder) = drawing_folder(format, output) {
        let folder = output.with_file_name(folder);
        files.extend(
            drawings
                .iter()
                .map(|drawing| folder.join(&drawing.file_name)),
        );
    }
    files
}

enum State {
    Free,
    Own,
    /// With the first file that is not ours to replace.
    Foreign(PathBuf),
}

impl State {
    fn of(files: &[PathBuf], note: &Path, records: &KeyValueStore) -> Self {
        let mut state = Self::Free;
        for file in files {
            // A link that leads nowhere is there too.
            match std::fs::symlink_metadata(file) {
                // What cannot even be looked at, as when its name is too long, cannot be written
                // over either. A file where the folder of the drawings should be is in the way.
                Err(error) if error.kind() != std::io::ErrorKind::NotADirectory => continue,
                _ if is_own(file, note, records) => state = Self::Own,
                _ => return Self::Foreign(file.clone()),
            }
        }
        state
    }
}

fn is_own(file: &Path, note: &Path, records: &KeyValueStore) -> bool {
    let written = records.scoped(WRITTEN).read(&key(file)).log_err().flatten();
    written.is_some_and(|written| {
        record(file, note)
            .log_err()
            .is_some_and(|now| now == written)
    })
}

#[cfg(test)]
pub fn is_remembered(file: &Path, note: &Path, records: &KeyValueStore) -> bool {
    is_own(file, note, records)
}

fn key(file: &Path) -> String {
    file.to_string_lossy().into_owned()
}

/// What tells an export of `note` from every other file.
fn record(file: &Path, note: &Path) -> Result<String> {
    let content =
        std::fs::read(file).with_context(|| format!("reading what is in {}", file.display()))?;
    Ok(format!(
        "{:x} {}",
        Sha256::digest(content),
        note.to_string_lossy()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn drawing() -> Drawing {
        let folder = tempfile::tempdir().expect("a folder");
        fs::write(folder.path().join("page.html"), "<svg></svg>").expect("a page");
        crate::preprocess::preprocess(
            "![](page.html)\n",
            Some(folder.path()),
            &crate::ProjectVault::for_directory(folder.path()),
            &Default::default(),
        )
        .drawings
        .remove(0)
    }

    #[gpui::test]
    async fn an_export_replaces_only_what_the_note_was_exported_to() {
        let records =
            KeyValueStore::open_test_db("an_export_replaces_only_what_the_note_was_exported_to")
                .await;
        let folder = tempfile::tempdir().expect("a folder");
        let note = folder.path().join("L05.md");
        let output = folder.path().join("L05.pdf");
        let place = |note: &Path| place(Format::Pdf, &output, &[], note, &records);
        let taken = |beside: &str| Place::Taken {
            name: "L05.pdf".to_string(),
            beside: folder.path().join(beside),
        };
        assert_eq!(place(&note), Place::Ours(output.clone()));

        fs::write(&output, "of the teacher").expect("a file");
        assert_eq!(place(&note), taken("L05 2.pdf"));
        fs::write(folder.path().join("L05 2.pdf"), "of somebody").expect("a file");
        assert_eq!(place(&note), taken("L05 3.pdf"));

        // Both are kept from now on, without another question.
        let beside = folder.path().join("L05 3.pdf");
        fs::write(&beside, "exported").expect("a file");
        remember(std::slice::from_ref(&beside), &note, &records)
            .await
            .expect("it is remembered");
        assert_eq!(place(&note), Place::Ours(beside.clone()));
        let other_note = folder.path().join("L05.markdown");
        assert_eq!(place(&other_note), taken("L05 4.pdf"));
        fs::write(&beside, "exported, with a remark").expect("a file");
        assert_eq!(place(&note), taken("L05 4.pdf"));

        fs::write(&output, "exported").expect("a file");
        remember(std::slice::from_ref(&output), &note, &records)
            .await
            .expect("it is remembered");
        assert_eq!(place(&note), Place::Ours(output.clone()));
    }

    /// Looking for room beside the file came to no end when a number made the name too long.
    #[gpui::test]
    async fn a_name_with_no_room_for_a_number() {
        let records = KeyValueStore::open_test_db("a_name_with_no_room_for_a_number").await;
        let folder = tempfile::tempdir().expect("a folder");
        let name = "n".repeat(250);
        let output = folder.path().join(format!("{name}.pdf"));
        fs::write(&output, "of the teacher").expect("a file");
        let note = folder.path().join(format!("{name}.md"));
        assert_eq!(
            place(Format::Pdf, &output, &[], &note, &records),
            Place::Taken {
                name: format!("{name}.pdf"),
                beside: folder.path().join(format!("{name} 2.pdf")),
            }
        );
    }

    #[gpui::test]
    async fn drawings_replace_no_other_drawings() {
        let records = KeyValueStore::open_test_db("drawings_replace_no_other_drawings").await;
        let folder = tempfile::tempdir().expect("a folder");
        let note = folder.path().join("L05.md");
        let output = folder.path().join("L05.tex");
        let drawings = [drawing()];
        let kept = folder.path().join("L05-drawings");
        fs::create_dir(&kept).expect("a folder in it");

        let place = |format| place(format, &output, &drawings, &note, &records);
        assert_eq!(place(Format::Latex), Place::Ours(output.clone()));
        let file = kept.join(&drawings[0].file_name);
        fs::write(&file, "by hand").expect("a file");
        assert_eq!(
            place(Format::Latex),
            Place::Taken {
                name: Path::new("L05-drawings")
                    .join(&drawings[0].file_name)
                    .display()
                    .to_string(),
                beside: folder.path().join("L05 2.tex"),
            }
        );
        // The other documents have the drawings inside.
        assert_eq!(place(Format::Html), Place::Ours(output.clone()));
        let in_the_way = folder.path().join("L05-2-drawings");
        fs::write(&in_the_way, "no folder").expect("a file");
        assert!(matches!(
            place(Format::Latex),
            Place::Taken { beside, .. } if beside == folder.path().join("L05 3.tex")
        ));

        remember(&[file], &note, &records)
            .await
            .expect("it is remembered");
        assert_eq!(place(Format::Latex), Place::Ours(output.clone()));
    }
}
