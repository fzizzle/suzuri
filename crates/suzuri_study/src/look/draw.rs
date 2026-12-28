//! Draws the study layer over the note. Interaction stays in look.rs.

use super::*;
use gpui::{IntoElement as _, ParentElement as _, Styled as _};
use theme::ActiveTheme as _;

pub(super) struct StudyLayer(pub(super) WeakEntity<NoteStudy>);

impl PageLayer for StudyLayer {
    fn draw(
        &self,
        page: &TextOverlayContext,
        _editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut App,
    ) -> LayerElements {
        self.0
            .update(cx, |note, cx| note.draw(page, window, cx))
            .unwrap_or_default()
    }

    fn takes_click(&self, position: Point<Pixels>, cx: &App) -> bool {
        self.0
            .read_with(cx, |note, _| note.takes_click(position))
            .unwrap_or(false)
    }

    fn row_line(&self, cx: &App) -> RowLine {
        self.0
            .read_with(cx, |note, _| note.row_line())
            .unwrap_or_default()
    }

    fn drawn_beside(&self, cx: &App) -> Vec<Bounds<Pixels>> {
        self.0
            .read_with(cx, |note, _| note.beside.clone())
            .unwrap_or_default()
    }

    fn holds_foot(&self, cx: &App) -> bool {
        self.0
            .read_with(cx, |note, _| note.card_at_foot)
            .unwrap_or(false)
    }

    fn put_aside(&self, _: &mut Window, cx: &mut App) {
        self.0.update(cx, |note, cx| note.close_all(cx)).ok();
    }

    fn dismiss(&self, window: &mut Window, cx: &mut App) -> bool {
        self.0
            .update(cx, |note, cx| {
                note.dismiss(cx) || note.come_back(window, cx) || note.send_away(cx)
            })
            .unwrap_or(false)
    }
}

