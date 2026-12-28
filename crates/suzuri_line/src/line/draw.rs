//! How the line and its rows are laid out and drawn. `find.rs` fills the rows.

use super::*;

impl TheLine {
    // --- Drawing ---

    pub(super) fn draw(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Drawing> {
        let now = cx.background_executor().now();
        let background = Hsla {
            a: 1.,
            ..cx.theme().colors().editor_background
        };
        if let Phase::Arriving {
            note,
            place,
            row,
            y,
            veil,
            ..
        } = &mut self.phase
        {
            let page = note.read(cx).drawn_text()?.bounds();
            let column = markdown_live_preview::drawn_column(note, window, cx)?;
            let mut veils = vec![(page, background.opacity(veil.value(now)))];
            let mut elements = Vec::new();
            if let Some(row) = row.as_ref().filter(|_| !veil.is_over(now)) {
                let own = markdown_live_preview::drawn_line(note, place.start, window, cx);
                let end = markdown_live_preview::drawn_line(note, place.end, window, cx);
                if let Some(own) = own.filter(|own| (own.top() - px(y.value(now))).abs() > px(1.)) {
                    // A short note does not go as far as that.
                    y.turn_to(own.top().into());
                }
                let mut piece = row.piece.render(column, ink(true, cx), window, cx);
                let available = size(column.width.into(), AvailableSpace::MinContent);
                let measured = piece.layout_as_root(available, window, cx);
                let place = point(column.left, px(y.value(now)));
                // It stands there once, and not a second time on its page under it, where the line of
                // the cursor may show its marks.
                let own = own.zip(end).map(|(own, end)| {
                    Bounds::from_corners(
                        point(page.left(), own.top()),
                        point(page.right(), end.bottom()),
                    )
                });
                let cover = own.into_iter().chain([Bounds::new(place, measured)]);
                veils.extend(cover.map(|bounds| (bounds, background)));
                elements.push((piece, place));
            }
            return Some(Drawing {
                veils,
                room: page,
                elements,
            });
        }

        let (page, column) = self.place(window, cx)?;
        let top = match &self.page {
            Some(open) => open.line_bottom(window, cx)?,
            None => page.top() + EMPTY_ABOVE,
        };
        let is_open = matches!(self.phase, Phase::Open);
        let text_size = column.text_size(cx);
        let shown = self.question.value(now);
        let mut elements = Vec::new();
        let mut height = ABOVE_QUESTION;
        if is_open {
            let question = self.question(column, window, cx);
            let question = div().opacity(shown).child(question);
            elements.push((
                question.into_any_element(),
                point(column.left, top + height),
            ));
        }
        height += (text_size * QUESTION_SIZE * QUESTION_LINE).round();

        let foot_height = ABOVE_FOOT + (text_size * FOOT_SIZE * FOOT_LINE).round();
        if is_open && self.wish.is_none() && !self.rows.is_empty() {
            // The page goes on to its place, and the rows are those that fit then.
            let goal_top = match &self.page {
                Some(_) => top + px(self.y.goal() - self.y.value(now)),
                None => top,
            };
            height += ABOVE_ROWS;
            let room = page.bottom() - goal_top - height - foot_height - BELOW;
            let (rows, rows_height) = self.rows_that_fit(column, page, room, window, cx);
            self.fitting = rows.len();
            self.row_step = rows_height / rows.len().max(1) as f32;
            let lasts = self.motion(ROWS_MOVE, cx);
            let mut glides = HashMap::default();
            for (key, row, y) in rows {
                let y = f32::from(height + y);
                let mut glide = self.row_glides.remove(&key).unwrap_or_else(|| {
                    let mut shown = Glide::at(0., now);
                    shown.go(1., now, lasts);
                    RowGlide {
                        y: Glide::at(y, now),
                        shown,
                    }
                });
                if (glide.y.goal() - y).abs() > 0.5 {
                    glide.y.go(y, now, lasts);
                }
                elements.push((row, point(page.left(), top + px(glide.y.value(now)))));
                glides.insert(key, glide);
            }
            self.row_glides = glides;
            height += rows_height;
        } else if is_open {
            self.row_glides.clear();
        }
        if is_open && let Some(foot) = self.foot(cx) {
            let foot = div()
                .opacity(shown)
                .child(self.draw_foot(foot, column, cx))
                .into_any_element();
            elements.push((foot, point(column.left, top + height + ABOVE_FOOT)));
        }
        // The results already leave room for these words. Keep that room
        // when an answer takes the place of the loading message.
        height += foot_height;
        height += if self.wish.is_some() {
            BELOW_WISH
        } else {
            BELOW
        };

        if is_open {
            let dimmed = if self.wish.is_some() { 0. } else { DIMMED };
            if self.dimmed.goal() != dimmed {
                self.dimmed.go(dimmed, now, self.motion(ROWS_MOVE, cx));
            }
            if (self.height.goal() - f32::from(height)).abs() > 0.5 {
                let is_first = self.height.goal() == 0.;
                let lasts = if is_first { OPENS } else { ROWS_MOVE };
                self.height.go(height.into(), now, self.motion(lasts, cx));
            }
            let rows = self.row_glides.values();
            let mut glides = rows
                .flat_map(|row| [row.y, row.shown])
                .chain([self.height, self.dimmed]);
            if glides.any(|glide| !glide.is_over(now)) || self.applied != self.height.goal() {
                self.tick_soon(window, cx);
            }
        }

        let dim = background.opacity(self.dimmed.value(now));
        let (veils, room) = match &self.page {
            Some(_) => {
                let end = (top + px(self.height.value(now))).min(page.bottom());
                let above = Bounds::from_corners(page.origin, point(page.right(), top));
                let room = Bounds::from_corners(point(page.left(), top), point(page.right(), end));
                let below = Bounds::from_corners(point(page.left(), end), page.bottom_right());
                (vec![(above, dim), (room, background), (below, dim)], room)
            }
            None => (vec![(page, background)], page),
        };
        Some(Drawing {
            veils,
            room,
            elements,
        })
    }

    /// The page, or the place of one, and the column of its text.
    pub(super) fn place(&self, window: &Window, cx: &App) -> Option<(Bounds<Pixels>, TextColumn)> {
        match &self.page {
            Some(page) => Some((page.bounds(cx)?, page.column(window, cx)?)),
            None => {
                let page = self.empty_page(window, cx);
                Some((page, empty_column(page, cx)))
            }
        }
    }

    /// Where a page would be, if there were one.
    fn empty_page(&self, window: &Window, cx: &App) -> Bounds<Pixels> {
        let whole = Bounds::new(Point::default(), window.viewport_size());
        let pane = self.workspace.upgrade().and_then(|workspace| {
            let workspace = workspace.read(cx);
            workspace.bounding_box_for_pane(workspace.active_pane())
        });
        pane.unwrap_or(whole)
    }

    fn question(&self, column: TextColumn, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let font_size = column.text_size(cx) * QUESTION_SIZE;
        let rest = self
            .wish
            .as_ref()
            .filter(|wish| !wish.rest.is_empty())
            .map(|wish| {
                let typed = SharedString::from(self.text(cx));
                let width = width_of(&typed, column.font(cx), font_size, window);
                div()
                    .absolute()
                    .top_0()
                    // The cursor stands between them.
                    .left(width + px(3.))
                    .font(column.font(cx))
                    .text_size(font_size)
                    .text_color(cx.theme().colors().text_placeholder)
                    .child(wish.rest.clone())
            });
        div()
            .debug_selector(|| QUESTION.into())
            // The same key closes an empty line. Once there are words, keep them until Escape.
            .key_context(if self.input.read(cx).is_empty(cx) {
                "TheLine"
            } else {
                "TheLine StudyDraft"
            })
            .relative()
            .occlude()
            .w(column.width)
            .h((font_size * QUESTION_LINE).round())
            .line_height((font_size * QUESTION_LINE).round())
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::confirm_beside))
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(Self::move_up))
            .on_action(cx.listener(Self::move_down))
            .on_action(
                cx.listener(|this, _: &MovePageDown, window, cx| this.move_page(true, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &MovePageUp, window, cx| this.move_page(false, window, cx)),
            )
            .on_action(cx.listener(Self::menu_next))
            .on_action(cx.listener(Self::menu_previous))
            .children(rest)
            .child(self.input.clone())
            .into_any_element()
    }

    /// The rows from the first one on that fit whole, each with its place under the first, and
    /// how high all of them are. The chosen one is always among them.
    fn rows_that_fit(
        &mut self,
        column: TextColumn,
        page: Bounds<Pixels>,
        room: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Vec<(RowKey, AnyElement, Pixels)>, Pixels) {
        let help_layout = self.help_layout(column, window, cx);
        let first_before = self.first;
        let fitted = loop {
            let mut fitted = Vec::new();
            let mut end = px(0.);
            for index in self.first..self.rows.len() {
                let mut row = self.row(index, column, page, help_layout, window, cx);
                let available = size(page.size.width.into(), AvailableSpace::MinContent);
                let height = row.layout_as_root(available, window, cx).height;
                let help_group = |index: usize| match self.rows.get(index).map(|row| &row.target) {
                    Some(Target::Help(item)) => Some(item.group),
                    _ => None,
                };
                let is_way = |index: usize| self.rows.get(index).is_some_and(|row| row.is_way);
                let start = if fitted.is_empty() {
                    end
                } else if let (Some(previous), Some(current)) =
                    (help_group(index - 1), help_group(index))
                {
                    let extra = if previous != current {
                        BETWEEN_HELP_GROUPS
                    } else {
                        px(0.)
                    };
                    end + BETWEEN_HELP + extra
                } else if is_way(index - 1) && is_way(index) {
                    end + BETWEEN_WAYS
                } else {
                    end + BETWEEN_PIECES
                };
                if start + height > room && !fitted.is_empty() {
                    break;
                }
                end = start + height;
                if let Some(known) = self.rows.get(index) {
                    fitted.push((known.key.clone(), row, start));
                }
            }
            let end_of_shown = self.first + fitted.len();
            if self.choice_follows && self.chosen >= end_of_shown {
                self.chosen = end_of_shown.saturating_sub(1);
            }
            if self.chosen < end_of_shown || self.first >= self.chosen {
                break (fitted, end);
            }
            self.first += 1;
        };
        self.choice_follows = false;
        if self.first != first_before {
            self.typeset(cx);
        }
        fitted
    }

    fn help_layout(&self, column: TextColumn, window: &Window, cx: &App) -> Option<HelpLayout> {
        let font = column.font(cx);
        let text_size = column.text_size(cx);
        let (small, _) = whence_size(column, cx);
        let mut max_word = px(0.);
        let mut rows = Vec::new();
        for row in &self.rows {
            let Target::Help(item) = &row.target else {
                continue;
            };
            let word = width_of(
                &SharedString::from(item.word),
                font.clone(),
                text_size,
                window,
            );
            let sentence = width_of(
                &SharedString::from(item.sentence()),
                font.clone(),
                small,
                window,
            );
            let key = item
                .key
                .as_ref()
                .map_or(px(0.), |key| width_of(key, font.clone(), small, window));
            max_word = max_word.max(word);
            rows.push((sentence, key));
        }
        if rows.is_empty() {
            return None;
        }
        let sentence_x = max_word + HELP_SENTENCE_GAP;
        let is_stacked = rows.iter().any(|&(sentence, key)| {
            let key_part = if key > px(0.) {
                HELP_KEY_GAP + key
            } else {
                px(0.)
            };
            sentence_x + sentence + key_part > column.width
        });
        Some(HelpLayout {
            sentence_x,
            is_stacked,
        })
    }

    /// As wide as the page, with where it comes from in the margin.
    fn row(
        &self,
        index: usize,
        column: TextColumn,
        page: Bounds<Pixels>,
        help_layout: Option<HelpLayout>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(row) = self.rows.get(index) else {
            return div().into_any_element();
        };
        let is_chosen = index == self.chosen && !(self.new_note_waits && self.is_new_note(index));
        let (small, small_line) = whence_size(column, cx);
        let margin = column.left - page.left();
        // The folder is told where it changes, and of files that stand under a page.
        let above = index
            .checked_sub(1)
            .filter(|_| index != self.first)
            .and_then(|above| self.rows.get(above));
        let course = row.whence.course.clone().filter(|course| {
            above.is_none_or(|above| {
                above.whence.course.as_ref() != Some(course) || row.file.is_some() && !above.is_way
            })
        });
        let on_line = (column.line_height(cx) - small_line) / 2. + small * 0.1;
        let colors = cx.theme().colors();
        let whence_color = if is_chosen {
            colors.text_muted
        } else {
            colors.text_placeholder
        };
        // Under the name of its note, the heading that a piece of a page stands under.
        let under = (!row.is_way && row.whence.place.len() > 1)
            .then(|| row.whence.place.last())
            .flatten();
        let whence = |lines: Vec<SharedString>| {
            div()
                .debug_selector(move || format!("{WHENCE}-{index}"))
                .font(column.font(cx))
                .italic()
                .text_size(small)
                .line_height(small_line)
                .text_color(whence_color)
                .children(lines.into_iter().map(|line| {
                    let shown = div().overflow_hidden().whitespace_nowrap();
                    // Where there is no room, a heading loses its end. A name loses its middle,
                    // and not its ends.
                    if under == Some(&line) {
                        shown.text_ellipsis().child(line)
                    } else {
                        shown.text_ellipsis_middle().child(line)
                    }
                }))
        };
        // Of the width of the margin, so that a long name is shortened and does not leave it.
        let in_margin = |lines: Vec<SharedString>| {
            div()
                .flex_none()
                .w(margin)
                .pl(FROM_EDGE)
                .pr(TO_MARGIN)
                // On the line of the first words beside it.
                .pt(on_line)
                .text_align(TextAlign::Right)
                .child(whence(lines))
        };
        let content = if let (Target::Help(item), Some(layout)) = (&row.target, help_layout) {
            let is_possible = item.why_not.is_none();
            let dim = |color: Hsla| {
                if is_possible {
                    color
                } else {
                    Hsla {
                        a: color.a * 0.6,
                        ..color
                    }
                }
            };
            let word_color = dim(if is_chosen {
                colors.text
            } else {
                colors.text_muted
            });
            let sentence_color = dim(colors.text_muted);
            let key_color = dim(if is_chosen {
                colors.text
            } else {
                colors.text_muted
            });
            let font = column.font(cx);
            let text_size = column.text_size(cx);
            let line_height = column.line_height(cx);
            let body = if layout.is_stacked {
                let word = div()
                    .debug_selector(move || {
                        if is_chosen {
                            HELP_WORD.into()
                        } else {
                            format!("{HELP_WORD}-{index}")
                        }
                    })
                    .max_w(column.width)
                    .font(font.clone())
                    .text_size(text_size)
                    .line_height(line_height)
                    .text_color(word_color)
                    .child(item.word);
                let key = item.key.clone().map(|key| {
                    div()
                        .debug_selector(move || {
                            if is_chosen {
                                HELP_KEY.into()
                            } else {
                                format!("{HELP_KEY}-{index}")
                            }
                        })
                        .flex_none()
                        .ml_auto()
                        .pt(on_line)
                        .font(font.clone())
                        .text_size(small)
                        .line_height(small_line)
                        .text_color(key_color)
                        .child(key)
                });
                let sentence = div()
                    .debug_selector(move || {
                        if is_chosen {
                            HELP_SENTENCE.into()
                        } else {
                            format!("{HELP_SENTENCE}-{index}")
                        }
                    })
                    .w(column.width)
                    .font(font)
                    .text_size(small)
                    .line_height(small_line)
                    .text_color(sentence_color)
                    .child(item.sentence());
                div()
                    .debug_selector(move || {
                        if is_chosen {
                            CHOSEN_ROW.into()
                        } else {
                            format!("{CHOSEN_ROW}-{index}")
                        }
                    })
                    .w(column.width)
                    .child(
                        div()
                            .w(column.width)
                            .flex()
                            .flex_wrap()
                            .items_start()
                            .justify_between()
                            .gap_x(HELP_KEY_GAP)
                            .child(word)
                            .children(key),
                    )
                    .child(sentence)
            } else {
                let word = div()
                    .debug_selector(move || {
                        if is_chosen {
                            HELP_WORD.into()
                        } else {
                            format!("{HELP_WORD}-{index}")
                        }
                    })
                    .font(font.clone())
                    .text_size(text_size)
                    .line_height(line_height)
                    .text_color(word_color)
                    .child(item.word);
                let sentence = div()
                    .debug_selector(move || {
                        if is_chosen {
                            HELP_SENTENCE.into()
                        } else {
                            format!("{HELP_SENTENCE}-{index}")
                        }
                    })
                    .absolute()
                    .top(on_line)
                    .left(layout.sentence_x)
                    .font(font.clone())
                    .text_size(small)
                    .line_height(small_line)
                    .text_color(sentence_color)
                    .whitespace_nowrap()
                    .child(item.sentence());
                let key = item.key.clone().map(|key| {
                    div()
                        .debug_selector(move || {
                            if is_chosen {
                                HELP_KEY.into()
                            } else {
                                format!("{HELP_KEY}-{index}")
                            }
                        })
                        .absolute()
                        .top(on_line)
                        .right_0()
                        .font(font)
                        .text_size(small)
                        .line_height(small_line)
                        .text_color(key_color)
                        .whitespace_nowrap()
                        .child(key)
                });
                div()
                    .debug_selector(move || {
                        if is_chosen {
                            CHOSEN_ROW.into()
                        } else {
                            format!("{CHOSEN_ROW}-{index}")
                        }
                    })
                    .relative()
                    .w(column.width)
                    .min_h(line_height)
                    .child(word)
                    .child(sentence)
                    .children(key)
            };
            if has_margin(column, page) {
                div()
                    .flex()
                    .items_start()
                    .child(in_margin(course.into_iter().collect()))
                    .child(body)
            } else {
                div()
                    .pl(margin)
                    .children(course.map(|group| div().w(column.width).child(whence(vec![group]))))
                    .child(body)
            }
        } else {
            let mut piece = row.piece.render(column, ink(is_chosen, cx), window, cx);
            // How much of the row is taken by the name and what is said of it.
            let mut taken = px(0.);
            if let Some(file) = &row.file {
                taken = width_of(&file.name, column.font(cx), column.text_size(cx), window) + small;
                if let Some(beside) = file.beside.clone() {
                    let width = width_of(&beside, column.font(cx).italic(), small, window);
                    let beside = whence(vec![beside])
                        .absolute()
                        .top(on_line)
                        .left(taken)
                        .whitespace_nowrap();
                    piece = div()
                        .relative()
                        .child(piece)
                        .child(beside)
                        .into_any_element();
                    taken += width + small;
                }
            }
            let lines = course.into_iter().chain(row.whence.place.iter().cloned());
            if has_margin(column, page) {
                div()
                    .flex()
                    .items_start()
                    .child(in_margin(lines.collect()))
                    .child(piece)
            } else {
                let line = lines.map(|line| line.to_string()).collect::<Vec<_>>();
                let line = SharedString::from(line.join(" · "));
                let is_empty = line.is_empty();
                let width = width_of(&line, column.font(cx).italic(), small, window);
                let has_room = taken + width <= column.width;
                let whence = whence(vec![line]);
                // How long a heading is, is not known here: its note goes over it, as over a piece
                // of a page.
                if row.is_way
                    && !matches!(row.target, Target::Place { .. })
                    && (has_room || !matches!(row.target, Target::Unsaved(_)))
                {
                    div().pl(margin).child(
                        div()
                            .relative()
                            .w(column.width)
                            .child(piece)
                            .children(has_room.then(|| whence.absolute().right_0().top(on_line))),
                    )
                } else {
                    div()
                        .pl(margin)
                        .children((!is_empty).then(|| whence.w(column.width)))
                        .child(piece)
                }
            }
        };
        // A row that is new is not there yet, and it is measured only once.
        let now = cx.background_executor().now();
        let shown = match self.row_glides.get(&row.key) {
            Some(glide) => glide.shown.value(now),
            None if self.motion(ROWS_MOVE, cx).is_zero() => 1.,
            None => 0.,
        };
        content
            .opacity(shown * self.question.value(now))
            .id(("the-line-row", index))
            .debug_selector(move || format!("{ROW}-{index}"))
            .occlude()
            .w(page.size.width)
            .on_click(
                cx.listener(move |this, _, window, cx| this.go(index, Opens::Here, window, cx)),
            )
            .into_any_element()
    }

    pub(super) fn foot(&self, cx: &App) -> Option<Foot> {
        if let Some(shown) = &self.wish {
            let mut foot = if let Some(nothing) = shown.nothing {
                words(nothing)
            } else if self.granted.is_some() {
                let done = wishes::done(shown.wish);
                with_keys(&format!(
                    "{done} **Enter** keeps it so, **Esc** gives it back."
                ))
            } else {
                with_keys(&format!("**Enter** {}.", shown.wish.sentence))
            };
            if !self.rows.is_empty() && self.said.is_none() {
                foot.extend(with_keys(" **↓** looks in your notes."));
            }
            return Some(foot);
        }
        if let Some(missing) = &self.help_missing {
            return Some(words(format!("There is no word for “{missing}” here.")));
        }
        if let Some(notice) = self.help_notice {
            return Some(words(notice));
        }
        if let Some(Target::Help(item)) = self.rows.get(self.chosen).map(|row| &row.target) {
            if let Some(why) = item.why_not {
                return Some(words(why));
            }
            let has_more = self.first + self.fitting < self.rows.len();
            return Some(match item.entry {
                help::Entry::Hint(hint) => {
                    if hint.action == "study::LookAtRow"
                        && self.page.as_ref().is_some_and(|page| page.has_choice())
                    {
                        return Some(with_keys(
                            "Hold **Enter** to see how the chosen row came about.",
                        ));
                    }
                    let how = if hint.action == "study::LookAtRow" {
                        "Hold"
                    } else {
                        "Press"
                    };
                    match &item.key {
                        Some(key) => with_keys(&format!("{how} **{key}** on the chosen row.")),
                        None => words("This works on a chosen row."),
                    }
                }
                help::Entry::Wish(_) if has_more => {
                    with_keys("**Enter** does it. **↓** shows the rest.")
                }
                help::Entry::Wish(_) => with_keys("**Enter** does it."),
            });
        }
        if self.rows.is_empty()
            && let Some(list) = self.list
        {
            return Some(words(match list {
                List::Contents if !self.here_covered(cx).is_empty() => {
                    "A part of this note is covered."
                }
                List::Contents => "This note has no headings.",
                List::Recent => "No other notes were open lately.",
            }));
        }
        let has_rows = self
            .rows
            .first()
            .is_some_and(|row| row.key != RowKey::NewNote);
        let is_short = matches!(self.said, Some(Said::Missing(_) | Said::NotTogether));
        // Nothing of this note may mean that it is under the cover, and no more than that is said.
        if !self.here_covered(cx).is_empty()
            && self.list != Some(List::Recent)
            && !self.text(cx).trim().is_empty()
            && (is_short || !self.has_row_of_page(cx))
        {
            let mut foot = words("A part of this note is covered.");
            if self.new_note_waits {
                foot.extend(with_keys(" **↓** to begin a new note."));
            } else if is_short && has_rows {
                foot.extend(words(" This has the rest."));
            }
            return Some(foot);
        }
        if let Some(what) = &self.said {
            let mut foot = said(what, has_rows);
            if self.new_note_waits {
                foot.extend(with_keys(" **↓** to begin a new note."));
            }
            return Some(foot);
        }
        if self.rows.is_empty() && self.reader.read(cx).is_reading() && !self.text(cx).is_empty() {
            return Some(words("Your notes are still being read."));
        }
        let has_more = self.first + self.fitting < self.rows.len();
        let is_empty = self.text(cx).trim().is_empty();
        match (has_more, is_empty) {
            (true, true) => Some(with_keys("**↓** shows the rest. **?** for help.")),
            (false, true) => Some(with_keys("**?** for help.")),
            (true, false) => Some(with_keys("**↓** shows the rest.")),
            (false, false) => None,
        }
    }

    /// Whether something of the note on the page was found.
    fn has_row_of_page(&self, cx: &App) -> bool {
        if self.list == Some(List::Contents) && !self.rows.is_empty() {
            return true;
        }
        let page = self.page.as_ref();
        let Some(own) = page.and_then(|page| path_of(&page.note, cx)) else {
            return false;
        };
        self.rows.iter().any(|row| {
            matches!(&row.target, Target::Place { path, .. } | Target::File { path, .. }
                if *path == own)
        })
    }

    fn draw_foot(&self, foot: Foot, column: TextColumn, cx: &Context<Self>) -> AnyElement {
        let size = column.text_size(cx) * FOOT_SIZE;
        let colors = cx.theme().colors();
        let pieces = hints(foot).into_iter().enumerate().map(|(index, piece)| {
            let (words, press) = piece;
            let shown = div()
                .id(("the-line-hint", index))
                .debug_selector(move || match press {
                    Some(press) => format!("{HINT}-{press:?}"),
                    None => format!("{HINT}-{index}"),
                })
                .child(styled(words));
            match press {
                Some(press) => shown
                    .cursor_pointer()
                    .hover(|shown| shown.text_color(colors.text))
                    .on_click(on_a_click(cx.listener(move |this, _, window, cx| {
                        this.press(press, window, cx)
                    }))),
                None => shown,
            }
        });
        div()
            .debug_selector(|| FOOT.into())
            // A click beside a hint is not one beside the line.
            .occlude()
            .flex()
            .flex_wrap()
            .justify_center()
            .w(column.width)
            .font(column.font(cx))
            .italic()
            .text_size(size)
            .line_height((size * FOOT_LINE).round())
            .text_align(TextAlign::Center)
            .text_color(colors.text_muted)
            .children(pieces)
            .into_any_element()
    }
}

