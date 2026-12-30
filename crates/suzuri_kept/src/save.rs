//! Saving a note, so that at no moment there is half of one on the disk, and nothing is written
//! over that no page has seen.

use crate::{
    join,
    questions::Questions,
    store::{Kept, LastSaved, Store, Why, hash, remove},
};
use anyhow::{Context as _, Result, bail};
use encoding_rs::Encoding;
use fs::{FileHandle, Fs, MTime};
use gpui::BackgroundExecutor;
use std::{
    borrow::Cow,
    io,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};
use text::LineEnding;

/// Another program that writes a file is done with it when it was not touched for so long.
const AT_REST: Duration = Duration::from_secs(1);

pub const IS_GONE: &str = "The note is no longer in its folder";

/// How a text is written in its file.
#[derive(Clone, Copy)]
pub struct Format {
    pub line_ending: LineEnding,
    pub encoding: &'static Encoding,
    pub has_bom: bool,
}

impl Default for Format {
    fn default() -> Self {
        Self {
            line_ending: LineEnding::Unix,
            encoding: encoding_rs::UTF_8,
            has_bom: false,
        }
    }
}

impl Format {
    pub fn write(self, text: &str) -> Result<Vec<u8>> {
        let text = match self.line_ending {
            LineEnding::Unix => text.to_string(),
            LineEnding::Windows => text.replace('\n', "\r\n"),
        };
        file_content::encode_for_save(text, self.encoding, self.has_bom)
    }

    fn read(self, bytes: &[u8]) -> Option<String> {
        let (text, _, has_errors) = self.encoding.decode(bytes);
        let mut text = if has_errors {
            Cow::Owned(file_content::decode_text(bytes.to_vec()).ok()?.text)
        } else {
            text
        };
        if text.contains('\r') {
            text = text.replace("\r\n", "\n").replace('\r', "\n").into();
        }
        Some(text.into_owned())
    }
}

/// What the page takes to be in the file.
pub enum Expected {
    Text(String),
    /// The note is new, or it was asked to make it again.
    NoFile,
}

pub struct NewText {
    /// A number of its own for every page. What a page wrote itself, it has seen.
    pub page: u64,
    pub text: String,
    pub format: Format,
    pub expected: Expected,
}

impl NewText {
    fn expected_text(&self) -> &str {
        match &self.expected {
            Expected::Text(text) => text,
            Expected::NoFile => "",
        }
    }

    /// What of a file no page has seen.
    fn unseen_in(&self, bytes: &[u8]) -> Unseen {
        let Some(text) = self.format.read(bytes) else {
            return Unseen::Unreadable;
        };
        let expected = self.expected_text();
        // The *next* encoding need not be the one in which this page was opened.
        if text == expected
            || (self.format.encoding != encoding_rs::UTF_8
                && std::str::from_utf8(bytes).is_ok_and(|old| {
                    let old = old.strip_prefix('\u{feff}').unwrap_or(old);
                    old == expected
                        || old.contains('\r')
                            && old.replace("\r\n", "\n").replace('\r', "\n") == expected
                }))
        {
            return Unseen::AsExpected;
        }
        let not_expected = join::gives_way(&text, expected);
        let mut unseen = join::gives_way(&text, &self.text);
        unseen.retain(|paragraph| not_expected.contains(paragraph));
        Unseen::Paragraphs(unseen)
    }
}

enum Unseen {
    AsExpected,
    Paragraphs(Vec<String>),
    Unreadable,
}

impl Unseen {
    fn is_nothing(&self) -> bool {
        match self {
            Self::AsExpected => true,
            Self::Paragraphs(paragraphs) => paragraphs.is_empty(),
            Self::Unreadable => false,
        }
    }

    fn paragraphs(&self) -> Option<&[String]> {
        match self {
            Self::Paragraphs(paragraphs) => Some(paragraphs),
            Self::AsExpected | Self::Unreadable => None,
        }
    }
}

/// The file put in place by an atomic save. Either name can be gone by the
/// time the list of files looks again.
pub struct PlacedNote {
    pub path: PathBuf,
    pub inode: u64,
    pub file: Option<Arc<dyn FileHandle>>,
    pub folder: Option<Arc<dyn FileHandle>>,
}

/// What came of saving a note.
#[must_use]
pub struct Saved {
    /// When the text of the page was written, and not what the file has a moment later: that can
    /// already be another one.
    pub mtime: Result<MTime>,
    /// Other versions that came in the meantime. The student is to be told of them, also if the note
    /// was not saved after all.
    pub kept: Vec<Kept>,
    pub recorded: bool,
    pub placed: Option<PlacedNote>,
}

