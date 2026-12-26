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
        if text == expected {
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

pub struct Saved {
    /// When the text of the page was written, and not what the file has a moment later: that can
    /// already be another one.
    pub mtime: MTime,
    /// Another version that came in the meantime.
    pub kept: Option<Kept>,
}

/// Whatever goes wrong, the file has its old text or the new one afterwards, and the page is to
/// keep what it has.
pub async fn save(
    fs: &dyn Fs,
    executor: &BackgroundExecutor,
    store: &Store,
    note: &Path,
    new: NewText,
) -> Result<Saved> {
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
    let mut saved = saving.run().await?;
    last_saved.set(new.page, &new.text, new.expected_text());
    if let Err(error) = store.questions_saved(fs, note, &new.text).await {
        // They are found again by comparing the texts.
        log::error!("what is asked about {note:?} is noted down for an older text: {error:#}");
    }
    drop(last_saved);
    note_down(fs, store, note, &new.text, &mut saved).await;
    Ok(saved)
}

/// The note is saved, whatever comes of this.
async fn note_down(fs: &dyn Fs, store: &Store, note: &Path, text: &str, saved: &mut Saved) {
    match store.ask_about(fs, note, None, text).await {
        Ok(Some(kept)) => {
            saved.kept.get_or_insert(kept);
        }
        Ok(None) => {}
        Err(error) => log::error!("a version that was asked about is still to be kept: {error:#}"),
    }
    if let Err(error) = store.remember(fs, note, text).await {
        log::error!("the text of {note:?} will not be known after a restart: {error:#}");
    }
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
                paragraphs.retain(|paragraph| !self.questions.have(paragraph));
            }
            unseen
        }
    }

    async fn run(&self) -> Result<Saved> {
        let folder = self.note.parent().context("The note has no folder")?;
        if self.fs.metadata(self.note).await?.is_none() {
            if let Expected::Text(_) = self.new.expected {
                bail!(IS_GONE);
            }
            self.fs.create_dir(folder).await?;
        }
        if let Err(error) = self.store.note_folder(self.fs, folder).await {
            // That is no reason not to save.
            log::error!("nothing will be looked for in {folder:?}: {error:#}");
        }
        let beside = fs::path_beside(self.note, &self.label()?);
        if self.fs.metadata(self.note).await?.is_none() {
            return self.make(&beside).await;
        }
        let written = self
            .fs
            .write_beside(&beside, Some(self.note), self.bytes)
            .await;
        let Some(mtime) = written.map_err(say_gone)? else {
            return self.keep_both().await;
        };
        match self.fs.change_places(&beside, self.note).await {
            Ok(()) => self.look_at_old(&beside, mtime).await,
            Err(error) => {
                if error.kind() == io::ErrorKind::NotFound {
                    remove(self.fs, &beside).await?;
                    return Err(say_gone(error));
                }
                self.move_into_place(&beside, mtime).await
            }
        }
    }

    /// By this a file that is left behind is known: which note it is of, and what the page took to
    /// be in it.
    fn label(&self) -> Result<String> {
        let name = self.note.file_name().unwrap_or_default();
        let expected = self.new.format.write(self.new.expected_text())?;
        Ok(format!(
            "{}-{}",
            hash(name.as_encoded_bytes()),
            hash(&expected)
        ))
    }

    async fn make(&self, beside: &Path) -> Result<Saved> {
        let mtime = self.fs.write_beside(beside, None, self.bytes).await?;
        let mtime = mtime.context("The file could not be made")?;
        match self.fs.move_aside(beside, self.note, None).await {
            Ok(()) => Ok(Saved { mtime, kept: None }),
            Err(error) => {
                // Somebody else made one at this very moment.
                if is_already_there(&error)
                    && self.fs.change_places(beside, self.note).await.is_ok()
                {
                    return self.look_at_old(beside, mtime).await;
                }
                remove(self.fs, beside).await?;
                Err(error)
            }
        }
    }

    /// The two have changed places, and `beside` has what was in the file until then.
    async fn look_at_old(&self, beside: &Path, mtime: MTime) -> Result<Saved> {
        let (old, unseen) = loop {
            let (old, written_at) = self.fs.read_with_mtime(beside).await?;
            let unseen = self.unseen_in(&old);
            // Another program that had it open writes on in it, here where nobody looks for it.
            let age = SystemTime::now().duration_since(written_at.timestamp_for_user());
            let is_being_written = age.is_ok_and(|age| age < AT_REST);
            if matches!(unseen, Unseen::AsExpected) || !is_being_written {
                break (old, unseen);
            }
            self.executor.timer(AT_REST).await;
        };
        let kept = if unseen.is_nothing() {
            None
        } else {
            match self.keep(&old, &unseen).await {
                Ok(kept) => Some(kept),
                Err(error) => {
                    self.put_back(beside).await?;
                    return Err(error);
                }
            }
        };
        remove(self.fs, beside).await?;
        Ok(Saved { mtime, kept })
    }

    async fn keep(&self, old: &[u8], unseen: &Unseen) -> Result<Kept> {
        self.store
            .keep(
                self.fs,
                self.name,
                old,
                unseen.paragraphs(),
                Why::CameWhileSaving,
            )
            .await
    }

    /// The other version could not be kept, so it goes back to its place. The page has the new one.
    async fn put_back(&self, beside: &Path) -> Result<()> {
        self.fs.change_places(beside, self.note).await?;
        // A third version, if it is not the text of the page. It is found at the next start.
        if self.fs.load_bytes(beside).await? == self.bytes {
            remove(self.fs, beside).await?;
        }
        Ok(())
    }

    /// The disk can move files but cannot exchange them. Only move to vacant
    /// names, so a third writer can win the race without losing their text.
    async fn move_into_place(&self, beside: &Path, mtime: MTime) -> Result<Saved> {
        let name = self.note.file_name().unwrap_or_default();
        // The backup must still be found if the process stops between moves.
        self.store
            .note_folder(
                self.fs,
                self.note.parent().context("The note has no folder")?,
            )
            .await?;
        let label = format!("{}-backup", hash(name.as_encoded_bytes()));
        let backup = fs::path_beside(self.note, &label);
        let moved = self.fs.move_aside(self.note, &backup, Some(beside)).await;
        if let Err(error) = moved {
            remove(self.fs, beside).await?;
            // If another file took the name before the old one could
            // return, keep the old one too. Otherwise it is found at start.
            if self.fs.is_file(&backup).await {
                let old = self.fs.load_bytes(&backup).await?;
                self.store
                    .keep(self.fs, self.name, &old, None, Why::CameWhileSaving)
                    .await?;
            }
            if self.fs.is_file(self.note).await {
                return self.keep_both().await;
            }
            return Err(error);
        }
        let old = self.fs.load_bytes(&backup).await?;
        let kept = if old != self.bytes && old != self.new.format.write(self.new.expected_text())? {
            // A deletion or a change of encoding can be the whole edit.
            Some(
                self.store
                    .keep(self.fs, self.name, &old, None, Why::CameWhileSaving)
                    .await?,
            )
        } else {
            None
        };
        remove(self.fs, &backup).await?;
        Ok(Saved { mtime, kept })
    }

    /// A file with two names, for instance, cannot be replaced without
    /// separating them. An in-place write could erase a concurrent edit.
    async fn keep_both(&self) -> Result<Saved> {
        let old = self.fs.load_bytes(self.note).await?;
        if old != self.bytes && old != self.new.format.write(self.new.expected_text())? {
            self.store
                .keep(self.fs, self.name, &old, None, Why::CameWhileSaving)
                .await?;
        }
        self.store
            .keep(self.fs, self.name, self.bytes, None, Why::NotOpened)
            .await?;
        bail!("Your edits are kept separately. Save this note under another name.")
    }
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
