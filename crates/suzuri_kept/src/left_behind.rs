//! What the program leaves on the disk when it ends in the middle of saving. It is looked at at the
//! next start, kept if it has something new, and then removed.

use crate::{
    join,
    store::{Store, Why, hash, names_in, remove},
};
use anyhow::Result;
use fs::Fs;
use std::path::Path;

/// Never touches a file that another program made, or that is in use now.
pub async fn clean_up(fs: &dyn Fs, store: &Store) -> Result<()> {
    clean(fs, store, is_in_use).await
}

pub(crate) async fn clean(fs: &dyn Fs, store: &Store, is_in_use: fn(&str) -> bool) -> Result<()> {
    let folders = store.folders(fs).await?;
    let mut cleaned = Vec::new();
    for folder in folders {
        match clean_folder(fs, store, &folder, is_in_use).await {
            Ok(()) => cleaned.push(folder),
            Err(error) => log::error!("could not clean up in {folder:?}: {error:#}"),
        }
    }
    for (note, aside) in store.put_aside_before(fs).await? {
        look_at(fs, store, &aside, &note).await?;
    }
    store.forget_folders(fs, &cleaned).await
}

async fn clean_folder(
    fs: &dyn Fs,
    store: &Store,
    folder: &Path,
    is_in_use: fn(&str) -> bool,
) -> Result<()> {
    let names = names_in(fs, folder).await?;
    for name in &names {
        let Some(label) = fs::label_beside(name).filter(|_| !is_in_use(name)) else {
            continue;
        };
        let Some((of_note, expected)) = label.split_once('-') else {
            continue;
        };
        let path = folder.join(name);
        let text = fs.load_bytes(&path).await?;
        if hash(&text) == expected {
            // The text that a new one took the place of, as it was meant.
            remove(fs, &path).await?;
            continue;
        }
        let note = names.iter().find(|name| hash(name.as_bytes()) == of_note);
        // Of a note that is gone too, it can be all there is.
        let note = note.map_or_else(|| folder.join("a note.md"), |note| folder.join(note));
        if is_begun(fs, store, &text, &note).await? {
            remove(fs, &path).await?;
            continue;
        }
        look_at(fs, store, &path, &note).await?;
    }
    Ok(())
}

/// Whether it is the beginning of the text that was saved last, which was to go into this file too.
async fn is_begun(fs: &dyn Fs, store: &Store, text: &[u8], note: &Path) -> Result<bool> {
    // After a power failure a file can have its length and not its end.
    let end = text.iter().rposition(|byte| *byte != 0);
    let text = &text[..end.map_or(0, |end| end + 1)];
    let of_page = text.iter().copied().filter(|byte| *byte != b'\r');
    let seen = store.seen(fs, note, "file").await?.unwrap_or_default();
    Ok(seen.as_bytes().starts_with(&of_page.collect::<Vec<_>>())
        || fs.is_file(note).await && fs.load_bytes(note).await?.starts_with(text))
}

async fn look_at(fs: &dyn Fs, store: &Store, left: &Path, note: &Path) -> Result<()> {
    let text = fs.load_bytes(left).await?;
    let in_note = if fs.is_file(note).await {
        fs.load_bytes(note).await?
    } else {
        Vec::new()
    };
    let missing = join::gives_way(
        &String::from_utf8_lossy(&text),
        &String::from_utf8_lossy(&in_note),
    );
    if !missing.is_empty() {
        store
            .keep(fs, note, &text, Some(&missing), Why::LeftBehind)
            .await?;
    }
    remove(fs, left).await
}

/// Whether the program that made the file is still running. The name has its number.
fn is_in_use(name: &str) -> bool {
    let Some(process) = fs::process_beside(name) else {
        return false;
    };
    process == std::process::id() || is_running(process)
}

#[cfg(unix)]
fn is_running(process: u32) -> bool {
    // SAFETY: The signal 0 only asks whether the process is there.
    i32::try_from(process)
        .is_ok_and(|process| process > 0 && unsafe { libc::kill(process, 0) } == 0)
}

#[cfg(not(unix))]
fn is_running(_: u32) -> bool {
    false
}
