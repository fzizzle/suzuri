//! Has the things that a line needs ready before anybody asks for them. All of the reading and
//! drawing happens beside the window, and what is not ready is not there yet.

use std::{
    cell::Cell,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::Result;
use collections::VecDeque;
use editor::{Editor, EditorEvent};
use fs::{Fs, MTime};
use futures::{FutureExt as _, future::Shared};
use gpui::{
    App, AppContext as _, AsyncWindowContext, BackgroundExecutor, Bounds, Context, Entity, Global,
    Pixels, Priority, SharedString, Size, Subscription, Task, WeakEntity, Window,
};
use markdown_live_preview::{
    FormulaOnPage, FoundPiece, LinkedFile, PieceFormulas, find_linked_file, find_picture_of,
    formulas_on_page,
};
use multi_buffer::{Anchor, MultiBufferOffset, ToOffset as _};
use theme::ActiveTheme as _;
use util::ResultExt as _;

use super::{
    draw::Measures,
    find::{SheetWish, Wishes},
    moving::Moves,
    pages::{BookPage, NotePage, ReadNote, is_hidden, marked, words},
    sheet::{Ink, SheetPicture, SheetPlace, draw_sheet, find_on_sheet},
    typeset::is_partly_covered,
};
use crate::{
    course::Course,
    glide::Glide,
    line::hidden_in_view,
    reader::{CourseReader, path_of, reader_of},
};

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
    /// Where it stands in the note.
    pub(super) range: Range<usize>,
}

pub struct Sheet {
    pub(super) path: Arc<Path>,
    pub picture: SheetPicture,
    pub place: SheetPlace,
    /// The colours that it was drawn for.
    ink: Ink,
}

/// How far a page beside the line was moved by the wheel or the arrows.
#[derive(Clone, Copy, Default)]
pub(super) struct Scrolled {
    /// None until somebody does.
    glide: Option<Glide>,
    /// From where to where it can go, and where it begins, as it was drawn last.
    pub(super) limits: (f32, f32),
    pub(super) start: f32,
}

impl Scrolled {
    pub(super) fn at(&self, now: Instant) -> f32 {
        let at = self.glide.map_or(self.start, |glide| glide.value(now));
        at.clamp(self.limits.0, self.limits.1)
    }

    pub(super) fn is_moving(&self, now: Instant) -> bool {
        self.glide.is_some_and(|glide| !glide.is_over(now))
    }
}

/// What a line was made ready for.
struct Prepared {
    /// Where it begins. None if only the sheet of an exercise is had ready.
    line: Option<usize>,
    page: Size<Pixels>,
    ink: Ink,
    course: Course,
    /// The line as the page had it, if it is a formula.
    drawn: Option<FormulaOnPage>,
    hidden: Vec<Range<usize>>,
}

/// The source that the page draws a formula from instead of the note's own.
pub(super) fn redrawn(drawn: &FormulaOnPage) -> Option<SharedString> {
    let source = || drawn.source.clone();
    (drawn.redrawn.is_some() || is_partly_covered(drawn)).then(source)
}

/// What one line of a note needs from elsewhere, and which of it is shown.
pub struct WithinReach {
    pub(super) editor: WeakEntity<Editor>,
    reader: Entity<CourseReader>,
    /// What was read of the note last.
    read: Option<Arc<ReadNote>>,
    /// Whether the note is still as it was read.
    is_current: bool,
    revision: usize,
    prepared: Option<Prepared>,
    /// Where the line is.
    pub(super) line: Option<Range<Anchor>>,
    /// In [`super::blocks::Blocks::all`].
    block: Option<usize>,
    pub(super) note: Option<Rc<NotePage>>,
    pub(super) question: Option<Rc<Question>>,
    /// Its letter or number, by which it is found on the sheet too.
    pub(super) question_name: Option<String>,
    pub(super) book: Option<Rc<BookPage>>,
    sheet: Option<Rc<Sheet>>,
    /// What was ready when the key went down.
    pub(super) held: Vec<Thing>,
    pub(super) shown: Option<Thing>,
    pub(super) moves: Moves,
    /// Of the book and of the sheet. Drawing finds out how far they can go.
    pub(super) scrolled: Rc<Cell<[Scrolled; 2]>>,
    /// Where the thing that is shown was drawn last in the window.
    pub(super) thing_at: Rc<Cell<Bounds<Pixels>>>,
    formulas: PieceFormulas,
    preparing: Option<Task<()>>,
    /// The sheet that is being drawn. It is finished also when another line is asked for.
    drawing: Option<(SheetKey, Shared<Task<Option<Rc<Sheet>>>>)>,
    _subscriptions: [Subscription; 3],
}