/// Whatever goes wrong, the page is to keep what it has, and the file has its old text or the new
/// one afterwards. Only a file that had to be written over, and can then be given neither, is left
/// with a part; the old text is then in the store or beside the note.
pub async fn save(
    fs: &dyn Fs,
    executor: &BackgroundExecutor,
    store: &Store,
    note: &Path,
    new: NewText,
) -> Saved {
    let mut kept = Vec::new();
    let mut recorded = true;
    let mut placed = None;
    let mtime = async {
        let bytes = new.format.write(&new.text)?;
        let last_saved = store.last_saved(note).await;
        let mut last_saved = last_saved.lock().await;
        let written = store.note_written(fs, note, new.expected_text(), &new.text);
        recorded &= written.await.is_ok();
        let questions = store.questions(fs, note).await.unwrap_or_default();
        let mut saving = Saving {
            fs,
            executor,
            store,
            note,
            folder: None,
            placed: &mut placed,
            bytes: &bytes,
            new: &new,
            last_saved: &last_saved,
            questions: &questions,
            recorded: &mut recorded,
            backups: Vec::new(),
        };
        let mtime = saving.run(&mut kept).await?;
        last_saved.set(new.page, &new.text, new.expected_text());
        recorded &= store.questions_saved(fs, note, &new.text).await.is_ok();
        match store.ask_about(fs, note, None, &new.text).await {
            Ok(replaced) => kept.extend(replaced),
            Err(_) => recorded = false,
        }
        recorded &= store.remember(fs, note, &new.text).await.is_ok();
        Ok(mtime)
    }
    .await;
    Saved {
        mtime,
        kept,
        recorded,
        placed,
    }
}

/// As a page has it that reads the file.
pub(crate) async fn text_in(fs: &dyn Fs, file: &Path) -> Option<String> {
    let bytes = fs.load_bytes(file).await.ok()?;
    let mut text = file_content::decode_text(bytes).ok()?.text;
    LineEnding::normalize(&mut text);
    Some(text)
}

struct Saving<'a> {
    fs: &'a dyn Fs,
    executor: &'a BackgroundExecutor,
    store: &'a Store,
    note: &'a Path,
    /// Held open, so that it is found under another name too.
    folder: Option<Arc<dyn FileHandle>>,
    placed: &'a mut Option<PlacedNote>,
    new: &'a NewText,
    bytes: &'a [u8],
    last_saved: &'a LastSaved,
    /// What is asked about need not be on the page.
    questions: &'a Questions,
    recorded: &'a mut bool,
    backups: Vec<fs::FileLock>,
}

