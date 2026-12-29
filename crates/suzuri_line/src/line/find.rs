//! What is asked, the wishes and the rows it finds. Keys choose among them in `keys.rs`.

use super::*;

impl TheLine {
    // --- What is asked ---

    pub(super) fn text(&self, cx: &App) -> String {
        let text = self.input.read(cx).text(cx);
        match text.char_indices().nth(MOST_LETTERS) {
            Some((end, _)) => text[..end].to_string(),
            None => text,
        }
    }

    pub(super) fn typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.phase, Phase::Open) {
            return;
        }
        self.is_confirmed = None;
        self.going = None;
        self.waiting = None;
        self.help_notice = None;
        self.new_note_chosen = false;
        // The offer was chosen for the word as it was then.
        if self.is_new_note(self.chosen) {
            self.chosen = 0;
        }
        self.list = None;
        self.read_wish(window, cx);
        self.ask(window, cx);
        self.tick_soon(window, cx);
        cx.notify();
    }

    fn read_wish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.text(cx);
        if help::asked(&typed).is_some() {
            self.take_back(window, cx);
            self.wish = None;
            // The row that the shorter word began at was not chosen by hand.
            self.chosen = 0;
            self.first = 0;
            return;
        }
        let course = self.searchable_course(cx);
        let files = self.reader.read(cx).files().clone();
        let unsaved = self.unsaved_names(cx);
        let note = self.page.as_ref().map(|page| page.note.clone());
        let read = wishes::read(
            &typed,
            note.is_some(),
            |start| {
                course.has_word_beginning(start)
                    || files.has_word_beginning(start)
                    || unsaved.iter().any(|(_, name)| {
                        let mut words = words_of(name).into_iter();
                        words.any(|(_, word)| word.starts_with(start))
                    })
            },
            |deed| wishes::is_possible(deed, note.as_ref(), window, cx),
        );
        let Some(read) = read else {
            self.take_back(window, cx);
            self.wish = help::exact_wish(&typed, cx).map(|wish| ShownWish {
                wish,
                rest: String::new(),
                nothing: help::why_not_wish(wish, note.as_ref(), window, cx),
            });
            return;
        };
        if let Deed::List(list) = read.wish.deed
            && read.rest.is_empty()
        {
            self.take_back(window, cx);
            self.wish = None;
            self.list = Some(list);
            self.chosen = 0;
            self.first = 0;
            return;
        }
        if let Some(shown) = &mut self.wish
            && std::ptr::eq(shown.wish, read.wish)
        {
            shown.rest = read.rest;
            return;
        }
        self.take_back(window, cx);
        self.wish = Some(ShownWish {
            wish: read.wish,
            rest: read.rest,
            nothing: wishes::hindrance(read.wish.deed, window, cx),
        });
        if wishes::is_quick(read.wish.deed) {
            self.grant(window, cx);
        }
    }

    pub(super) fn grant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = &mut self.wish else {
            return;
        };
        let deed = shown.wish.deed;
        let note = self.page.as_ref().map(|page| &page.note);
        let below = self.page.as_ref().map(|page| page.cover_from);
        match wishes::grant(deed, note, below, window, cx) {
            Outcome::Granted(granted) => self.granted = Some((deed, granted)),
            Outcome::Nothing(why) => shown.nothing = Some(why),
        }
    }

    pub(super) fn take_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, granted)) = self.granted.take() {
            granted.take_back(window, cx);
        }
    }

    /// Looks for an answer beside the window. What is shown stays until there is one.
    pub(super) fn ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.phase, Phase::Open) {
            return;
        }
        let typed = self.text(cx);
        if let Some(rest) = help::asked(&typed) {
            let note = self.page.as_ref().map(|page| page.note.clone());
            let items = help::items(rest, note.as_ref(), window, cx);
            if !items.is_empty() {
                self.take_back(window, cx);
                self.wish = None;
                self.asking = None;
                self.is_asking = false;
                self.waiting = None;
                self.said = None;
                self.help_missing = None;
                let mut rows = if help::is_question(&typed) {
                    Vec::new()
                } else {
                    self.files_called(&typed, cx)
                };
                rows.extend(items.into_iter().map(help_row));
                self.set_rows(rows, cx);
                return;
            }
            if help::is_question(&typed) {
                self.take_back(window, cx);
                self.wish = None;
                self.asking = None;
                self.is_asking = false;
                self.waiting = None;
                self.said = None;
                self.help_notice = None;
                self.help_missing = Some(rest.to_string());
                self.set_rows(Vec::new(), cx);
                return;
            }
        }
        self.help_missing = None;
        self.help_notice = None;
        if let Some(list) = self.list {
            self.asking = None;
            self.is_asking = false;
            self.waiting = None;
            self.said = None;
            self.asked = Arc::default();
            match list {
                List::Recent => self.show_last_places(cx),
                List::Contents => self.show_contents(cx),
            }
            return;
        }
        if typed.trim().is_empty() {
            self.asking = None;
            self.is_asking = false;
            self.show_last_places(cx);
            return;
        }
        let mut known = self.reader.read(cx).known();
        known.course = self.searchable_course(cx);
        let here = self
            .here
            .clone()
            .or_else(|| self.page.as_ref().and_then(|page| path_of(&page.note, cx)));
        let unsaved = self.unsaved_notes(&typed, cx);
        self.is_asking = true;
        self.asking = Some(cx.spawn_in(window, async move |this, cx| {
            let reply = cx
                .background_spawn(async move {
                    let mut reply = Reply::find(&typed, here.as_deref(), &known);
                    let mut rows = reply.rows();
                    if !unsaved.is_empty() {
                        if reply.answer.said.is_some() {
                            rows.clear();
                        }
                        reply.answer.said = None;
                        reply.answer.is_open = false;
                        rows.retain(|row| row.key != RowKey::NewNote);
                        // A note that has just this name is meant before one that begins so.
                        let named = rows.iter().take_while(|row| is_called(row, &typed));
                        let named = named.count();
                        rows.splice(named..named, unsaved);
                    }
                    (reply, rows)
                })
                .await;
            let is_open = reply.0.is_open();
            let shown = this.update_in(cx, |this, window, cx| {
                this.is_asking = false;
                if is_open && this.is_confirmed.is_none() {
                    this.show_names(&reply.0, cx);
                    this.waiting = Some(reply);
                } else {
                    this.show(reply, window, cx);
                }
            });
            if shown.is_err() || !is_open {
                return;
            }
            cx.background_executor().timer(PATIENCE).await;
            this.update_in(cx, |this, window, cx| {
                if let Some(reply) = this.waiting.take() {
                    this.show(reply, window, cx);
                }
            })
            .ok();
        }));
    }

    fn unsaved_notes(&self, typed: &str, cx: &App) -> Vec<Row> {
        let query = words_of(typed);
        if query.is_empty() {
            return Vec::new();
        }
        self.unsaved_names(cx)
            .into_iter()
            .filter(|(_, name)| {
                let words = words_of(name);
                query
                    .iter()
                    .all(|(_, part)| words.iter().any(|(_, word)| word.starts_with(part)))
            })
            .map(|(note, name)| crate::row::unsaved_row(note, &name))
            .collect()
    }

    /// The open notes that are not saved yet, each once and by its first words. Of two views the
    /// one in this column is meant.
    fn unsaved_names(&self, cx: &App) -> Vec<(EntityId, String)> {
        let Some(workspace) = self.workspace.upgrade() else {
            return Vec::new();
        };
        let workspace = workspace.read(cx);
        let mut seen = HashSet::default();
        let pane = workspace.active_pane().read(cx);
        pane.items_of_type::<Editor>()
            .chain(workspace.items_of_type::<Editor>(cx))
            .filter_map(|editor| {
                let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
                if text_is_covered(&buffer, cx) || !seen.insert(buffer.entity_id()) {
                    return None;
                }
                let buffer = buffer.read(cx);
                if buffer.file().is_some() || buffer.language()?.name() != "Markdown" {
                    return None;
                }
                let first = buffer
                    .chars_at(0)
                    .skip_while(|letter| letter.is_whitespace())
                    .take_while(|letter| *letter != '\n')
                    .take(500)
                    .collect::<String>();
                let name = suzuri_notes::name_from_line(&first)?;
                Some((editor.entity_id(), name))
            })
            .collect()
    }

    /// What has the name is there, whatever else is typed.
    fn show_names(&mut self, reply: &Reply, cx: &mut Context<Self>) {
        if !reply.names.is_empty() {
            self.said = None;
            self.set_rows(reply.name_rows().collect(), cx);
        }
    }

    pub(super) fn show(
        &mut self,
        (reply, rows): (Reply, Vec<Row>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if rows.is_empty() && reply.is_nothing() {
            return;
        }
        self.said = reply.answer.said;
        self.asked = reply.answer.asked;
        self.set_rows(rows, cx);
        if let Some(opens) = self.is_confirmed.take()
            && self.said.is_none()
        {
            self.enter(0, opens, window, cx);
        }
    }

    fn set_rows(&mut self, mut rows: Vec<Row>, cx: &mut Context<Self>) {
        by_name_alone(&mut rows, &self.reader.read(cx).covered(cx));
        let chosen = self.rows.get(self.chosen).map(|row| &row.key);
        // A row that was chosen by hand stays so when the same is found again.
        let chosen = chosen
            .filter(|_| self.chosen > 0)
            .and_then(|chosen| rows.iter().position(|row| row.key == *chosen));
        // The help begins at the first thing that can be done now, and a list at its own first row.
        let typed = self.text(cx);
        let typed = help::asked(&typed).unwrap_or_default();
        let is_list = self.list.is_some()
            || rows
                .last()
                .is_some_and(|row| matches!(row.target, Target::Help(_)));
        let first_choice = || {
            rows.iter()
                .position(|row| match (&row.target, &row.key) {
                    // A word typed whole is meant, and says itself why it cannot be done.
                    (Target::Help(item), _) => {
                        item.why_not.is_none() || typed.eq_ignore_ascii_case(item.word)
                    }
                    (_, RowKey::File(_)) => !is_list,
                    _ => true,
                })
                .unwrap_or(0)
        };
        self.chosen = chosen.unwrap_or_else(first_choice);
        self.rows = rows;
        self.new_note_waits =
            !self.new_note_chosen && self.is_new_note(self.chosen) && self.should_wait_new_note(cx);
        self.first = self.first.min(self.chosen);
        self.typeset(cx);
        cx.notify();
    }

    pub(super) fn is_new_note(&self, index: usize) -> bool {
        self.rows
            .get(index)
            .is_some_and(|row| row.key == RowKey::NewNote)
    }

    /// Whether one Enter may not make a note of what was typed: something is covered, so that it
    /// may be on the page, or it is a wish or a heading of the open note, or begins one.
    fn should_wait_new_note(&self, cx: &App) -> bool {
        let typed = self.text(cx);
        is_anything_covered(cx)
            || wishes::is_wish_or_prefix(&typed)
            // A note from outside the folder is not among what was read, so ask it itself.
            || self.page.as_ref().is_some_and(|page| {
                let text = page.note.read(cx).buffer().read(cx).snapshot(cx).text();
                begins_heading(&typed, &text)
            })
    }

    /// What of the open note is covered, in this view of it or in another.
    pub(super) fn here_covered(&self, cx: &App) -> Vec<Range<usize>> {
        let note = self.page.iter().map(|page| page.note.read(cx));
        let parts = note.flat_map(|note| covered_in_any_view(note, cx));
        parts.map(|part| part.range).collect()
    }

    /// Of a covered note only the headings that show are in it, and only if that note is open.
    fn searchable_course(&mut self, cx: &mut App) -> Course {
        let mut course = self.reader.update(cx, |reader, cx| reader.course_now(cx));
        let covered = self.here_covered(cx);
        if let Some(page) = self.page.as_ref().filter(|_| !covered.is_empty())
            && let Some(path) = path_of(&page.note, cx)
        {
            let buffer = page.note.read(cx).buffer().read(cx).snapshot(cx);
            let edits = buffer.edit_count();
            let known = self
                .in_part
                .as_ref()
                .filter(|(read_at, read_for, _)| *read_at == edits && *read_for == covered);
            let note = match known {
                Some((_, _, note)) => note.clone(),
                None => {
                    let all = self.reader.read(cx).known().course;
                    let folder = all
                        .note(&path)
                        .map(|note| note.folder.clone())
                        .unwrap_or_default();
                    let text = buffer.text();
                    let note = Arc::new(Note::uncovered_headings(path, folder, &text, &covered));
                    self.in_part = Some((edits, covered, note.clone()));
                    note
                }
            };
            course.put(note);
        }
        course
    }

    pub(super) fn typeset(&mut self, cx: &mut Context<Self>) {
        let pieces = self
            .rows
            .iter()
            .skip(self.first)
            .take(TYPESET_AHEAD)
            .map(|row| &row.piece);
        self.formulas.show(pieces, cx);
    }

    fn show_contents(&mut self, cx: &mut Context<Self>) {
        let Some(page) = &self.page else {
            return;
        };
        let text = page.note.read(cx).buffer().read(cx).snapshot(cx).text();
        let covered = self.here_covered(cx);
        let mut rows = self.files_called(&self.text(cx), cx);
        let headings = crate::note::headings(&text);
        rows.extend(headings.into_iter().filter_map(|heading| {
            let range = heading.range;
            if covered
                .iter()
                .any(|kept| kept.start < range.end && range.start < kept.end)
            {
                return None;
            }
            Some(crate::row::heading_row(
                range.start,
                text.get(heading.title)?,
                text.get(range)?,
            ))
        }));
        self.set_rows(rows, cx);
    }

    /// The notes that are called as a list of the line is. They stand over it, one Up away.
    fn files_called(&self, typed: &str, cx: &App) -> Vec<Row> {
        let known = self.reader.read(cx).known();
        let named = Named::new(typed);
        let found = known.files.find(&named, |_| false, &known.recent);
        found
            .iter()
            .filter(|found| found.is_note && Some(&found.path) != self.here.as_ref())
            .map(|found| crate::row::file_row(found, &named))
            .filter(|row| is_called(row, typed))
            .collect()
    }

    /// With nothing asked, the way back is there.
    pub(super) fn show_last_places(&mut self, cx: &mut Context<Self>) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let reader = self.reader.read(cx);
        let covered = reader.covered(cx);
        let files = reader.files();
        let recent = self.list == Some(List::Recent);
        let mut rows = Vec::new();
        if recent {
            rows = self.files_called(&self.text(cx), cx);
        }
        let visited = reader
            .visited()
            .iter()
            .filter(|visited| Some(&visited.path) != self.here.as_ref())
            .filter(|visited| !covered.contains(&visited.path))
            .filter_map(|visited| {
                let file = files.get(&visited.path)?;
                (!recent || file.is_note).then(|| visited_row(visited, &file.name, now))
            })
            .take(if recent { usize::MAX } else { LAST_PLACES });
        rows.extend(visited);
        self.said = None;
        self.set_rows(rows, cx);
    }

    /// Takes away all that is shown, and asks again.
    pub(super) fn ask_anew(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.waiting = None;
        self.said = None;
        self.row_glides.clear();
        self.set_rows(Vec::new(), cx);
        self.ask(window, cx);
    }
}

