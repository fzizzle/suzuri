//! How a chosen row opens its place. `keys.rs` decides what was chosen.

use super::*;

impl TheLine {
    /// Goes to a row whose file is still there. One that was deleted a moment ago can be in the
    /// list, and opening it would make an empty note of its name.
    pub(super) fn go(
        &mut self,
        index: usize,
        opens: Opens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.rows.get(index) else {
            return;
        };
        let path = match &row.target {
            Target::Place { path, .. } | Target::File { path, .. } => path.clone(),
            _ => return self.go_to_row(index, opens, window, cx),
        };
        let key = row.key.clone();
        let fs = self.fs.clone();
        self.going = Some(cx.spawn_in(window, async move |this, cx| {
            let is_there = fs.is_file(&path).await;
            this.update_in(cx, |this, window, cx| {
                // What is still open has its text, and can be gone to.
                if !is_there && !this.is_open(&path, cx) {
                    this.going = None;
                    this.help_notice = Some(if is_note(&path) {
                        "This note is no longer there."
                    } else {
                        "This file is no longer there."
                    });
                    cx.notify();
                } else if this.rows.get(index).is_some_and(|row| row.key == key) {
                    this.go_to_row(index, opens, window, cx);
                }
            })
            .log_err();
        }));
    }

    fn is_open(&self, path: &Path, cx: &App) -> bool {
        self.workspace.upgrade().is_some_and(|workspace| {
            let mut notes = workspace.read(cx).items_of_type::<Editor>(cx);
            notes.any(|note| path_of(&note, cx).as_deref() == Some(path))
        })
    }

    fn go_to_row(
        &mut self,
        index: usize,
        opens: Opens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.rows.get(index) else {
            return;
        };
        if let Target::Help(item) = &row.target {
            let item = item.clone();
            self.do_item(item, window, cx);
            return;
        }
        // A heading, like an unsaved note, belongs to an open buffer. It may have no path.
        let opens =
            if matches!(row.target, Target::Heading { .. }) && !self.here_covered(cx).is_empty() {
                // A fresh view would have no cover.
                Opens::Here
            } else {
                opens
            };
        // The same of a whole note that is covered: it is shown where its cover is.
        let covered = match &row.target {
            Target::Place { path, .. } | Target::File { path, .. }
                if self.reader.read(cx).covered(cx).contains(path) =>
            {
                Some(path.clone())
            }
            _ => None,
        };
        let opens = if covered.is_some() {
            Opens::Here
        } else {
            opens
        };
        if let Some(view) = covered.and_then(|path| self.view_in_other_column(&path, cx)) {
            self.end(window, cx);
            self.workspace
                .update(cx, |workspace, cx| {
                    workspace.activate_item(&view, true, true, window, cx)
                })
                .log_err();
            return;
        }
        let open_note = match &row.target {
            Target::Unsaved(id) => Some((*id, None)),
            Target::Heading { start, source } if opens == Opens::Beside => self
                .page
                .as_ref()
                .map(|page| (page.note.entity_id(), Some((*start, source.clone())))),
            _ => None,
        };
        if let Some((id, heading)) = open_note {
            self.end(window, cx);
            self.workspace
                .update(cx, |workspace, cx| {
                    let note = workspace
                        .items_of_type::<Editor>(cx)
                        .find(|note| note.entity_id() == id);
                    let Some(note) = note else { return };
                    if opens == Opens::Here {
                        workspace.activate_item(&note, true, true, window, cx);
                        return;
                    }
                    let Some(buffer) = note.read(cx).buffer().read(cx).as_singleton() else {
                        return;
                    };
                    let project = workspace.project().clone();
                    let copy = cx.new(|cx| Editor::for_buffer(buffer, Some(project), window, cx));
                    workspace.split_item(
                        workspace::SplitDirection::Right,
                        Box::new(copy.clone()),
                        window,
                        cx,
                    );
                    if let Some((start, source)) = heading {
                        let place = go_to(&copy, &source, start, false, window, cx);
                        copy.update(cx, |note, cx| note.show_heading(place.start, cx));
                    }
                })
                .log_err();
            return;
        }
        if opens == Opens::Beside {
            self.go_beside(row.target.clone(), window, cx);
            return;
        }
        let row_y = self
            .row_glides
            .get(&row.key)
            .map_or(0., |glide| glide.y.goal());
        let place = self.place(window, cx);
        // Without a margin the piece stands under where it comes from.
        let over_piece = place
            .filter(|(page, column)| !row.is_way && !has_margin(*column, *page))
            .map_or(px(0.), |(_, column)| whence_size(column, cx).1);
        let top = match &self.page {
            Some(page) => page.line_bottom(window, cx).unwrap_or_default(),
            None => place.map_or(px(0.), |(page, _)| page.top() + EMPTY_ABOVE),
        };
        let y = top + px(row_y) + over_piece;
        let target = row.target.clone();
        let origin = self
            .workspace
            .upgrade()
            .and_then(|workspace| workspace.read(cx).active_item_as::<Editor>(cx));
        let opened = match &target {
            Target::Heading { start, source } => {
                if let Some(page) = &self.page {
                    self.arrive(page.note.clone(), index, source, *start, y, window, cx);
                }
                return;
            }
            Target::Place { path, .. } | Target::File { path, .. } => {
                let path = path.to_path_buf();
                self.workspace.update(cx, |workspace, cx| {
                    workspace.open_abs_path(path, OpenOptions::default(), window, cx)
                })
            }
            Target::NewNote(name) => {
                let name = name.clone();
                self.workspace.update(cx, |workspace, cx| {
                    new_note(workspace, &name, Opens::Here, window, cx)
                })
            }
            Target::Help(_) | Target::Unsaved(_) => return,
        };
        let Some(opened) = opened.log_err() else {
            return;
        };
        let workspace = self.workspace.clone();
        self.going = Some(cx.spawn_in(window, async move |this, cx| {
            let opened = opened.await;
            let opened = if matches!(target, Target::NewNote(_)) {
                let Some(opened) = opened.log_err() else {
                    // The line stays, and says so itself.
                    this.update(cx, |this, cx| {
                        this.going = None;
                        this.help_notice = Some(crate::alone::NOT_MADE);
                        cx.notify();
                    })
                    .log_err();
                    return;
                };
                Some(opened)
            } else {
                opened.notify_workspace_async_err(workspace, cx)
            };
            this.update_in(cx, |this, window, cx| {
                let Some(item) = opened else {
                    this.leave(window, cx);
                    return;
                };
                item.item_focus_handle(cx).focus(window, cx);
                match (item.downcast::<Editor>(), target) {
                    (Some(note), Target::Place { source, start, .. }) => {
                        return this.arrive(note, index, &source, start, y, window, cx);
                    }
                    (Some(text), Target::File { place, .. }) => {
                        if let Some(place) = place {
                            let same_file = origin.as_ref() == Some(&text);
                            go_to_line(&text, place, same_file, window, cx);
                        }
                    }
                    _ => {}
                }
                this.end(window, cx);
            })
            .log_err();
        }));
    }

