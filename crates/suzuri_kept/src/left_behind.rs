//! What an interrupted save leaves on disk. Check at startup and when a note opens.

use crate::{
    join,
    store::{Kept, Run, Store, WRITING, Why, hash, names_in, remove},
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
        match clean_folder(fs, store, &folder, &mut pending).await {
            Ok(true) => cleaned.push(folder),
            Ok(false) => {}
            Err(error) => log::error!("could not clean up in {folder:?}: {error:#}"),
        }
    }
    pending.retain(Kept::is_backup);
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
/// the look at the others. False means a live backup still needs the folder on the startup list.
pub(crate) async fn clean_folder(
    fs: &dyn Fs,
    store: &Store,
    folder: &Path,
    found: &mut Vec<Kept>,
) -> Result<bool> {
    let names = names_in(fs, folder).await?;
    let mut done = Ok(true);
    for name in &names {
        let looked = look_at(fs, store, folder, &names, name, found).await;
        let looked = looked.with_context(|| format!("could not clean up {name:?}"));
        done = done.and_then(|done| looked.map(|finished| done && finished));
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
) -> Result<bool> {
    let Some(label) = fs::label_beside(left) else {
        return Ok(true);
    };
    let parts = label.split('-').collect::<Vec<_>>();
    let (of_note, expected, run, backup) = match parts[..] {
        [name, expected, run] => (name, expected, run, false),
        ["aside", name, original, run] => (name, original, run, true),
        _ => return Ok(true),
    };
    let name = names.iter().find(|name| hash(name.as_bytes()) == of_note);
    let note = folder.join(name.map_or("a note.md", |name| name));
    let path = folder.join(left);
    let (run, identity) = match run.split_once('~') {
        Some((run, identity)) if backup => (run, Some(identity)),
        _ => (run, None),
    };
    let (ended, unclaimed) = match store.run_status(fs, run).await {
        // A second start must leave the folder on the list for the next one.
        Ok(Run::Live) => return Ok(!backup),
        Ok(Run::Ended(lock)) => (Some(lock), Ok(true)),
        Ok(Run::Unknown) => (None, Ok(true)),
        // A marker may become readable again. Retry unless the copy identifies itself.
        Err(error) => (None, Err(error)),
    };
    if ended.is_none() {
        let Some((file, location)) = identity.and_then(|id| id.split_once('~')) else {
            return unclaimed;
        };
        if name.is_none() {
            return unclaimed;
        }
        let (by_file, by_path) = store.local_backup_ids(fs, &note).await?;
        if file != by_file && location != by_path {
            return unclaimed;
        }
    }
    let text = if backup {
        if !fs.is_file(&path).await || fs.is_symlink(&path).await? {
            return unclaimed;
        }
        let Some(text) = fs.read_backup(&path).await? else {
            return Ok(false);
        };
        if hash(&text) != expected {
            return unclaimed;
        }
        text
    } else {
        fs.load_bytes(&path).await?
    };
    // Names the version that was made of it, or a file that cannot be removed would be told of at
    // every opening.
    let words = String::from_utf8_lossy(&text);
    let mark = hash(&[left.as_bytes(), &text].concat()) + ".left";
    let mark = store.folder_of_seen().join(mark);
    let version = match fs.load(&mark).await {
        Ok(version) => fs.load_bytes(version.as_ref()).await.ok(),
        Err(_) => None,
    };
    let is_kept = version.is_some_and(|version| {
        let has_all = |version| join::gives_way(&words, version).is_empty();
        version == text || !backup && std::str::from_utf8(&version).is_ok_and(has_all)
    });
    if !is_kept && (backup || name.is_none() || hash(&text) != expected) {
        let now = if fs.is_file(&note).await {
            Some(fs.load_bytes(&note).await?)
        } else {
            None
        };
        let missing = if backup {
            now.as_ref() != Some(&text)
        } else {
            let now = String::from_utf8_lossy(now.as_deref().unwrap_or_default());
            !join::gives_way(&words, &now).is_empty()
        };
        if missing {
            let all = (!backup).then(|| join::gives_way(&words, ""));
            let keep = store.keep(fs, &note, &text, all.as_deref(), Why::LeftBehind);
            let kept = match keep.await {
                Ok(kept) => kept,
                Err(error) => {
                    if backup {
                        found.push(Kept {
                            note,
                            path,
                            is_left: false,
                        });
                    }
                    return Err(error);
                }
            };
            let version = kept.path.to_string_lossy().into_owned();
            if !found.contains(&kept) {
                found.push(kept);
            }
            fs.write(&mark, version.as_bytes()).await?;
        }
    }
    // Only a known ended run gives permission to remove a file beside a note.
    if ended.is_some() {
        remove(fs, &path).await?;
    }
    Ok(true)
}
