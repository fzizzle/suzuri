//! Has the things that a line needs ready before anybody asks for them. All of the reading and
//! drawing happens beside the window, and what is not ready is not there yet.

use std::{ops::Range, path::Path, rc::Rc, sync::Arc};

use anyhow::Result;
use collections::VecDeque;
use editor::{Editor, EditorEvent};
use fs::{Fs, MTime};
use gpui::{
    App, AppContext as _, AsyncWindowContext, BackgroundExecutor, Context, Entity, Global,
    Priority, Subscription, Task, WeakEntity, Window,
};
use markdown_live_preview::{FoundPiece, LinkedFile, PieceFormulas, find_linked_file};
use multi_buffer::{Anchor, MultiBufferOffset};
use theme::ActiveTheme as _;
use util::ResultExt as _;

use super::{
    draw::Measures,
    find::{SheetWish, Wishes},
    pages::{BookPage, NotePage, ReadNote, marked, words},
    sheet::{Ink, SheetPicture, SheetPlace, draw_sheet, find_on_sheet},
};
use crate::reader::{CourseReader, path_of, reader_of};

/// The pictures of sheets that are kept, together. A page of one is about 6 MB on a screen with
/// one pixel to a point, and four times that with two.
pub const MOST_PICTURES: usize = 48 * 1024 * 1024;
/// A larger PDF is a book of pictures, and no exercise sheet.
const LARGEST_SHEET: u64 = 64 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Thing {
    Question,
    Book,
    Sheet,
}

/// In the order in which they come.
pub const THINGS: [Thing; 3] = [Thing::Question, Thing::Book, Thing::Sheet];

pub struct Question {
    pub text: markdown_live_preview::FormulaText,
    /// Has the formulas of the text typeset.
    piece: FoundPiece,
}

pub struct Sheet {
    pub picture: SheetPicture,
    pub place: SheetPlace,
    /// The colours that it was drawn for.
    ink: Ink,
}

/// What one line of a note needs from elsewhere, and which of it is shown.
pub struct WithinReach {
    editor: WeakEntity<Editor>,
    reader: Entity<CourseReader>,
    /// What was read of the note last.
    read: Option<Arc<ReadNote>>,
    /// Where the line is.
    pub(super) line: Option<Range<Anchor>>,
    pub(super) note: Option<Rc<NotePage>>,
    pub(super) question: Option<Rc<Question>>,
    pub(super) book: Option<Rc<BookPage>>,
    sheet: Option<Rc<Sheet>>,
    shown: Option<Thing>,
    formulas: PieceFormulas,
    preparing: Option<Task<()>>,
    _edits: Subscription,
}

impl WithinReach {
    /// None for what is no note in a folder on this computer.
    pub fn new(editor: &Entity<Editor>, cx: &mut App) -> Option<Entity<Self>> {
        path_of(editor, cx)?;
        let project = editor.read(cx).project()?.clone();
        let reader = reader_of(&project, cx);
        Some(cx.new(|cx| Self {
            formulas: PieceFormulas::new(editor.downgrade()),
            // What was found for the line as it was may not be true of it now.
            _edits: cx.subscribe(editor, |this: &mut Self, _, event, cx| {
                if matches!(event, EditorEvent::BufferEdited) {
                    this.clear(cx);
                }
            }),
            editor: editor.downgrade(),
            reader,
            read: None,
            line: None,
            note: None,
            question: None,
            book: None,
            sheet: None,
            shown: None,
            preparing: None,
        }))
    }

    /// Gets ready what the line at `offset` of the note needs. What another line had is gone.
    pub fn prepare(&mut self, offset: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.clear(cx);
        self.preparing = Some(cx.spawn_in(window, async move |this, cx| {
            Self::get_ready(this, offset, cx).await.log_err();
        }));
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.preparing = None;
        self.shown = None;
        self.line = None;
        self.note = None;
        self.question = None;
        self.book = None;
        self.sheet = None;
        self.redraw(cx);
    }

    /// What can be shown at once.
    pub fn ready(&self, cx: &App) -> Vec<Thing> {
        let is_typeset = |piece: &FoundPiece| piece.is_typeset(cx);
        let is_note_ready = self
            .note
            .as_ref()
            .is_some_and(|note| note.pieces().all(is_typeset));
        let is_ready = |thing: &Thing| match thing {
            Thing::Question => self
                .question
                .as_ref()
                .is_some_and(|question| is_typeset(&question.piece)),
            Thing::Book => {
                is_note_ready
                    && self
                        .book
                        .as_ref()
                        .is_some_and(|book| book.pieces().all(is_typeset))
            }
            Thing::Sheet => is_note_ready && self.sheet(cx).is_some(),
        };
        THINGS.into_iter().filter(is_ready).collect()
    }

    /// None as well if the colours of the page are others now.
    pub(super) fn sheet(&self, cx: &App) -> Option<Rc<Sheet>> {
        self.sheet.clone().filter(|sheet| sheet.ink == ink(cx))
    }