impl WithinReach {
    /// None for what is no note in a folder on this computer.
    pub fn new(editor: &Entity<Editor>, cx: &mut App) -> Option<Entity<Self>> {
        path_of(editor, cx)?;
        let project = editor.read(cx).project()?.clone();
        let reader = reader_of(&project, cx);
        Some(cx.new(|cx| Self {
            formulas: PieceFormulas::new(editor.downgrade()),
            _subscriptions: [
                // What was found for the line as it was may not be true of it now.
                cx.subscribe(editor, |this: &mut Self, _, event, cx| {
                    if matches!(event, EditorEvent::BufferEdited) {
                        this.revision += 1;
                        this.is_current = false;
                        this.clear(cx);
                    }
                }),
                cx.observe(editor, |this, editor, cx| {
                    if this
                        .prepared
                        .as_ref()
                        .is_some_and(|p| p.hidden != hidden_in_view(&editor, cx))
                    {
                        this.revision += 1;
                        this.clear(cx);
                    }
                }),
                // The notes of the course are read a while after the window has opened.
                cx.observe(&reader, |this, reader, cx| {
                    let course = reader.update(cx, |reader, cx| reader.course_now(cx));
                    let is_new = this
                        .prepared
                        .as_ref()
                        .is_some_and(|prepared| !prepared.course.is_same(&course));
                    if is_new && !reader.read(cx).is_reading() {
                        this.revision += 1;
                        this.redraw(cx);
                    }
                }),
            ],
            editor: editor.downgrade(),
            reader,
            read: None,
            is_current: false,
            revision: 0,
            prepared: None,
            line: None,
            block: None,
            note: None,
            question: None,
            question_name: None,
            book: None,
            sheet: None,
            held: Vec::new(),
            shown: None,
            moves: Moves::new(cx.background_executor().now()),
            scrolled: Rc::default(),
            thing_at: Rc::default(),
            preparing: None,
            drawing: None,
        }))
    }

    /// Another number when more is known of the note than before.
    pub fn revision(&self) -> usize {
        self.revision
    }

    /// Gets ready what the line at `offset` of the note needs, and what another line had is gone.
    /// Without a line only the sheet of an exercise is drawn, which takes the longest.
    pub fn prepare(&mut self, offset: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.page_size(cx) else {
            return;
        };
        let place = |editor: Entity<Editor>| {
            let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
            Some(snapshot.anchor_after(MultiBufferOffset(offset?.min(snapshot.len().0))))
        };
        let place = self.editor.upgrade().and_then(place);
        let prepared = Prepared {
            drawn: place.and_then(|place| self.drawn_at(place, cx)),
            line: offset,
            page,
            ink: ink(cx),
            course: self.reader.update(cx, |reader, cx| reader.course_now(cx)),
            hidden: (self.editor.upgrade())
                .map(|editor| hidden_in_view(&editor, cx))
                .unwrap_or_default(),
        };
        let is_same_line = offset.map(|offset| self.block_at(offset))
            == self
                .prepared
                .as_ref()
                .and_then(|before| before.line)
                .map(|offset| self.block_at(offset));
        let is_same = |before: &Prepared| {
            before.page == page
                && before.hidden == prepared.hidden
                && before.ink == prepared.ink
                && before.course.is_same(&prepared.course)
                && before.drawn.as_ref().and_then(redrawn)
                    == prepared.drawn.as_ref().and_then(redrawn)
        };
        if is_same_line && self.prepared.as_ref().is_some_and(is_same) {
            return;
        }
        self.clear(cx);
        self.prepared = Some(prepared);
        self.preparing = Some(cx.spawn_in(window, async move |this, cx| {
            Self::get_ready(this, offset, cx).await.log_err();
        }));
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.preparing = None;
        self.prepared = None;
        self.line = None;
        self.block = None;
        self.note = None;
        self.question = None;
        self.question_name = None;
        self.book = None;
        self.sheet = None;
        self.held.clear();
        self.put_away(cx);
    }