/// The words of a foot, with the keys in it standing out.
fn styled(foot: Foot) -> StyledText {
    let mut text = String::new();
    let mut highlights = Vec::new();
    for (part, is_key) in foot {
        let start = text.len();
        text.push_str(&part);
        if is_key {
            let key = HighlightStyle {
                font_weight: Some(FontWeight::BOLD),
                font_style: Some(FontStyle::Normal),
                ..HighlightStyle::default()
            };
            highlights.push((start..text.len(), key));
        }
    }
    StyledText::new(text).with_highlights(highlights)
}

fn ink(is_chosen: bool, cx: &App) -> PieceInk {
    let colors = cx.theme().colors();
    PieceInk {
        text: if is_chosen {
            colors.text
        } else {
            colors.text_muted
        },
        light: colors
            .text_accent
            .opacity(if is_chosen { 1. } else { 0.75 }),
        is_italic: false,
    }
}

/// Where a piece comes from is written smaller: the size of its letters and of its line.
pub(super) fn whence_size(column: TextColumn, cx: &App) -> (Pixels, Pixels) {
    let small = (column.text_size(cx) * 0.76).clamp(px(13.), px(22.));
    (small, (small * 1.3).round())
}

fn width_of(text: &SharedString, font: Font, size: Pixels, window: &Window) -> Pixels {
    let run = TextRun {
        len: text.len(),
        font,
        ..TextRun::default()
    };
    let text = text.clone();
    let line = window.text_system().shape_line(text, size, &[run], None);
    line.width
}