    pub fn shown(&self) -> Option<Thing> {
        self.shown
    }

    /// Shows one of the things instead of the one before, or the note again. False if it is not
    /// ready, and then nothing changes.
    pub fn show(&mut self, thing: Option<Thing>, cx: &mut Context<Self>) -> bool {
        if thing.is_some_and(|thing| !self.ready(cx).contains(&thing)) {
            return false;
        }
        self.shown = thing;
        self.redraw(cx);
        true
    }

    fn redraw(&self, cx: &mut Context<Self>) {
        self.editor.update(cx, |_, cx| cx.notify()).ok();
        cx.notify();
    }

    fn typeset(&mut self, cx: &mut Context<Self>) {
        let note = self.note.clone();
        let (question, book) = (self.question.clone(), self.book.clone());
        let pieces = note
            .iter()
            .flat_map(|note| note.pieces())
            .chain(question.iter().map(|question| &question.piece))
            .chain(book.iter().flat_map(|book| book.pieces()));
        self.formulas.show(pieces, cx);
        self.redraw(cx);
    }

    async fn get_ready(
        this: WeakEntity<Self>,
        offset: usize,
        cx: &mut AsyncWindowContext,
    ) -> Result<()> {
        let Some(from) = this.update(cx, |this, cx| this.beginning(cx))? else {
            return Ok(());
        };
        let executor = cx.background_executor().clone();
        let work = read_line(from.clone(), offset);
        let Some(found) = beside(&executor, work).await else {
            return Ok(());
        };
        let Found {
            read,
            line,
            note,
            question,
            wishes,
        } = found;
        let is_same = this.update(cx, |this, cx| {
            this.read = Some(read.clone());
            let editor = this.editor.upgrade()?;
            let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
            // Written on in the meantime, it is not the same line any more.
            if snapshot.text() != *read.text {
                return None;
            }
            let at = |offset: usize| MultiBufferOffset(offset);
            this.line =
                Some(snapshot.anchor_after(at(line.start))..snapshot.anchor_before(at(line.end)));
            this.note = Some(Rc::new(note));
            this.question = question.map(Rc::new);
            this.typeset(cx);
            Some(())
        })?;
        if is_same.is_none() {
            return Ok(());
        }

        let index = read.reach.blocks.at(offset);
        let (Some(index), true) = (index, wishes.book.is_some() || wishes.sheet.is_some()) else {
            return Ok(());
        };
        if wishes.book.is_some() {
            let work = read_book(from.clone(), read, index);
            if let Some(book) = beside(&executor, work).await {
                this.update(cx, |this, cx| {
                    this.book = Some(Rc::new(book));
                    this.typeset(cx);
                })?;
            }
        }
        if let Some(wish) = wishes.sheet {
            Self::get_sheet(&this, wish, from.path, from.fs, &executor, cx).await?;
        }
        Ok(())
    }

    fn beginning(&self, cx: &App) -> Option<Beginning> {
        let editor = self.editor.upgrade()?;
        let path = path_of(&editor, cx)?;
        let project = editor.read(cx).project()?.read(cx);
        Some(Beginning {
            fs: project.fs().clone(),
            text: editor.read(cx).buffer().read(cx).snapshot(cx).text().into(),
            course: self.reader.read(cx).course(),
            read: self.read.clone(),
            path,
        })
    }

    async fn get_sheet(
        this: &WeakEntity<Self>,
        wish: SheetWish,
        here: Arc<Path>,
        fs: Arc<dyn Fs>,
        executor: &BackgroundExecutor,
        cx: &mut AsyncWindowContext,
    ) -> Result<()> {
        let link = LinkedFile::File(wish.file.clone());
        let Some((path, width, ink)) = this.update_in(cx, |this, window, cx| {
            let editor = this.editor.upgrade()?;
            let page = editor.read(cx).drawn_text()?.bounds().size;
            let width = Measures::new(page).page_width;
            let width = (f32::from(width) * window.scale_factor()).round();
            Some((find_linked_file(&editor, link, cx), width, ink(cx)))
        })?
        else {
            return Ok(());
        };
        // Nearly always it is in the folder of the note.
        let near = here.parent().map(|folder| folder.join(&wish.file));
        let path = match near {
            Some(near) if fs.is_file(&near).await => Some(near),
            _ => path.await,
        };
        let Some(path) = path else {
            return Ok(());
        };
        let metadata = fs.metadata(&path).await?;
        let Some(metadata) = metadata.filter(|file| !file.is_dir && file.len <= LARGEST_SHEET)
        else {
            return Ok(());
        };
        let key = SheetKey {
            path: path.as_path().into(),
            changed: metadata.mtime,
            wish: wish.clone(),
            width: width as u32,
            ink,
        };
        let kept = cx.update(|_, cx| cx.default_global::<Pictures>().get(&key))?;
        let sheet = match kept {
            Some(sheet) => sheet,
            None => {
                let work = async move {
                    let pdf = fs.load_bytes(&path).await?;
                    let Some(place) = find_on_sheet(&pdf, &wish)? else {
                        return Ok(None);
                    };
                    let picture = draw_sheet(&pdf, &place, width, ink)?;
                    anyhow::Ok(Some(Sheet {
                        picture,
                        place,
                        ink,
                    }))
                };
                let Some(sheet) = beside(executor, work).await? else {
                    return Ok(());
                };
                let sheet = Rc::new(sheet);
                cx.update(|window, cx| Pictures::keep(key, sheet.clone(), window, cx))?;
                sheet
            }
        };
        this.update(cx, |this, cx| {
            this.sheet = Some(sheet);
            this.redraw(cx);
        })
    }
}