    fn page_size(&self, cx: &App) -> Option<Size<Pixels>> {
        let editor = self.editor.upgrade()?;
        Some(editor.read(cx).drawn_text()?.bounds().size)
    }

    pub(super) fn read(&self) -> Option<&Arc<ReadNote>> {
        self.read.as_ref().filter(|_| self.is_current)
    }

    /// The formula that stands at a place of the note, as the page has it now.
    pub(super) fn drawn_at(&self, place: Anchor, cx: &App) -> Option<FormulaOnPage> {
        let editor = self.editor.upgrade()?;
        let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
        let place = place.to_offset(&snapshot);
        formulas_on_page(&editor, cx).into_iter().find(|formula| {
            formula.range.start.to_offset(&snapshot) <= place
                && place < formula.range.end.to_offset(&snapshot)
        })
    }

    /// What the line was made ready from, if the page draws it from another source than the note's.
    pub(super) fn redrawn(&self) -> Option<SharedString> {
        redrawn(self.prepared.as_ref()?.drawn.as_ref()?)
    }

    fn block_at(&self, offset: usize) -> Option<usize> {
        self.read()?.reach.blocks.at(offset)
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

    /// The key goes down at the line at `offset`. What gets ready later does not come while it is
    /// down.
    pub fn hold(&mut self, offset: usize, cx: &mut Context<Self>) -> &[Thing] {
        let block = self.block_at(offset);
        self.held = if block.is_some() && block == self.block {
            self.ready(cx)
        } else {
            Vec::new()
        };
        if let (Some(question), Some(editor)) = (&self.question, self.editor.upgrade())
            && is_hidden(&hidden_in_view(&editor, cx), &question.range)
        {
            self.held.retain(|thing| *thing != Thing::Question);
        }
        let course = self.reader.update(cx, |reader, cx| reader.course_now(cx));
        let prepared = self.prepared.as_ref();
        if let Some(before) = prepared.map(|prepared| &prepared.course)
            && !before.is_same(&course)
        {
            // A hint may have been opened or closed in the book since.
            let book = self.book.as_ref().map(|book| &book.path);
            let note = |course: &Course| course.note(book?).map(Arc::as_ptr);
            if note(before) != note(&course) {
                self.held.retain(|thing| *thing != Thing::Book);
            }
            self.revision += 1;
            self.redraw(cx);
        }
        &self.held
    }

    /// Shows one of the things that are held instead of the one before, or the note again. Tells how
    /// long that takes.
    pub fn show(&mut self, index: Option<usize>, cx: &mut Context<Self>) -> Duration {
        let thing = index.and_then(|index| self.held.get(index).copied());
        let now = cx.background_executor().now();
        let shares = self.moves.at(now);
        for (page, share) in [(Thing::Book, shares.book), (Thing::Sheet, shares.sheet)] {
            if thing == Some(page) && share == 0. {
                self.set_scrolled(page, Scrolled::default());
            }
        }
        self.shown = thing;
        self.moves.show(thing, cx.reduce_motion(), now);
        self.redraw(cx);
        self.moves.end().saturating_duration_since(now)
    }

    /// Nothing is shown any more, from now on.
    pub fn put_away(&mut self, cx: &mut Context<Self>) {
        self.shown = None;
        self.moves = Moves::new(cx.background_executor().now());
        self.scrolled.take();
        self.redraw(cx);
    }

    pub(super) fn scrolled(&self, page: Thing) -> Scrolled {
        self.scrolled.get()[usize::from(page == Thing::Sheet)]
    }

    pub(super) fn set_scrolled(&self, page: Thing, scrolled: Scrolled) {
        let mut all = self.scrolled.get();
        all[usize::from(page == Thing::Sheet)] = scrolled;
        self.scrolled.set(all);
    }

    /// Moves the page that is shown, if it is longer than the window. The note stays.
    pub fn scroll_by(&mut self, distance: Pixels, lasts: Duration, cx: &mut Context<Self>) {
        let Some(page) = self.shown.filter(|thing| *thing != Thing::Question) else {
            return;
        };
        let now = cx.background_executor().now();
        let mut scrolled = self.scrolled(page);
        let at = scrolled.at(now);
        let goal = scrolled
            .glide
            .filter(|_| !lasts.is_zero())
            .map_or(at, |glide| glide.goal());
        let goal = (goal + f32::from(distance)).clamp(scrolled.limits.0, scrolled.limits.1);
        let mut glide = Glide::at(at, now);
        glide.go(
            goal,
            now,
            if cx.reduce_motion() {
                Duration::ZERO
            } else {
                lasts
            },
        );
        scrolled.glide = Some(glide);
        self.set_scrolled(page, scrolled);
        self.redraw(cx);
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
        offset: Option<usize>,
        cx: &mut AsyncWindowContext,
    ) -> Result<()> {
        let Some(from) = this.update(cx, |this, cx| this.beginning(cx))? else {
            return Ok(());
        };
        let executor = cx.background_executor().clone();
        let Some(read) = beside(&executor, read_note(from.clone())).await else {
            return Ok(());
        };
        let is_same = this.update(cx, |this, cx| {
            let editor = this.editor.upgrade()?;
            let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
            if snapshot.text() != *read.text {
                // Written on in the meantime, it is not the same note any more.
                return None;
            }
            let before = this.read.replace(read.clone());
            if !this.is_current || !before.is_some_and(|before| Arc::ptr_eq(&before, &read)) {
                // Now its lines can be told.
                this.is_current = true;
                this.revision += 1;
                this.redraw(cx);
            }
            Some(())
        })?;
        if is_same.is_none() {
            return Ok(());
        }
        let line = offset.and_then(|offset| read.reach.blocks.at(offset));
        let mut wish = None;
        if let Some(line) = line {
            wish = Self::get_line(&this, line, read.clone(), &from, &executor, cx).await?;
        }
        let is_of_line = wish.is_some();
        let wish = match wish {
            Some(wish) => wish,
            None => {
                let work = async move { read.reach.first_sheet() };
                let Some(wish) = beside(&executor, work).await else {
                    return Ok(());
                };
                wish
            }
        };
        let sheet = Self::get_sheet(&this, wish, from.path, from.fs, cx).await?;
        if is_of_line && let Some(sheet) = sheet {
            this.update(cx, |this, cx| {
                this.sheet = Some(sheet);
                this.redraw(cx);
            })?;
        }
        Ok(())
    }

    /// All but the sheet that a line needs, which it gives back.
    async fn get_line(
        this: &WeakEntity<Self>,
        line: usize,
        read: Arc<ReadNote>,
        from: &Beginning,
        executor: &BackgroundExecutor,
        cx: &mut AsyncWindowContext,
    ) -> Result<Option<SheetWish>> {
        let work = read_line(read.clone(), line, from.clone());
        let Some(found) = beside(executor, work).await else {
            return Ok(None);
        };
        let Found {
            range,
            note,
            question,
            question_name,
            wishes,
        } = found;
        let is_there = this.update(cx, |this, cx| {
            let editor = this.editor.upgrade()?;
            let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
            let at = |offset: usize| MultiBufferOffset(offset);
            this.line =
                Some(snapshot.anchor_after(at(range.start))..snapshot.anchor_before(at(range.end)));
            this.block = Some(line);
            this.note = Some(Rc::new(note));
            this.question = question.map(Rc::new);
            this.question_name = question_name;
            this.typeset(cx);
            Some(())
        })?;
        if is_there.is_some() && wishes.book.is_some() {
            let work = read_book(from.clone(), read, line);
            if let Some(mut book) = beside(executor, work).await {
                Self::find_drawing(&this, &mut book, cx).await?;
                this.update(cx, |this, cx| {
                    this.book = Some(Rc::new(book));
                    this.typeset(cx);
                })?;
            }
        }
        Ok(wishes.sheet)
    }

    /// The file of the picture that the book keeps its formula as.
    async fn find_drawing(
        this: &WeakEntity<Self>,
        book: &mut BookPage,
        cx: &mut AsyncWindowContext,
    ) -> Result<()> {
        let Some(picture) = &book.picture else {
            return Ok(());
        };
        let found = this.update(cx, |this, cx| {
            let editor = this.editor.upgrade()?;
            Some(find_picture_of(&editor, &book.path, picture, cx))
        })?;
        if let Some(found) = found {
            book.drawing = found.await;
        }
        Ok(())
    }

    fn beginning(&self, cx: &App) -> Option<Beginning> {
        let editor = self.editor.upgrade()?;
        let path = path_of(&editor, cx)?;
        let project = editor.read(cx).project()?.read(cx);
        let prepared = self.prepared.as_ref()?;
        Some(Beginning {
            fs: project.fs().clone(),
            text: editor.read(cx).buffer().read(cx).snapshot(cx).text().into(),
            course: prepared.course.clone(),
            read: self.read.clone(),
            drawn: prepared.drawn.clone(),
            hidden: prepared.hidden.clone(),
            path,
        })
    }

    async fn get_sheet(
        this: &WeakEntity<Self>,
        wish: SheetWish,
        here: Arc<Path>,
        fs: Arc<dyn Fs>,
        cx: &mut AsyncWindowContext,
    ) -> Result<Option<Rc<Sheet>>> {
        let link = LinkedFile::File(wish.file.clone());
        // It has no window of its own, since it draws nothing itself.
        let scale = cx.update(|window, _| window.scale_factor())?;
        let Some((path, width, ink)) = this.update(cx, |this, cx| {
            let editor = this.editor.upgrade()?;
            let page = editor.read(cx).drawn_text()?.bounds().size;
            let width = Measures::new(page).page_width;
            let width = (f32::from(width) * scale).round();
            Some((find_linked_file(&editor, link, cx), width, ink(cx)))
        })?
        else {
            return Ok(None);
        };
        // Nearly always it is in the folder of the note.
        let near = here.parent().map(|folder| folder.join(&wish.file));
        let path = match near {
            Some(near) if fs.is_file(&near).await => Some(near),
            _ => path.await,
        };
        let Some(path) = path else {
            return Ok(None);
        };
        let metadata = fs.metadata(&path).await?;
        let Some(metadata) = metadata.filter(|file| !file.is_dir && file.len <= LARGEST_SHEET)
        else {
            return Ok(None);
        };
        let key = SheetKey {
            path: path.as_path().into(),
            changed: metadata.mtime,
            wish: wish.clone(),
            width: width as u32,
            ink,
        };
        if let Some(known) = cx.update(|_, cx| cx.default_global::<Pictures>().get(&key))? {
            return Ok(known);
        }
        let drawing = cx.update(|window, cx| {
            this.update(cx, |this, cx| {
                if let Some((_, drawing)) = this
                    .drawing
                    .as_ref()
                    .filter(|(other, drawing)| *other == key && drawing.peek().is_none())
                {
                    return drawing.clone();
                }
                #[cfg(test)]
                {
                    cx.default_global::<Pictures>().read += 1;
                }
                let work = Self::draw(key.clone(), path, fs);
                let of = key.clone();
                let drawing = cx.spawn_in(window, async move |_, cx| {
                    let sheet = beside(cx.background_executor(), work).await;
                    let sheet = sheet.log_err().flatten().map(Rc::new);
                    cx.update(|window, cx| match sheet.clone() {
                        Some(sheet) => Pictures::keep(key, sheet, window, cx),
                        None => cx.default_global::<Pictures>().miss(key),
                    })
                    .log_err();
                    sheet
                });
                let drawing = drawing.shared();
                this.drawing = Some((of, drawing.clone()));
                drawing
            })
        })??;
        Ok(drawing.await)
    }

    async fn draw(key: SheetKey, path: PathBuf, fs: Arc<dyn Fs>) -> Result<Option<Sheet>> {
        let pdf = fs.load_bytes(&path).await?;
        let Some(place) = find_on_sheet(&pdf, &key.wish)? else {
            return Ok(None);
        };
        Ok(Some(Sheet {
            picture: draw_sheet(&pdf, &place, key.width as f32, key.ink)?,
            path: key.path,
            place,
            ink: key.ink,
        }))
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
    course: Course,
    read: Option<Arc<ReadNote>>,
    drawn: Option<FormulaOnPage>,
    hidden: Vec<Range<usize>>,
}

struct Found {
    range: Range<usize>,
    note: NotePage,
    question: Option<Question>,
    question_name: Option<String>,
    wishes: Wishes,
}

async fn second_file(fs: &Arc<dyn Fs>, note: &Path) -> Option<String> {
    let path = suzuri_note_text::study_list_beside(note);
    // Most notes have none.
    if !fs.is_file(&path).await {
        return None;
    }
    fs.load(&path).await.log_err()
}

async fn read_note(from: Beginning) -> Option<Arc<ReadNote>> {
    let second_file = second_file(&from.fs, &from.path).await;
    let read = from
        .read
        .filter(|read| read.text == from.text && read.second_file == second_file);
    if read.is_some() {
        return read;
    }
    let name = from.path.file_stem()?.to_string_lossy().into_owned();
    Some(Arc::new(ReadNote::new(&name, from.text, second_file)))
}

async fn read_line(read: Arc<ReadNote>, line: usize, from: Beginning) -> Option<Found> {
    let blocks = &read.reach.blocks;
    let wishes = read.reach.wishes(line);
    if wishes == Wishes::default() {
        return None;
    }
    let question = wishes.question.as_ref();
    let (drawn, hidden) = (from.drawn.as_ref(), &from.hidden);
    Some(Found {
        range: blocks.all.get(line)?.range.clone(),
        note: NotePage::new(&read.text, blocks, &read.study, line, drawn, hidden)?,
        question_name: read.reach.question_name(line),
        question: question.and_then(|question| {
            Some(Question {
                text: super::pages::text(&question.text),
                piece: words(&question.text),
                range: blocks.all.get(question.block)?.range.clone(),
            })
        }),
        wishes,
    })
}

async fn read_book(from: Beginning, read: Arc<ReadNote>, line: usize) -> Option<BookPage> {
    let wish = read.reach.wishes(line).book?;
    let place = read.reach.in_book(&wish, &from.path, &from.course)?;
    let file = second_file(&from.fs, &place.note.path).await;
    let study = suzuri_study::read(&place.note.text, file.as_deref().unwrap_or("{}"));
    let block = read.reach.blocks.all.get(line)?;
    let own = marked(&read.study, block, from.drawn.as_ref());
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

impl SheetKey {
    /// Whether what is on the sheet is the same, in whatever size and colours it is drawn.
    fn is_same_place(&self, other: &Self) -> bool {
        self.path == other.path && self.changed == other.changed && self.wish == other.wish
    }
}

#[derive(Default)]
struct Pictures {
    /// The pictures of sheets that were drawn, the last one that was used at the end.
    drawn: VecDeque<(SheetKey, Rc<Sheet>)>,
    /// What is not on its sheet, or on a sheet that cannot be read. To find that out again, all of
    /// the PDF would be read for every line at which the page rests.
    missing: Vec<SheetKey>,
    /// How often a PDF was read.
    #[cfg(test)]
    read: usize,
}

impl Global for Pictures {}

impl Pictures {
    /// None if it was not looked for yet, and none in it if it is not there.
    fn get(&mut self, key: &SheetKey) -> Option<Option<Rc<Sheet>>> {
        if self
            .missing
            .iter()
            .any(|missing| missing.is_same_place(key))
        {
            return Some(None);
        }
        let index = self.drawn.iter().position(|(kept, _)| kept == key)?;
        let kept = self.drawn.remove(index)?;
        let sheet = kept.1.clone();
        self.drawn.push_back(kept);
        Some(Some(sheet))
    }

    fn miss(&mut self, key: SheetKey) {
        // What the file was like before it changed is of no use any more.
        self.missing.retain(|missing| {
            (missing.path != key.path || missing.changed == key.changed)
                && !missing.is_same_place(&key)
        });
        self.missing.push(key);
    }

    /// The oldest ones go when there is no room, but never the one that is needed now.
    fn keep(key: SheetKey, sheet: Rc<Sheet>, window: &mut Window, cx: &mut App) {
        let pictures = &mut cx.default_global::<Self>().drawn;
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
            for piece in &sheet.picture.pieces {
                cx.drop_image(piece.image.clone(), Some(window));
            }
        }
    }
}

#[cfg(test)]
#[path = "within_tests.rs"]
mod tests;