pub(super) fn has_margin(column: TextColumn, page: Bounds<Pixels>) -> bool {
    column.left - page.left() >= LEAST_MARGIN
}

impl Render for TheLine {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A change of look requests the hold at input. Its results need
        // GPUI layout, available here before the page chooses its scroll.
        if std::mem::take(&mut self.measure_again) && matches!(self.phase, Phase::Open) {
            self.stay_under_row(window, cx);
        }
        if let Some((_, column)) = self.place(window, cx) {
            let font = column.font(cx);
            let size = column.text_size(cx) * QUESTION_SIZE;
            let is_empty = self.input.read(cx).is_empty(cx);
            self.input.update(cx, |input, _| {
                input.set_text_style_refinement(TextStyleRefinement {
                    font_family: Some(font.family),
                    font_features: Some(font.features),
                    font_fallbacks: font.fallbacks,
                    font_weight: Some(font.weight),
                    font_style: Some(if is_empty {
                        FontStyle::Italic
                    } else {
                        FontStyle::Normal
                    }),
                    font_size: Some(size.into()),
                    line_height: Some((size * QUESTION_LINE).round().into()),
                    ..TextStyleRefinement::default()
                });
            });
        }
        let this = cx.entity();
        let for_wheel = this.clone();
        // The note is laid out before what is over it, so only from there on is its place that of
        // this frame.
        canvas(
            move |_, window, cx| {
                let mut drawing = this.update(cx, |this, cx| this.draw(window, cx))?;
                let mask = ContentMask {
                    bounds: drawing.room,
                };
                window.with_content_mask(Some(mask), |window| {
                    for (element, origin) in &mut drawing.elements {
                        let available =
                            size(AvailableSpace::MaxContent, AvailableSpace::MaxContent);
                        element.prepaint_as_root(*origin, available, window, cx);
                    }
                });
                Some(drawing)
            },
            move |_, drawing: Option<Drawing>, window, cx| {
                let Some(mut drawing) = drawing else {
                    return;
                };
                let room = drawing.room;
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    if phase.bubble() && room.contains(&event.position) {
                        for_wheel.update(cx, |this, cx| this.turn_wheel(event, window, cx));
                        cx.stop_propagation();
                    }
                });
                for (bounds, color) in drawing.veils {
                    window.paint_quad(fill(bounds, color));
                }
                let mask = ContentMask {
                    bounds: drawing.room,
                };
                window.with_content_mask(Some(mask), |window| {
                    for (element, _) in &mut drawing.elements {
                        element.paint(window, cx);
                    }
                });
            },
        )
    }
}
