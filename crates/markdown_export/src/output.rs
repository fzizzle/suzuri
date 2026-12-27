//! Where an export goes. A file with the document's name may be somebody
//! else's work: a teacher's `L05.pdf` lies beside the student's `L05.md`. An
//! export only replaces what an earlier export of the same note wrote, as long
//! as nobody has changed it since. Anything else is for the user to decide.
//!
//! The document is made elsewhere and put here when it is whole. That takes a
//! while, so [`put`] looks again before it writes over anything.

use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result, bail};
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
    /// Neither there nor under a number, as when the folder has become a file.
    Nowhere,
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
    for number in 2..1000 {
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
            State::Foreign(_) => {}
        }
    }
    Place::Nowhere
}

/// What is at the places an export to `output` writes to: what the user means who says Replace.
pub fn as_it_is(
    format: Format,
    output: &Path,
    drawings: &[Drawing],
    note: &Path,
) -> Vec<(PathBuf, String)> {
    files(format, output, drawings)
        .into_iter()
        .filter_map(|file| {
            let found = record(&file, note).ok()?;
            Some((file, found))
        })
        .collect()
}

/// Whether an export of `note` may write over `file` now: nothing is there, an export of the note
/// wrote it, or it is still what the user chose to replace.
pub fn may_write(
    file: &Path,
    note: &Path,
    records: &KeyValueStore,
    replaced: &[(PathBuf, String)],
) -> bool {
    match State::of(&[file.to_path_buf()], note, records) {
        State::Free | State::Own => true,
        State::Foreign(_) => record(file, note).is_ok_and(|now| {
            replaced
                .iter()
                .any(|(path, then)| path == file && *then == now)
        }),
    }
}

/// Puts each finished file at its place, by way of a file in the same folder, or in `beside` while
/// there is none, so that what is there stays whole until the new one is. A link stays, and the
/// file it leads to is written if it exists. When all are ready `may_write` is asked about every
/// place, and one "no" leaves all of them as they are. Says which files it wrote.
pub fn put(
    finished: &[(PathBuf, PathBuf)],
    beside: &Path,
    may_write: impl Fn(&Path) -> bool,
) -> Result<Vec<PathBuf>> {
    let mut ready = Vec::new();
    for (made, place) in finished {
        let writing = || format!("writing {}", place.display());
        let target = what_is_written(place)?;
        let folder = target.parent().filter(|folder| folder.is_dir());
        let waiting = tempfile::Builder::new()
            .prefix(".suzuri-export-")
            .tempfile_in(folder.unwrap_or(beside))
            .with_context(writing)?
            .into_temp_path();
        std::fs::copy(made, &waiting).with_context(writing)?;
        // It keeps the rights of the file whose place it takes.
        if let Ok(there) = std::fs::metadata(&target) {
            std::fs::set_permissions(&waiting, there.permissions()).with_context(writing)?;
        }
        ready.push((waiting, target, place));
    }
    if let Some((.., place)) = ready.iter().find(|(.., place)| !may_write(place)) {
        let name = place.file_name().unwrap_or_default().to_string_lossy();
        match std::fs::read(place) {
            Err(error) if error.kind() != ErrorKind::NotFound => {
                bail!(cannot_be_written_over(place, &error.to_string()));
            }
            _ => bail!(
                "“{name}” came or changed while exporting. It was left as it is. Export again."
            ),
        }
    }
    let mut written = Vec::new();
    for (waiting, target, place) in ready {
        let writing = || format!("writing {}", place.display());
        if let Some(folder) = place.parent() {
            std::fs::create_dir_all(folder).with_context(writing)?;
        }
        waiting.persist(target).with_context(writing)?;
        written.push(place.clone());
    }
    Ok(written)
}

/// The file at `place`, or the one that a link there leads to. What is no file cannot be written
/// over, and a link that leads to none does not say where one should be made.
fn what_is_written(place: &Path) -> Result<PathBuf> {
    let why = match place.canonicalize() {
        Ok(target) if target.is_dir() => "a folder is there".to_string(),
        Ok(target) => return Ok(target),
        Err(error) if error.kind() == ErrorKind::PermissionDenied => error.to_string(),
        // Its file is gone, or it leads in a circle.
        Err(_) if place.is_symlink() => "it is a link that leads to no file".to_string(),
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(place.to_path_buf()),
        Err(error) => error.to_string(),
    };
    bail!(cannot_be_written_over(place, &why))
}

fn cannot_be_written_over(place: &Path, why: &str) -> String {
    let name = place.file_name().unwrap_or_default().to_string_lossy();
    format!("“{name}” cannot be written over: {why}")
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
                Err(error) if error.kind() != ErrorKind::NotADirectory => continue,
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