impl Saving<'_> {
    fn unseen_in(&self, old: &[u8]) -> Unseen {
        let old_text = self.new.format.read(old);
        if old_text.is_some_and(|old| self.last_saved.is(self.new.page, &old)) {
            Unseen::AsExpected
        } else {
            let mut unseen = self.new.unseen_in(old);
            if let Unseen::Paragraphs(paragraphs) = &mut unseen {
                self.questions.take_out_of(paragraphs);
            }
            unseen
        }
    }

    async fn run(&mut self, kept: &mut Vec<Kept>) -> Result<MTime> {
        let folder = self.note.parent().context("The note has no folder")?;
        // One look says whether the note is new. One that goes after it is found gone by what
        // writes it, and is not made again.
        let file = self.fs.metadata(self.note).await?;
        if file.as_ref().is_some_and(|file| file.is_symlink) {
            bail!("The file was replaced by a link. Use Save As.");
        }
        let is_new = file.is_none();
        if is_new {
            if let Expected::Text(_) = self.new.expected {
                bail!(IS_GONE);
            }
            self.fs.create_dir(folder).await?;
        }
        *self.recorded &= self.store.note_folder(self.fs, folder).await.is_ok();
        let beside = fs::path_beside(self.note, &self.label());
        self.folder = self.fs.open_handle(folder).await.ok();
        if is_new {
            return self.make(&beside, kept).await;
        }
        let written = self
            .fs
            .write_beside(&beside, Some(self.note), self.bytes)
            .await;
        let Some(mtime) = written.map_err(say_gone)? else {
            return self.write_over(kept).await;
        };
        // Afterwards the note can have another name at once, and nobody could ask for its number.
        let placed = self.fs.metadata(&beside).await.ok().flatten();
        let handle = if self.store.placed.is_some() {
            self.fs.open_handle(&beside).await.ok()
        } else {
            None
        };
        match self.fs.change_places(&beside, self.note).await {
            Ok(()) => {
                if let (Some(tell), Some(file)) = (&self.store.placed, placed) {
                    tell(file.inode, mtime);
                    *self.placed = Some(PlacedNote {
                        path: self.note.to_owned(),
                        inode: file.inode,
                        file: handle,
                        folder: self.folder.clone(),
                    });
                }
                self.look_at_old(beside, mtime, kept).await
            }
            Err(error) => {
                remove(self.fs, &beside).await?;
                if error.kind() == io::ErrorKind::NotFound {
                    return Err(say_gone(error));
                }
                self.write_over(kept).await
            }
        }
    }

    /// By this a file that is left behind is known: which note it is of, and what the page took to
    /// be in it.
    fn label(&self) -> String {
        let name = self.note.file_name().unwrap_or_default();
        let expected = self.new.expected_text();
        // The note can be about to get an encoding that does not have all the letters it had.
        let expected = self
            .new
            .format
            .write(expected)
            .unwrap_or_else(|_| expected.into());
        let name = hash(name.as_encoded_bytes());
        format!("{name}-{}-{}", hash(&expected), self.store.run())
    }

    async fn make(&mut self, beside: &Path, kept: &mut Vec<Kept>) -> Result<MTime> {
        let mtime = self.fs.write_beside(beside, None, self.bytes).await?;
        let mtime = mtime.context("The file could not be made")?;
        match self.fs.rename(beside, self.note, Default::default()).await {
            Ok(()) => Ok(mtime),
            Err(error) => {
                // Somebody else made one at this very moment.
                if is_already_there(&error)
                    && self.fs.change_places(beside, self.note).await.is_ok()
                {
                    return self.look_at_old(beside.into(), mtime, kept).await;
                }
                remove(self.fs, beside).await?;
                Err(error)
            }
        }
    }

    /// The name of the file `beside` the note, if the folder of the note has another one by now.
    fn moved_to(&self, beside: &Path) -> Option<PathBuf> {
        let folder = self.folder.as_ref()?.current_path(self.fs).ok()?;
        Some(folder.join(beside.file_name()?)).filter(|moved| moved != beside)
    }

    /// The two have changed places, and `beside` has what was in the file until then.
    async fn look_at_old(
        &mut self,
        mut beside: PathBuf,
        mtime: MTime,
        kept: &mut Vec<Kept>,
    ) -> Result<MTime> {
        let (mut known, mut is_done) = (None, false);
        // Another program can have it open and write on in it, here where nobody looks for it. So it
        // is removed only as it was read last, and where it was read.
        loop {
            if let Some(moved) = self.moved_to(&beside) {
                beside = moved;
            } else if is_done {
                return Ok(mtime);
            }
            let read = self.fs.read_with_mtime(&beside).await;
            if read.is_err() && self.moved_to(&beside).is_some() {
                continue;
            }
            // It was removed before the folder moved.
            if is_done && matches!(&read, Err(error) if error.kind() == io::ErrorKind::NotFound) {
                return Ok(mtime);
            }
            let (old, written_at) = read.map_err(|error| fs::HalfWritten {
                at: Some(mtime),
                error: error.into(),
            })?;
            is_done = false;
            let unseen = self.unseen_in(&old);
            let is_known = matches!(unseen, Unseen::AsExpected) || known.as_ref() == Some(&old);
            let age = SystemTime::now().duration_since(written_at.timestamp_for_user());
            let is_being_written = age.is_ok_and(|age| age < AT_REST);
            if !is_known && is_being_written {
                self.executor.timer(AT_REST).await;
            } else if is_known || unseen.is_nothing() {
                self.finish_with(&beside).await;
                is_done = true;
            } else if let Err(error) = self.keep(&old, &unseen, kept).await {
                self.put_back(&beside, mtime).await?;
                return Err(error);
            } else {
                known = Some(old);
            }
        }
    }

    async fn keep(&mut self, old: &[u8], unseen: &Unseen, all: &mut Vec<Kept>) -> Result<()> {
        let why = Why::CameWhileSaving;
        let keep = self
            .store
            .keep(self.fs, self.note, old, unseen.paragraphs(), why);
        let kept = match keep.await {
            Ok(k) => k,
            Err(_) => {
                *self.recorded = false;
                let (path, lock) = self.backup(old).await?;
                self.backups.push(lock);
                Kept {
                    note: self.note.into(),
                    path,
                    is_left: false,
                }
            }
        };
        if !all.contains(&kept) {
            all.push(kept);
        }
        Ok(())
    }

    async fn backup(&self, old: &[u8]) -> Result<(PathBuf, fs::FileLock)> {
        let name = self.note.file_name().unwrap_or_default();
        let name = hash(name.as_encoded_bytes());
        let (file, location) = self.store.local_backup_ids(self.fs, self.note).await?;
        let run = self.store.run();
        let label = format!("aside-{name}-{}-{run}~{file}~{location}", hash(old));
        let path = fs::path_beside(self.note, &label);
        let lock = self
            .fs
            .write_backup(&path, old)
            .await
            .context("Could not protect the old copy. Use Save As to save elsewhere.")?;
        Ok((path, lock))
    }

    /// The other version could not be kept, so it goes back to its place. The page has the new one.
    async fn put_back(&self, beside: &Path, mtime: MTime) -> Result<()> {
        self.fs
            .change_places(beside, self.note)
            .await
            .map_err(|error| fs::HalfWritten {
                at: Some(mtime),
                error: error.into(),
            })?;
        // A third version, if it is not the text of the page. It is found at the next start.
        if self.fs.load_bytes(beside).await? == self.bytes {
            remove(self.fs, beside).await?;
        }
        Ok(())
    }

    /// The note is already safe. A copy left here can be found again at the next start.
    async fn finish_with(&self, path: &Path) {
        if let Err(error) = remove(self.fs, path).await {
            log::error!("could not remove the copy at {path:?}: {error:#}");
        }
    }

    /// Where two files cannot change places, or the note would not be the same file afterwards: it
    /// can have a second name or belong to somebody else. It stays there all the time, for whoever
    /// watches it. What it had is put aside meanwhile, as the program can end in the middle.
    async fn write_over(&mut self, kept: &mut Vec<Kept>) -> Result<MTime> {
        const TRIES: usize = 5;

        let mut previous = None;
        for _ in 0..TRIES {
            let (old, _) = self.fs.read_with_mtime(self.note).await.map_err(say_gone)?;
            let unseen = self.unseen_in(&old);
            if !unseen.is_nothing() && previous.as_ref() != Some(&old) {
                self.keep(&old, &unseen, kept).await?;
            }
            let backup = self.store.put_aside(self.fs, self.note, &old).await;
            let (aside, _writing) = match backup {
                Ok(backup) => backup,
                Err(_) => {
                    *self.recorded = false;
                    self.backup(&old).await?
                }
            };
            let written = self.fs.overwrite_if(self.note, &old, self.bytes).await;
            let error = match written {
                Ok(Some(mtime)) => {
                    self.finish_with(&aside).await;
                    return Ok(mtime);
                }
                // The file changed or is still busy. Keep the same displaced text only once.
                Ok(None) => {
                    previous = Some(old);
                    self.finish_with(&aside).await;
                    continue;
                }
                Err(error) => error,
            };
            let (is_as_before, half_at) = match self.fs.read_with_mtime(self.note).await {
                Ok((now, _)) if now == old => (true, None),
                Ok((now, at)) if is_half_written(&now, &old, self.bytes) => {
                    let back = self.fs.overwrite_if(self.note, &now, &old).await;
                    let restored = back.is_ok_and(|written| written.is_some());
                    (restored, (!restored).then_some(at))
                }
                _ => (false, None),
            };
            // Else it is found at the next start.
            if is_as_before {
                self.finish_with(&aside).await;
                if error.kind() == io::ErrorKind::Unsupported {
                    return Err(error)
                        .context("Cannot write this file safely. Use Save As to save elsewhere.");
                }
                return Err(say_gone(error));
            }
            if error.kind() == io::ErrorKind::NotFound {
                return Err(say_gone(error));
            }
            return Err(fs::HalfWritten {
                at: half_at,
                error: say_gone(error),
            }
            .into());
        }
        bail!("Another program is writing this file")
    }
}