/// The reader works on its note meanwhile.
fn beside<T: Send + 'static>(
    executor: &BackgroundExecutor,
    work: impl Future<Output = T> + Send + 'static,
) -> Task<T> {
    executor.spawn_with_priority(Priority::Low, work)
}

fn ink(cx: &App) -> Ink {
    Ink {
        text: cx.theme().colors().text.into(),
        is_dark: !cx.theme().appearance().is_light(),
    }
}

#[derive(Clone)]
struct Beginning {
    fs: Arc<dyn Fs>,
    path: Arc<Path>,
    text: Arc<str>,
    course: crate::course::Course,
    read: Option<Arc<ReadNote>>,
}

struct Found {
    read: Arc<ReadNote>,
    line: Range<usize>,
    note: NotePage,
    question: Option<Question>,
    wishes: Wishes,
}

async fn second_file(fs: &Arc<dyn Fs>, note: &Path) -> Option<String> {
    let path = note.with_extension("study");
    // Most notes have none.
    if !fs.is_file(&path).await {
        return None;
    }
    fs.load(&path).await.log_err()
}

async fn read_line(from: Beginning, offset: usize) -> Option<Found> {
    let second_file = second_file(&from.fs, &from.path).await;
    let read = from
        .read
        .filter(|read| read.text == from.text && read.second_file == second_file);
    let read = match read {
        Some(read) => read,
        None => {
            let name = from.path.file_stem()?.to_string_lossy().into_owned();
            Arc::new(ReadNote::new(&name, from.text, second_file))
        }
    };
    let blocks = &read.reach.blocks;
    let line = blocks.at(offset)?;
    let wishes = read.reach.wishes(line);
    if wishes == Wishes::default() {
        return None;
    }
    Some(Found {
        line: blocks.all.get(line)?.range.clone(),
        note: NotePage::new(&read.text, blocks, &read.study, line)?,
        question: wishes.question.as_ref().map(|question| Question {
            text: super::pages::text(&question.text),
            piece: words(&question.text),
        }),
        wishes,
        read,
    })
}

async fn read_book(from: Beginning, read: Arc<ReadNote>, line: usize) -> Option<BookPage> {
    let wish = read.reach.wishes(line).book?;
    let place = read.reach.in_book(&wish, &from.path, &from.course)?;
    let file = second_file(&from.fs, &place.note.path).await;
    let study = suzuri_study::read(&place.note.text, file.as_deref().unwrap_or("{}"));
    let own = marked(&read.study, read.reach.blocks.all.get(line)?);
    BookPage::new(&place, &study, own.as_ref())
}

#[derive(Clone, Debug, PartialEq)]
struct SheetKey {
    path: Arc<Path>,
    changed: MTime,
    wish: SheetWish,
    width: u32,
    ink: Ink,
}

/// The pictures of sheets that were drawn, the last one that was used at the end.
#[derive(Default)]
struct Pictures(VecDeque<(SheetKey, Rc<Sheet>)>);

impl Global for Pictures {}

impl Pictures {
    fn get(&mut self, key: &SheetKey) -> Option<Rc<Sheet>> {
        let index = self.0.iter().position(|(kept, _)| kept == key)?;
        let kept = self.0.remove(index)?;
        let sheet = kept.1.clone();
        self.0.push_back(kept);
        Some(sheet)
    }

    /// The oldest ones go when there is no room, but never the one that is needed now.
    fn keep(key: SheetKey, sheet: Rc<Sheet>, window: &mut Window, cx: &mut App) {
        let pictures = &mut cx.default_global::<Self>().0;
        pictures.push_back((key, sheet));
        let mut gone = Vec::new();
        let size = |pictures: &VecDeque<(SheetKey, Rc<Sheet>)>| {
            let bytes = pictures.iter().map(|(_, sheet)| sheet.picture.bytes);
            bytes.sum::<usize>()
        };
        while pictures.len() > 1 && size(pictures) > MOST_PICTURES {
            gone.extend(pictures.pop_front());
        }
        for (_, sheet) in gone {
            cx.drop_image(sheet.picture.image.clone(), Some(window));
        }
    }
}

#[cfg(test)]
#[path = "within_tests.rs"]
mod tests;
