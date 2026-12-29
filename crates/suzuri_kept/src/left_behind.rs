//! What the program leaves on the disk when it ends in the middle of saving. It is looked at at the
//! next start, kept if it has something new, and then removed.

use crate::{
    join,
    store::{Kept, Store, WRITING, Why, hash, names_in, remove},
};
use anyhow::{Context as _, Result};
use fs::Fs;
use std::path::Path;

/// Never touches a file that another program made, or that is in use now.
/// Returns backups that could not be moved into the list of kept versions yet.
pub async fn clean_up(fs: &dyn Fs, store: &Store) -> Result<Vec<Kept>> {
    let mut pending = Vec::new();
    let folders = store.folders(fs).await?;
    let mut cleaned = Vec::new();
    for folder in folders {
        match clean_folder(fs, store, &folder, &mut Vec::new()).await {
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

/// What nobody knows of yet is added to `found`. A file that cannot be read or removed does not stop
/// the look at the others.
pub(crate) async fn clean_folder(
    fs: &dyn Fs,
    store: &Store,
    folder: &Path,
    found: &mut Vec<Kept>,
) -> Result<()> {
    let names = names_in(fs, folder).await?;
    let mut done = Ok(());
    for name in &names {
        let looked = look_at(fs, store, folder, &names, name, found).await;
        done = done.and(looked.with_context(|| format!("could not clean up {name:?}")));
    }
    done
}

async fn look_at(
    fs: &dyn Fs,
    store: &Store,
    folder: &Path,
    names: &[String],
    left: &str,
    found: &mut Vec<Kept>,
) -> Result<()> {
    let label = fs::label_beside(left).unwrap_or_default().split('-');
    let [of_note, expected, run] = label.collect::<Vec<_>>()[..] else {
        return Ok(());
    };
    let Some(_ended) = store.ended(fs, run).await? else {
        return Ok(());
    };
    let path = folder.join(left);
    let text = fs.load_bytes(&path).await?;
    // Names the version that was made of it, or a file that cannot be removed would be told of at
    // every opening.
    let words = String::from_utf8_lossy(&text);
    let mark = hash(&[left.as_bytes(), &text].concat()) + ".left";
    let mark = store.folder_of_seen().join(mark);
    let is_kept = match fs.load(&mark).await {
        Ok(version) => {
            let version = fs.load_bytes(version.as_ref()).await.unwrap_or_default();
            let has_all = |version| join::gives_way(&words, version).is_empty();
            version == text || std::str::from_utf8(&version).is_ok_and(has_all)
        }
        Err(_) => false,
    };
    let note = names.iter().find(|name| hash(name.as_bytes()) == of_note);
    // Else it is the text that a new one took the place of, as it was meant.
    if !is_kept && (note.is_none() || hash(&text) != expected) {
        // Of a note that is gone too, it can be all there is.
        let note = folder.join(note.map_or("a note.md", |note| note));
        let in_note = if fs.is_file(&note).await {
            fs.load_bytes(&note).await?
        } else {
            Vec::new()
        };
        if !join::gives_way(&words, &String::from_utf8_lossy(&in_note)).is_empty() {
            let all = join::gives_way(&words, "");
            let keep = store.keep(fs, &note, &text, Some(&all), Why::LeftBehind);
            let kept = keep.await?;
            let version = kept.path.to_string_lossy().into_owned();
            if !found.contains(&kept) {
                found.push(kept);
            }
            fs.write(&mark, version.as_bytes()).await?;
        }
    }
    remove(fs, &path).await
}