/// Whether `now` is what is there when writing `new` over `old` stops in the middle, and not what
/// another program has written.
fn is_half_written(now: &[u8], old: &[u8], new: &[u8]) -> bool {
    let same = now.iter().zip(new).take_while(|(now, new)| now == new);
    let (start, rest) = now.split_at(same.count());
    let old_rest = old.get(start.len()..).unwrap_or_default();
    // The end of a longer text comes first.
    let end = new.get(old.len().max(start.len())..).unwrap_or_default();
    rest == old_rest || rest == [old_rest, end].concat()
}

fn say_gone(error: io::Error) -> anyhow::Error {
    if error.kind() == io::ErrorKind::NotFound {
        anyhow::anyhow!(IS_GONE)
    } else {
        error.into()
    }
}

fn is_already_there(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<io::Error>()
        .is_some_and(|error| error.kind() == io::ErrorKind::AlreadyExists)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_a_text_is_told_from_that_of_another_program() {
        for (old, new) in [
            ("First.", "Second one."),
            ("A longer text.", "Short."),
            ("", "New."),
        ] {
            let (old, new) = (old.as_bytes(), new.as_bytes());
            let with_end = [old, new.get(old.len()..).unwrap_or_default()].concat();
            for there in [old, &with_end] {
                for length in 0..=new.len().min(old.len()) {
                    let now = [&new[..length], &there[length..]].concat();
                    assert!(is_half_written(&now, old, new), "{now:?}");
                }
            }
            for other in ["Winter.", "First. And more.", "Second one. And more."] {
                assert!(!is_half_written(other.as_bytes(), old, new), "{other}");
            }
        }
    }
}