impl NoteStudy {
    pub(super) fn draw(
        &mut self,
        page: &TextOverlayContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> LayerElements {
        self.beside.clear();
        self.card_at_foot = false;
        #[cfg(test)]
        {
            self.drawn.clear();
            self.reason_at = None;
            self.card_at = None;
            self.lit_words.clear();
            self.lit_formulas.clear();
            self.reasons_at.clear();
            self.carried_at = None;
        }
        if self.is_kept_from_view(cx) {
            let note = cx.entity();
            window.defer(cx, move |_, cx| {
                note.update(cx, |note, cx| note.close_all(cx));
            });
            return LayerElements::default();
        }
        if self.carrying.is_visiting() && !matches!(self.key, Key::Waiting { .. }) {
            return self.draw_visit(page, window, cx);
        }
        let now = cx.background_executor().now();
        let look = self.look.as_ref().filter(|look| look.opened.is_some());
        let presence = look.map_or(0., |look| look.presence.at(now));
        let under = self.draw_carried(page, presence, window, cx);
        self.beside.extend(self.carrying.drawn_at());
        let over = self.draw_look(page, window, cx);
        let elements = LayerElements {
            over_page: match (under.over_page, over.over_page) {
                (Some(under), Some(over)) => Some(
                    div()
                        .relative()
                        .w(page.text_bounds.size.width)
                        .h(page.text_bounds.size.height)
                        .child(div().absolute().inset_0().child(under))
                        .child(div().absolute().inset_0().child(over))
                        .into_any_element(),
                ),
                (under, over) => under.or(over),
            },
            foot: over.foot.or(under.foot),
        };
        let elements = self.with_elsewhere(elements, page, window, cx);
        self.with_nothing(elements, page, window, cx)
    }

    pub(super) fn draw_look(
        &mut self,
        page: &TextOverlayContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> LayerElements {
        let nothing = LayerElements::default();
        if self.look.is_none() {
            return self.draw_arrival(page, window, cx);
        }
        let (Some(study), Some(editor), Some(look)) = (
            self.study.clone(),
            self.editor.upgrade(),
            self.look.as_mut(),
        ) else {
            return nothing;
        };
        let Some(opened) = look.opened else {
            return nothing;
        };
        if look.stage == Stage::Elsewhere {
            return self.draw_around(page, &editor, window, cx);
        }
        if look.leaning.is_some() {
            return self.draw_leans(page, &study, &editor, opened, window, cx);
        }
        let Some(row) = look.stop.line.row() else {
            return nothing;
        };
        let layout = Page::new(&study, &editor, cx);
        let step = look.step.and_then(|step| study.steps.get(step));
        let Some(to) = layout.rows.get(&row).copied() else {
            self.drop_after_drawing(window, cx);
            return nothing;
        };
        let from = match step {
            Some(step) => {
                let Some(from) = layout.rows.get(&step.from).copied() else {
                    self.drop_after_drawing(window, cx);
                    return nothing;
                };
                Some(from)
            }
            None => None,
        };
        let Some(target) = layout.formulas.get(to.formula) else {
            return nothing;
        };
        let above = from.and_then(|from| layout.formulas.get(from.formula));
        let origins = [
            above.unwrap_or(target).picture.origin,
            target.picture.origin,
        ];
        let has_moved = look.origins.is_some_and(|before| {
            before
                .iter()
                .zip(&origins)
                .any(|(a, b)| (a.x - b.x).abs() > px(0.5) || (a.y - b.y).abs() > px(0.5))
        });
        if has_moved {
            self.drop_after_drawing(window, cx);
            return nothing;
        }
        look.origins = Some(origins);

        let now = cx.background_executor().now();
        let is_still = cx.reduce_motion();
        let scale = window.scale_factor();
        let presence = look.presence.at(now);
        let dimming = 1. - (1. - presence) * (1. - presence);
        let t = milliseconds(now, opened);
        let colors = colors(above.unwrap_or(target).paper, target.paper, cx);

        // The rows looked at are clear, the others of their formulas a little dimmer.
        let pixels = |row: Bounds<Pixels>, dim| {
            let at = |y: Pixels| (y.as_f32() * scale).round();
            (at(row.top()), at(row.bottom()), dim)
        };
        let from_row = step.map(|step| step.from);
        look.bands = Bands(
            layout
                .rows
                .iter()
                .filter(|(at, _)| {
                    at.formula == row.formula
                        || from_row.is_some_and(|from| from.formula == at.formula)
                })
                .map(|(at, place)| {
                    let is_looked_at = *at == row || Some(*at) == from_row;
                    pixels(place.bounds, if is_looked_at { 0. } else { ROW_DIM })
                })
                .collect(),
        );
        if look
            .former
            .as_ref()
            .is_some_and(|former| now.saturating_duration_since(former.at) >= SWITCH)
        {
            look.former = None;
        }
        let turned = look.former.as_ref().map_or(1., |former| {
            now.saturating_duration_since(former.at).as_secs_f32() / SWITCH.as_secs_f32()
        });
        let text = page.text_bounds;
        let on_screen = |bounds: Bounds<Pixels>| {
            Bounds::from_corners(
                point(
                    bounds.left().as_f32() * scale,
                    bounds.top().as_f32() * scale,
                ),
                point(
                    bounds.right().as_f32() * scale,
                    bounds.bottom().as_f32() * scale,
                ),
            )
        };
        let before = look
            .former
            .as_ref()
            .map_or(&look.bands, |former| &former.bands);
        let boxes = tinted_boxes(&editor, cx);
        let page_paper = cx.theme().colors().editor_background;
        // The figure that the names speak of stays as it is.
        let part_ids = look
            .naming
            .is_some()
            .then(|| part_ids(&study, &look.words.keys().copied().collect::<Vec<_>>()))
            .unwrap_or_default();
        let figure = figure_shown(&self.figures, &editor, &part_ids, to.bounds, scale, cx);
        // It was dimmed with the page while the move was looked at.
        let still_dimmed = match look.naming.as_ref().and_then(|naming| naming.since) {
            Some(since) if step.is_some() => 1. - ramp(milliseconds(now, since), 0.0..200.),
            _ => 0.,
        };
        let clear = figure.as_ref().map(|shown| Hole {
            bounds: shown.picture,
            left: still_dimmed,
        });

        let mut beside = reason::beside(&editor, &layout, to, scale, cx);
        let above_beside = from.filter(|from| from.formula != to.formula);
        beside.extend(
            above_beside
                .into_iter()
                .flat_map(|from| reason::beside(&editor, &layout, from, scale, cx)),
        );

        let naming_since = look
            .naming
            .as_ref()
            .map(|naming| naming.since.unwrap_or(opened));
        // The move gives way to the names that are asked for after it.
        let move_left = match naming_since {
            Some(since) if step.is_some() => {
                1. - now.saturating_duration_since(since).as_secs_f32() / FORMER.as_secs_f32()
            }
            _ => 1.,
        }
        .max(0.);

        // The words of the reason, where they stand in the note.
        let in_place = look
            .said
            .as_ref()
            .and_then(|said| InPlace::new(said, &editor, layout.seen, cx));
        let plan = look.plan.as_ref().map(|(_, plan)| plan.as_ref());
        let why_during = match &in_place {
            // Without a move there is nothing to wait for.
            _ if step.is_none() => reason::AT_ONCE,
            Some(words) => words.during(plan, is_still, scale),
            None => reason::during(is_still),
        };
        let why_until = look.why.as_ref().map_or(0., |_| why_during.end);
        let why_opacity = ramp(t, why_during);
        let words_lit = why_opacity * presence * move_left;
        let holes = in_place
            .iter()
            .flat_map(|words| words.holes(words_lit, scale))
            .chain(clear)
            .collect::<Vec<_>>();

        let mut strokes = paint::dim(
            on_screen(text),
            before,
            &look.bands,
            turned,
            dimming,
            &boxes,
            scale,
            page_paper,
            &holes,
            &reason::even(&beside, before, &look.bands),
        );
        if let Some(former) = &look.former {
            let left =
                1. - now.saturating_duration_since(former.at).as_secs_f32() / FORMER.as_secs_f32();
            if left > 0. {
                strokes.extend(faded(former.strokes.clone(), left * presence));
            }
        }

        let mut content = Vec::new();

        // The move.
        let column = text_column(page, &editor, window, cx);
        if let (Some(step), Some(from), Some(above)) = (step, from, above) {
            let plan_for = PlanFor {
                pictures: [above.picture, target.picture],
                scale: scale.to_bits(),
            };
            let is_planned = look
                .plan
                .as_ref()
                .is_some_and(|(made, _)| *made == plan_for);
            if !is_planned
                && let (Some(Some(above_cut)), Some(Some(to_cut))) = (
                    cut_of(&self.cuts, step.from.formula, &above.source),
                    cut_of(&self.cuts, step.to.formula, &target.source),
                )
            {
                let above_side =
                    Side::new(above_cut, above.picture, from.bounds, from.index, scale);
                let target_side = Side::new(to_cut, target.picture, to.bounds, to.index, scale);
                let plan = Plan::new(
                    &above_side,
                    &target_side,
                    study
                        .formulas
                        .get(step.to.formula)
                        .and_then(|formula| formula.rows.get(step.to.row))
                        .is_some_and(|row| row.leaves_left_unsaid),
                    step.fades,
                    step.from.formula != step.to.formula,
                    scale,
                    room_for(target, page, column, scale),
                );
                look.plan = Some((plan_for, Rc::new(plan)));
            }
        }
        let mut landed = f32::MAX;
        if let Some((_, plan)) = &look.plan {
            landed = plan.landed(is_still);
            if move_left > 0. {
                content.extend(faded(plan.strokes(t, is_still, colors), move_left));
            }
        }

        // The names.
        let (font, note_size) = text_font(&editor, cx);
        let words = look.words.clone();
        let theme = cx.theme().colors();
        let inks = Inks {
            ink: theme.editor_foreground,
            lit: theme.text_accent,
            paper: target.paper,
        };
        let mut naming_until = 0.;
        let (mut covers, mut named_row, mut named) = (Vec::new(), Vec::new(), Vec::new());
        let mut labels = Vec::new();
        let mut label_places = Vec::new();
        // A reason that has to go for the names is not lit over them.
        let mut words_left = 1.;
        if let (Some(naming), Some(since)) = (&mut look.naming, naming_since) {
            let texts = words.values().flat_map(Words::texts).collect::<Vec<_>>();
            let names_for = NamesFor {
                picture: target.picture,
                seen: target.seen,
                area: text,
                scale: scale.to_bits(),
                formulas: formula_sizes(&texts, &[], cx),
                figure: figure.as_ref().map(|shown| shown.picture),
            };
            let is_laid = naming
                .laid
                .as_ref()
                .is_some_and(|(made, _)| *made == names_for);
            if !is_laid && let Some(cut) = cut_of(&self.cuts, row.formula, &target.source) {
                // A formula that cannot be cut names nothing.
                let laid = cut.map(|cut| {
                    let side = Side::new(cut, target.picture, to.bounds, to.index, scale);
                    let given = |entry: usize| {
                        study
                            .names
                            .get(entry)
                            .is_some_and(|name| name.written.starts_with('@'))
                    };
                    let mut parts = names::parts(&side, given);
                    names::keep(
                        &mut parts,
                        |entry| {
                            words
                                .get(&entry)
                                .is_some_and(|words| words.texts().next().is_some())
                        },
                        |entry| part_ids.contains_key(&entry),
                    );
                    let edge = text.left() + column.left + column.width;
                    let rows = pieces::rows_of(target, &boxes, edge);
                    let rows = rows.map(|(row, number)| (on_screen(row), number.map(on_screen)));
                    let rows = rows.collect::<Vec<_>>();
                    let on_page = pieces::on_page(&editor, target.picture, edge, scale, cx);
                    Laid::new(
                        Setting {
                            side: &side,
                            parts,
                            words: &words,
                            column,
                            boxes: &boxes,
                            font: font.clone(),
                            note_size,
                            area: on_screen(text),
                            seen: on_screen(target.seen),
                            beside: &beside,
                            figure: figure.as_ref().map(|shown| shown.picture),
                            lead: &on_page.lead,
                            around: &on_page.groups,
                            rows: &rows,
                            scale,
                        },
                        window,
                        cx,
                    )
                });
                naming.laid = laid.map(|laid| (names_for, Rc::new(laid)));
            }
            if let Some((_, laid)) = &naming.laid {
                let t = milliseconds(now, since);
                let gone = now.saturating_duration_since(naming.turned).as_secs_f32();
                let light = Light {
                    lit: naming.lit,
                    before: naming.before,
                    turned: (gone / names::TURNS.as_secs_f32()).min(1.),
                };
                // Signs that a move leaves are still in its colour, and a row that was looked past
                // is still dimmed: there it comes softly.
                let strength = if step.is_some() { 1. - move_left } else { 1. };
                named_row = laid.row(t, is_still, light, inks, presence, strength * turned);
                covers = laid.covers(t, is_still, &boxes, page_paper, clear);
                named = laid.wires(t, is_still, light, inks);
                naming.targets.clone_from(&laid.targets);
                if let Some(shown) = &figure {
                    naming
                        .targets
                        .extend(figure_targets(shown, laid, &part_ids, 4. * scale));
                }
                let mut places = in_place.iter().flat_map(InPlace::bounds);
                let is_hidden = |place: Bounds<Pixels>| laid.left_of(on_screen(place), t, is_still);
                words_left = places.by_ref().map(is_hidden).fold(1., f32::min);
                let said = laid.words(t, is_still, light, inks, presence, &words, window, cx);
                #[cfg(test)]
                {
                    self.named_in = said.iter().map(|(.., color)| *color).collect();
                }
                labels.extend(said.into_iter().map(|(bounds, label, _)| (bounds, label)));
                label_places = laid.places().collect();
                if let Some(shown) = &figure {
                    let (strokes, said) = light_figure(
                        shown, laid, light, &part_ids, &words, inks, column, &font, note_size,
                        presence, scale, window, cx,
                    );
                    named.extend(strokes);
                    #[cfg(test)]
                    {
                        self.said_at = said.as_ref().map(|(bounds, _)| *bounds);
                    }
                    labels.extend(said);
                }
                naming_until = names::landed(laid.parts.labels.len(), is_still) - t;
                if light.turned < 1. {
                    naming_until = naming_until.max(1.);
                }
            }
        }
        look.last = [&*content, &*covers, &*named_row, &*named].concat();
        strokes.extend(faded(content, presence));
        strokes.extend(faded(covers, presence));
        // The signs go back to the ink of the page by themselves.
        strokes.extend(named_row);
        strokes.extend(faded(named, presence));

        // The pictures of a row that was left are not needed any more.
        let mut needed = HashSet::new();
        if let Some((_, plan)) = &look.plan {
            needed.extend(plan.sprite_names().cloned());
        }
        if let Some((_, laid)) = look.naming.as_ref().and_then(|naming| naming.laid.as_ref()) {
            needed.extend(laid.sprite_names().cloned());
        }
        let former = look.former.iter().flat_map(|former| &former.strokes);
        for stroke in former.chain(&strokes) {
            if let Stroke::Sign { sprite, .. } = stroke {
                needed.insert(sprite.name.clone());
            }
        }
        let unneeded = self
            .painted
            .iter()
            .filter(|name| !needed.contains(*name))
            .cloned()
            .collect::<Vec<_>>();
        if !unneeded.is_empty() {
            window.drop_svgs(&unneeded);
            for name in &unneeded {
                self.painted.remove(name);
            }
            #[cfg(test)]
            self.dropped.extend(unneeded);
        }
        for stroke in &strokes {
            if let Stroke::Sign { sprite, .. } = stroke
                && !self.painted.contains(&sprite.name)
            {
                self.painted.insert(sprite.name.clone());
            }
        }

        let is_dimming = presence < 1. || self.leaving.is_some();
        let is_playing = look.plan.is_some() && t < landed.min(100_000.) && move_left > 0.;
        let is_said = t >= why_until || move_left <= 0.;
        if is_dimming || is_playing || !is_said || look.former.is_some() || naming_until > 0. {
            window.request_animation_frame();
        }

        let slide = if is_still {
            0.
        } else {
            -8. * (1. - quart_out(why_opacity))
        };
        let said = look
            .why
            .clone()
            .filter(|_| in_place.is_none())
            .and_then(|why| {
                let reach = look.plan.as_ref().map(|(_, plan)| plan.reach());
                let around = reason::Around {
                    layout: &layout,
                    boxes: &boxes,
                    from: from.unwrap_or(to),
                    to,
                    reach: reach.map(|reach| logical(reach, scale)),
                    by: look.by.clone(),
                };
                reason::say(
                    &why,
                    page,
                    &editor,
                    around,
                    why_opacity * presence,
                    px(slide),
                    window,
                    cx,
                )
            });
        // Where it stands under or over the row, the names take its place. After a move it has been
        // read by then, and without one it goes to the foot of the page.
        let is_covered = look.naming.is_some() && said.as_ref().is_some_and(|said| !said.is_beside);
        let foot = look.why.as_ref().filter(|_| is_covered && step.is_none());
        let foot = foot.map(|why| {
            let words = reason::words(
                why,
                look.by.as_ref(),
                &font,
                column,
                note_size,
                1.,
                window,
                cx,
            );
            reason::foot(words, column, text, cx)
                .opacity(why_opacity * presence)
                .into_any_element()
        });
        let said = said.filter(|_| !is_covered);
        // Its place is told before it comes, so that what stands there has gone by then.
        self.beside.extend(
            said.iter()
                .filter(|said| said.is_beside)
                .map(|said| said.bounds),
        );
        self.beside.extend(labels.iter().map(|(bounds, _)| *bounds));
        let said = said.filter(|_| why_opacity * presence > 0.);
        let reason = said.map(|said| {
            strokes.extend(said.ground);
            (said.element, said.bounds)
        });
        let words_at = in_place
            .iter()
            .flat_map(InPlace::bounds)
            .collect::<Vec<_>>();
        let words_lit = words_lit.min(words_left);
        let lit_formulas = in_place.as_ref().map_or_else(Vec::new, |words| {
            words.formulas(words_lit, column, note_size, inks.ink, cx)
        });
        let words = in_place.map(|words| words.lit(words_lit, scale, inks.ink));
        #[cfg(test)]
        {
            self.drawn.clone_from(&strokes);
            self.reason_at = reason.as_ref().map(|(_, bounds)| *bounds);
            let lit = words.iter().flat_map(|lit| &lit.words);
            self.lit_words = lit.map(|(words, _)| words.bounds).collect();
            self.lit_formulas = lit_formulas.iter().map(|(bounds, _)| *bounds).collect();
            self.named_at.clone_from(&label_places);
        }

        let mut kept_by = vec![to.bounds];
        kept_by.extend(from.map(|from| from.bounds));
        kept_by.extend(reason.as_ref().map(|(_, bounds)| *bounds));
        kept_by.extend(words_at);
        kept_by.extend(label_places);
        let is_open = self.leaving.is_none();
        let note = cx.weak_entity();
        let painting = canvas(
            |_, _, _| {},
            move |_, (), window, cx| {
                paint::paint(&strokes, window, cx);
                if !is_open {
                    return;
                }
                window.on_mouse_event({
                    let note = note.clone();
                    move |event: &MouseMoveEvent, phase, _, cx| {
                        if phase == DispatchPhase::Bubble {
                            note.update(cx, |note, cx| note.pointed(event.position, scale, cx))
                                .log_err();
                        }
                    }
                });
                // A click on a thing keeps the look, and one anywhere else sends it away.
                let found = note.clone();
                on_a_click_in_window(
                    note.entity_id(),
                    window,
                    move |position, _, cx| {
                        let thing = found.read_with(cx, |note, _| note.thing_at(position, scale));
                        match thing.ok()? {
                            Some(thing) => Some((Some(thing), true)),
                            None => (!kept_by.iter().any(|one| one.contains(&position)))
                                .then_some((None, false)),
                        }
                    },
                    move |thing, _, _, cx| {
                        note.update(cx, |note, cx| match thing {
                            Some(thing) => note.clicked(thing, cx),
                            None => {
                                note.dismiss(cx);
                            }
                        })
                        .log_err();
                    },
                );
            },
        )
        .size_full();
        let at = |bounds: Bounds<Pixels>| {
            div()
                .absolute()
                .left(bounds.left() - text.left())
                .top(bounds.top() - text.top())
                .w(bounds.size.width)
        };
        let over_page = div()
            .relative()
            .w(text.size.width)
            .h(text.size.height)
            .child(painting)
            .children(words.map(|lit| lit.painted().absolute().inset_0()))
            .children(
                lit_formulas
                    .into_iter()
                    .map(|(bounds, formula)| at(bounds).child(formula)),
            )
            .children(
                labels
                    .into_iter()
                    .map(|(bounds, label)| at(bounds).child(label)),
            )
            .children(reason.map(|(element, bounds)| at(bounds).child(element)));
        LayerElements {
            over_page: Some(over_page.into_any_element()),
            foot,
        }
    }
}

/// How far to the left and to the right the row above may reach where it comes down: as far as the
/// page is seen, but not into the number of the row.
pub(super) fn room_for(
    target: &FormulaOnPage,
    page: &TextOverlayContext,
    column: TextColumn,
    scale: f32,
) -> Range<f32> {
    let text = page.text_bounds;
    let right = if target.written.contains(r"\tag") {
        let em = target.picture.size.width / target.width_em;
        text.left() + column.left + column.width - em * NUMBER_EM
    } else {
        text.right()
    };
    text.left().as_f32() * scale..right.as_f32() * scale
}

pub(super) fn milliseconds(now: Instant, since: Instant) -> f32 {
    match now.checked_duration_since(since) {
        Some(gone) => gone.as_secs_f32() * 1000.,
        None => -since.duration_since(now).as_secs_f32() * 1000.,
    }
}

pub(super) fn colors(above_paper: gpui::Hsla, target_paper: gpui::Hsla, cx: &App) -> Colors {
    let theme = cx.theme().colors();
    Colors {
        ink: theme.editor_foreground,
        lit: theme.text_accent,
        above_paper,
        target_paper,
    }
}

pub(super) fn faded(strokes: Vec<Stroke>, presence: f32) -> impl Iterator<Item = Stroke> {
    strokes.into_iter().map(move |mut stroke| {
        let (Stroke::Fill { color, .. } | Stroke::Sign { color, .. } | Stroke::Line { color, .. }) =
            &mut stroke;
        color.a *= presence;
        stroke
    })
}