    /// The covered view of the note at `path`, unless this column has a view of it.
    fn view_in_other_column(&self, path: &Path, cx: &App) -> Option<Entity<Editor>> {
        let workspace = self.workspace.upgrade()?;
        let workspace = workspace.read(cx);
        let is_of_note = |view: &Entity<Editor>| path_of(view, cx).as_deref() == Some(path);
        let pane = workspace.active_pane().read(cx);
        let is_in_column = pane.items_of_type::<Editor>().any(|view| is_of_note(&view));
        if is_in_column {
            return None;
        }
        let views = workspace.items_of_type::<Editor>(cx);
        let mut views = views.filter(is_of_note);
        views.find(|view| !covered_in_view(view.read(cx), cx).is_empty())
    }

    /// The page closes first, while it is as wide as it was when it opened. What is found has no way
    /// to go there: it comes in on a page of its own.
    fn go_beside(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        if let Target::Help(item) = target {
            self.do_item(item, window, cx);
            return;
        }
        self.end(window, cx);
        let opened = self.workspace.update(cx, |workspace, cx| match &target {
            Target::Place { path, .. } | Target::File { path, .. } => {
                workspace.split_abs_path(path.to_path_buf(), true, window, cx)
            }
            Target::NewNote(name) => new_note(workspace, name, Opens::Beside, window, cx),
            Target::Help(_) | Target::Heading { .. } | Target::Unsaved(_) => unreachable!(),
        });
        let Some(opened) = opened.log_err() else {
            return;
        };
        let (workspace, asked) = (self.workspace.clone(), self.asked.clone());
        // The line is gone by then.
        window
            .spawn(cx, async move |cx| {
                let opened = opened.await.notify_workspace_async_err(workspace, cx);
                let Some(text) = opened.and_then(|item| item.downcast::<Editor>()) else {
                    return;
                };
                cx.update(|window, cx| match target {
                    Target::Place {
                        source,
                        start,
                        under,
                        ..
                    } => {
                        let place = go_to(&text, &source, start, false, window, cx);
                        let heading = under.map(|back| before(&text, place.start, back, cx));
                        shine(&text, place, &asked, window, cx);
                        text.update(cx, |text, cx| match heading {
                            Some(heading) => text.show_heading(heading, cx),
                            None => text.request_autoscroll(Autoscroll::center(), cx),
                        });
                    }
                    Target::File {
                        place: Some(place), ..
                    } => go_to_line(&text, place, false, window, cx),
                    Target::File { place: None, .. }
                    | Target::NewNote(_)
                    | Target::Heading { .. }
                    | Target::Unsaved(_)
                    | Target::Help(_) => {}
                })
                .log_err();
            })
            .detach();
    }

