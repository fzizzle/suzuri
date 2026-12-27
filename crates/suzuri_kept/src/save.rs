//! Saving a note, so that at no moment there is half of one on the disk, and nothing is written
//! over that no page has seen.

use crate::{
    join,
    questions::Questions,
    store::{Kept, LastSaved, Store, Why, hash, remove},
};
use anyhow::{Context as _, Result, bail};
use encoding_rs::Encoding;
use fs::{Fs, MTime};
use gpui::BackgroundExecutor;
use std::{
    borrow::Cow,
    io,
    path::{Path, PathBuf},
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

/// What came of saving a note.
#[must_use]
pub struct Saved {
    /// When the text of the page was written, and not what the file has a moment later: that can
    /// already be another one.
    pub mtime: Result<MTime>,
    /// Other versions that came in the meantime. The student is to be told of them, also if the note
    /// was not saved after all.
    pub kept: Vec<Kept>,
}

/// Whatever goes wrong, the page is to keep what it has, and the file has its old text or the new
/// one afterwards. Only a file that had to be written over, and can then be given neither, is left
/// with a part; the old text is then in the store, and found at the next start.
pub async fn save(
    fs: &dyn Fs,
    executor: &BackgroundExecutor,
    store: &Store,
    note: &Path,
    new: NewText,
) -> Saved {
    let mut kept = Vec::new();
    let mtime = write(fs, executor, store, note, new, &mut kept).await;
    Saved { mtime, kept }
}

async fn write(
    fs: &dyn Fs,
    executor: &BackgroundExecutor,
    store: &Store,
    note: &Path,
    new: NewText,
    kept: &mut Vec<Kept>,
) -> Result<MTime> {
    let file = where_it_leads(fs, note).await?;
    let bytes = new.format.write(&new.text)?;
    let written = store.note_written(fs, note, new.expected_text(), &new.text);
    if let Err(error) = written.await {
        log::error!("it will not be known who wrote what in {note:?}: {error:#}");
    }
    let last_saved = store.last_saved(&file).await;
    let mut last_saved = last_saved.lock().await;
    let questions = store.questions(fs, note).await.unwrap_or_else(|error| {
        // Then the other version is kept once more.
        log::error!("{error:#}");
        Questions::default()
    });
    let saving = Saving {
        fs,
        executor,
        store,
        name: note,
        note: &file,
        bytes: &bytes,
        new: &new,
        last_saved: &last_saved,
        questions: &questions,
    };
    let mtime = saving.run(kept).await?;
    last_saved.set(new.page, &new.text, new.expected_text());
    if let Err(error) = store.questions_saved(fs, note, &new.text).await {
        // They are found again by comparing the texts.
        log::error!("what is asked about {note:?} is noted down for an older text: {error:#}");
    }
    // Before anybody else can have `last_saved`: a page that follows the file now says what goes from
    // it by what is noted down here.
    note_down(fs, store, note, &new.text, kept).await;
    Ok(mtime)
}

/// The note is saved, whatever comes of this.
async fn note_down(fs: &dyn Fs, store: &Store, note: &Path, text: &str, kept: &mut Vec<Kept>) {
    match store.ask_about(fs, note, None, text).await {
        Ok(replaced) => kept.extend(replaced),
        Err(error) => log::error!("a version that was asked about is still to be kept: {error:#}"),
    }
    if let Err(error) = store.remember(fs, note, text).await {
        log::error!("the text of {note:?} will not be known after a restart: {error:#}");
    }
}

/// As a page has it that reads the file.
pub(crate) async fn text_in(fs: &dyn Fs, file: &Path) -> Option<String> {
    let bytes = fs.load_bytes(file).await.ok()?;
    let mut text = file_content::decode_text(bytes).ok()?.text;
    LineEnding::normalize(&mut text);
    Some(text)
}

/// A link stays, and the file it leads to is written.
pub(crate) async fn where_it_leads(fs: &dyn Fs, note: &Path) -> Result<PathBuf> {
    let mut path = note.to_path_buf();
    // As many as the system follows.
    for _ in 0..40 {
        if !fs.is_symlink(&path).await.unwrap_or(false) {
            return Ok(path);
        }
        let target = fs.read_link(&path).await?;
        path = path
            .parent()
            .map_or(target.clone(), |parent| parent.join(target));
    }
    bail!("The link leads nowhere")
}

struct Saving<'a> {
    fs: &'a dyn Fs,
    executor: &'a BackgroundExecutor,
    store: &'a Store,
    /// The note as the page has it, which can be a link.
    name: &'a Path,
    note: &'a Path,
    new: &'a NewText,
    bytes: &'a [u8],
    last_saved: &'a LastSaved,
    /// What is asked about need not be on the page.
    questions: &'a Questions,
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

    async fn run(&self, kept: &mut Vec<Kept>) -> Result<MTime> {
        let folder = self.note.parent().context("The note has no folder")?;
        // One look says whether the note is new. One that goes after it is found gone by what
        // writes it, and is not made again.
        let is_new = self.fs.metadata(self.note).await?.is_none();
        if is_new {
            if let Expected::Text(_) = self.new.expected {
                bail!(IS_GONE);
            }
            self.fs.create_dir(folder).await?;
        }
        if let Err(error) = self.store.note_folder(self.fs, folder).await {
            // That is no reason not to save.
            log::error!("nothing will be looked for in {folder:?}: {error:#}");
        }
        let beside = fs::path_beside(self.note, &self.label());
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
        match self.fs.change_places(&beside, self.note).await {
            Ok(()) => self.look_at_old(&beside, mtime, kept).await,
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
        format!("{}-{}", hash(name.as_encoded_bytes()), hash(&expected))
    }

    async fn make(&self, beside: &Path, kept: &mut Vec<Kept>) -> Result<MTime> {
        let mtime = self.fs.write_beside(beside, None, self.bytes).await?;
        let mtime = mtime.context("The file could not be made")?;
        match self.fs.rename(beside, self.note, Default::default()).await {
            Ok(()) => Ok(mtime),
            Err(error) => {
                // Somebody else made one at this very moment.
                if is_already_there(&error)
                    && self.fs.change_places(beside, self.note).await.is_ok()
                {
                    return self.look_at_old(beside, mtime, kept).await;
                }
                remove(self.fs, beside).await?;
                Err(error)
            }
        }
    }

    /// The two have changed places, and `beside` has what was in the file until then.
    async fn look_at_old(
        &self,
        beside: &Path,
        mtime: MTime,
        kept: &mut Vec<Kept>,
    ) -> Result<MTime> {
        let (old, unseen) = loop {
            let (old, written_at) =
                self.fs
                    .read_with_mtime(beside)
                    .await
                    .map_err(|error| fs::HalfWritten {
                        at: Some(mtime),
                        error: error.into(),
                    })?;
            let unseen = self.unseen_in(&old);
            // Another program that had it open writes on in it, here where nobody looks for it.
            let age = SystemTime::now().duration_since(written_at.timestamp_for_user());
            let is_being_written = age.is_ok_and(|age| age < AT_REST);
            if matches!(unseen, Unseen::AsExpected) || !is_being_written {
                break (old, unseen);
            }
            self.executor.timer(AT_REST).await;
        };
        if !unseen.is_nothing()
            && let Err(error) = self.keep(&old, &unseen, kept).await
        {
            self.put_back(beside, mtime).await?;
            return Err(error);
        }
        self.finish_with(beside).await;
        Ok(mtime)
    }

    async fn keep(&self, old: &[u8], unseen: &Unseen, all: &mut Vec<Kept>) -> Result<()> {
        let why = Why::CameWhileSaving;
        let keep = self
            .store
            .keep(self.fs, self.name, old, unseen.paragraphs(), why);
        let kept = keep.await?;
        if !all.contains(&kept) {
            all.push(kept);
        }
        Ok(())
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
    async fn write_over(&self, kept: &mut Vec<Kept>) -> Result<MTime> {
        const TRIES: usize = 5;

        for _ in 0..TRIES {
            let (old, _) = self.fs.read_with_mtime(self.note).await.map_err(say_gone)?;
            let unseen = self.unseen_in(&old);
            if !unseen.is_nothing() {
                self.keep(&old, &unseen, kept).await?;
            }
            let (aside, _writing) = self.store.put_aside(self.fs, self.name, &old).await?;
            let written = self.fs.overwrite_if(self.note, &old, self.bytes).await;
            let error = match written {
                Ok(Some(mtime)) => {
                    self.finish_with(&aside).await;
                    return Ok(mtime);
                }
                // Somebody else has written it since it was read.
                Ok(None) => {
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