/// Whether the row is a file that has this name, and not one that begins so.
fn is_called(row: &Row, typed: &str) -> bool {
    let words = |text: &str| words_of(text).into_iter().map(|(_, word)| word);
    let Target::File { path, .. } = &row.target else {
        return false;
    };
    path.file_stem()
        .and_then(|name| name.to_str())
        .is_some_and(|name| words(name).eq(words(typed)))
}

/// Whether `typed` is how a heading of `text` begins, or all of it.
fn begins_heading(typed: &str, text: &str) -> bool {
    let typed_words = words_of(typed);
    let Some(((_, last), before)) = typed_words.split_last() else {
        return false;
    };
    let is_whole = typed.ends_with(char::is_whitespace);
    text.lines()
        .filter(|line| line.starts_with('#'))
        .any(|line| {
            let title = words_of(line);
            title.len() > before.len()
                && title
                    .iter()
                    .zip(before)
                    .all(|((_, one), (_, other))| one == other)
                && title.get(before.len()).is_some_and(|(_, word)| {
                    word == last || !is_whole && word.starts_with(last.as_str())
                })
        })
}

/// A note that is kept off may be opened by its name, and no more: not at a line of it, and not
/// its study file, which quotes it.
fn by_name_alone(rows: &mut Vec<Row>, kept_off: &HashSet<Arc<Path>>) {
    rows.retain(|row| {
        let Target::File { path, .. } = &row.target else {
            return true;
        };
        let mut kept = kept_off.iter();
        !kept.any(|note| suzuri_note_text::study_list_beside(note) == **path)
    });
    for row in rows {
        if let Target::File { path, place } = &mut row.target
            && kept_off.contains(path)
            && place.take().is_some()
            && let Some(file) = &mut row.file
        {
            file.beside = None;
        }
    }
}