    fn do_item(&mut self, item: help::Item, window: &mut Window, cx: &mut Context<Self>) {
        if let help::Entry::Hint(hint) = item.entry {
            if item.why_not.is_none()
                && hint.action == "asked::AskHere"
                && self.page.as_ref().is_some_and(|page| page.has_choice())
                && let Ok(action) = cx.build_action(hint.action, None)
            {
                self.end(window, cx);
                window.defer(cx, move |window, cx| window.dispatch_action(action, cx));
            } else {
                self.leave(window, cx);
            }
            return;
        }
        if item.why_not.is_some() {
            cx.notify();
            return;
        }
        let help::Entry::Wish(wish) = item.entry else {
            cx.notify();
            return;
        };
        let deed = wish.deed;
        if matches!(deed, Deed::List(_)) {
            self.input
                .update(cx, |input, cx| input.set_text(item.word, window, cx));
        } else if wishes::is_seen(deed) {
            self.wish = Some(ShownWish {
                wish,
                rest: String::new(),
                nothing: None,
            });
            self.grant(window, cx);
            if let Some((deed, granted)) = self.granted.take() {
                self.wish = None;
                granted.keep(deed, self.fs.clone(), cx);
                if let Some(page) = &mut self.page {
                    page.is_laid_out_anew |= matches!(deed, Deed::Letters(_) | Deed::Width(_));
                    if deed == Deed::Cover {
                        page.forget_choice();
                    }
                }
                self.leave(window, cx);
            } else {
                self.help_notice = self.wish.take().and_then(|shown| shown.nothing);
                self.tick_soon(window, cx);
                cx.notify();
            }
        } else if deed == Deed::Uncover {
            if let Some(page) = &self.page {
                page.note.update(cx, |note, cx| {
                    uncover_below(note, window, cx);
                });
            }
            self.leave(window, cx);
        } else {
            self.do_command(deed, window, cx);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn arrive(
        &mut self,
        note: Entity<Editor>,
        index: usize,
        source: &str,
        start: usize,
        y: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let page = self.place(window, cx);
        if let Some(page) = &self.page {
            if page.note == note {
                page.close(cx);
            } else {
                page.put_back(window, cx);
            }
        }
        // Switching notes already put the old note in the history.
        let same_note = self.page.as_ref().is_some_and(|page| page.note == note);
        let place = go_to(&note, source, start, same_note, window, cx);
        let focus = note.focus_handle(cx);
        window.focus(&focus, cx);
        shine(&note, place.clone(), &self.asked, window, cx);

        let now = cx.background_executor().now();
        let lasts = self.motion(ARRIVES, cx);
        // The heading that was asked for is what the page is placed by.
        let (under, is_heading) = match self.rows.get(index).map(|row| &row.target) {
            Some(Target::Place { under, .. }) => (*under, under.is_some()),
            target => (None, matches!(target, Some(Target::Heading { .. }))),
        };
        let stands = under.map_or(place.start, |back| before(&note, place.start, back, cx));
        let goal = page.map_or(y, |(page, column)| {
            if is_heading {
                let top = markdown_live_preview::drawn_line(&note, stands, window, cx)
                    .map_or(y, |line| line.top());
                Editor::heading_y(top, page, column.line_height(cx))
            } else {
                y.min(page.top() + page.size.height * 0.22)
            }
        });
        let mut glide = Glide::at(y.into(), now);
        glide.go(goal.into(), now, lasts);
        let mut veil = Glide::at(1., now);
        veil.go(0., now, lasts);
        // Words that the page does not stand by have no place known to fly to.
        let flies = under.is_none() && index < self.rows.len();
        let row = flies.then(|| self.rows.swap_remove(index));
        let at = OpenPage::track(&note, stands, px(glide.value(now)), cx);
        self.phase = Phase::Arriving {
            at,
            note,
            place,
            row,
            y: glide,
            veil,
        };
        self.tick_soon(window, cx);
        cx.notify();
    }
}

fn go_to_line(
    text: &Entity<Editor>,
    place: TypedPlace,
    record_history: bool,
    window: &mut Window,
    cx: &mut App,
) {
    text.update(cx, |text, cx| {
        let Some(buffer) = text.buffer().read(cx).as_singleton() else {
            return;
        };
        let (line, letter) = (place.line.saturating_sub(1), place.letter.saturating_sub(1));
        let place = buffer.read(cx).point_from_external_input(line, letter);
        if record_history {
            text.go_to_singleton_buffer_point(place, window, cx);
        } else {
            text.go_to_singleton_buffer_point_silently(place, window, cx);
        }
    });
}

/// Lets the words that were asked for shine for a while on the page they were found on.
fn shine(
    note: &Entity<Editor>,
    place: Range<Anchor>,
    asked: &Asked,
    window: &mut Window,
    cx: &mut App,
) {
    let ranges = {
        let snapshot = note.read(cx).buffer().read(cx).snapshot(cx);
        let start = place.start.to_offset(&snapshot);
        let source = snapshot.text_for_range(place).collect::<String>();
        let mut ranges = Vec::new();
        let mut offset = 0;
        for part in parts(&source) {
            let Part::Text(text) = part else {
                continue;
            };
            // The parts are slices of the source, in its order.
            offset += source[offset..].find(text).unwrap_or(0);
            for (range, word) in words_of(text) {
                if asked.lights_word(&word) {
                    let at = |place: usize| MultiBufferOffset(start.0 + offset + place);
                    ranges.push(
                        snapshot.anchor_after(at(range.start))
                            ..snapshot.anchor_before(at(range.end)),
                    );
                }
            }
            offset += text.len();
        }
        ranges
    };
    if ranges.is_empty() {
        return;
    }
    let has_motion = !cx.reduce_motion();
    let light = move |note: &mut Editor, share: f32, cx: &mut Context<Editor>| {
        let colors = cx.theme().colors();
        let color = colors.text.blend(colors.text_accent.opacity(share));
        note.highlight_text(
            HighlightKey::PickerPreview,
            ranges.clone(),
            HighlightStyle::color(color),
            cx,
        );
    };
    note.update(cx, |note, cx| light(note, 1., cx));
    let note = note.downgrade();
    window
        .spawn(cx, async move |cx| {
            cx.background_executor().timer(LIGHT_STAYS).await;
            const STEPS: u32 = 20;
            for step in 1..STEPS {
                if !has_motion {
                    break;
                }
                cx.background_executor().timer(LIGHT_GOES / STEPS).await;
                let share = 1. - step as f32 / STEPS as f32;
                note.update(cx, |note, cx| light(note, share, cx))?;
            }
            note.update(cx, |note, cx| {
                note.clear_highlights(HighlightKey::PickerPreview, cx);
            })
        })
        .detach_and_log_err(cx);
}

/// Makes a note of this name beside the one that is open, as the list of files does.
fn new_note(
    workspace: &mut Workspace,
    name: &str,
    opens: Opens,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Task<anyhow::Result<Box<dyn ItemHandle>>> {
    let project = workspace.project().clone();
    let open = workspace
        .active_item(cx)
        .and_then(|item| item.project_path(cx));
    let folder = open
        .as_ref()
        .and_then(|open| project.read(cx).worktree_for_id(open.worktree_id, cx))
        .or_else(|| project.read(cx).visible_worktrees(cx).next());
    let Some(folder) = folder else {
        return Task::ready(Err(anyhow::anyhow!("no folder is open")));
    };
    let folder = folder.read(cx);
    if folder.is_single_file() {
        // The files of another computer are not written from here.
        if !folder.is_local() {
            return Task::ready(Err(anyhow::anyhow!(crate::alone::NOT_MADE)));
        }
        let is_in_split = matches!(opens, Opens::Beside);
        let note = folder.abs_path();
        return crate::alone::new_note(note, name, is_in_split, workspace, window, cx);
    }
    let typed = match RelPath::from_unix_str(name) {
        Ok(typed) => typed,
        Err(error) => return Task::ready(Err(error)),
    };
    let open = open.filter(|open| open.worktree_id == folder.id());
    let path = suzuri_notes::new_note_path(
        typed,
        open.as_ref().map(|open| &*open.path),
        &folder.snapshot(),
    );
    // Its file is made when it is saved, so that nothing is left of a note without a word.
    let path = ProjectPath {
        worktree_id: folder.id(),
        path,
    };
    match opens {
        Opens::Here => workspace.open_path(path, None, true, window, cx),
        Opens::Beside => workspace.split_path(path, window, cx),
    }
}
