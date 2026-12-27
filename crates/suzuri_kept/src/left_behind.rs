//! What the program leaves on the disk when it ends in the middle of saving. It is looked at at the
//! next start, kept if it has something new, and then removed.

use crate::{
    join,
    store::{Kept, Store, WRITING, Why, hash, names_in, remove},
};
use anyhow::Result;
use fs::Fs;
use std::path::Path;

/// Never touches a file that another program made, or that is in use now.
/// Returns backups that could not be moved into the list of kept versions yet.
pub async fn clean_up(fs: &dyn Fs, store: &Store) -> Result<Vec<Kept>> {
    clean(fs, store, is_in_use).await
}

pub(crate) async fn clean(
    fs: &dyn Fs,
    store: &Store,
    is_in_use: fn(&str) -> bool,
) -> Result<Vec<Kept>> {
    if let Err(error) = store.settle_those_before(fs).await {
        log::error!("the new names of notes are not certain yet: {error:#}");
    }
    let mut pending = Vec::new();
    let folders = store.folders(fs).await?;
    let mut cleaned = Vec::new();
    for folder in folders {
        match clean_folder(fs, store, &folder, is_in_use).await {
            Ok(()) => cleaned.push(folder),
            Err(error) => log::error!("could not clean up in {folder:?}: {error:#}"),
        }
    }
    for (note, aside) in store.put_aside_before(fs).await? {
        let Some(_writing) = fs
            .try_lock_file(&aside.with_file_name(WRITING), fs::FileLockKind::Exclusive)
            .await?
        else {
            continue;
        };
        if !fs.is_file(&aside).await {
            continue;
        }
        // Even a part of a write can have all the paragraphs in a different order.
        // Compare the bytes, including text in older encodings.
        let recover = async {
            let old = fs.load_bytes(&aside).await?;
            if !fs.load_bytes(&note).await.is_ok_and(|now| now == old) {
                store.keep(fs, &note, &old, None, Why::LeftBehind).await?;
            }
            anyhow::Ok(())
        };
        if let Err(error) = recover.await {
            // On a full disk the copy itself can still be read. Leave it for the next start.
            log::error!("could not keep the copy at {aside:?}: {error:#}");
            pending.push(Kept {
                note,
                path: aside,
                is_left: false,
            });
            continue;
        }
        if let Err(error) = remove(fs, &aside).await {
            log::error!("could not remove the copy at {aside:?}: {error:#}");
        }
    }
    if let Err(error) = store.forget_folders(fs, &cleaned).await {
        log::error!("could not forget the folders already checked: {error:#}");
    }
    Ok(pending)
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
        let note = names.iter().find(|name| hash(name.as_bytes()) == of_note);
        if note.is_some() && hash(&fs.load_bytes(&path).await?) == expected {
            // The text that a new one took the place of, as it was meant.
            remove(fs, &path).await?;
            continue;
        }
        // Of a note that is gone too, it can be all there is.
        let note = note.map_or_else(|| folder.join("a note.md"), |note| folder.join(note));
        look_at(fs, store, &path, &note).await?;
    }
    Ok(())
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
