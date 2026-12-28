//! Reads and selects figures for a look. Interaction stays in look.rs.

use super::*;

/// A figure that is read when first it is in sight of a look, and kept while the note stays as it
/// is. It is read again when a look opens on it after the file was saved anew.
pub(super) struct Reading {
    /// `None` until it is read, or when it cannot be.
    pub(super) figure: Option<Arc<Figure>>,
    /// When the file that was read had last been changed.
    pub(super) changed: Option<SystemTime>,
    pub(super) _task: Task<()>,
}

/// The figure that the names of a row speak of.
pub(super) struct Shown {
    pub(super) figure: Arc<Figure>,
    /// In whole pixels of the screen.
    pub(super) picture: Bounds<f32>,
    /// What tells its pictures from those of another reading of it.
    pub(super) name: String,
}

/// Of the figures in sight, the one that has most of the parts `ids` speak of, and of those
/// with as many the one nearest to `row`.
pub(super) fn figure_shown(
    figures: &HashMap<Arc<Path>, Reading>,
    editor: &Entity<Editor>,
    ids: &HashMap<usize, String>,
    row: Bounds<Pixels>,
    scale: f32,
    cx: &App,
) -> Option<Shown> {
    if ids.is_empty() {
        return None;
    }
    figures_on_page(editor, cx)
        .into_iter()
        .filter(|figure| figure.seen.intersects(&figure.picture))
        .filter_map(|figure| {
            let read = figures.get(&figure.file)?.figure.clone()?;
            let parts = ids.values().filter(|id| read.parts.contains_key(*id));
            let count = parts.count();
            let away = (figure.picture.center().y - row.center().y).abs();
            (count > 0).then_some((count, away, figure, read))
        })
        .max_by(|a, b| a.0.cmp(&b.0).then(b.1.as_f32().total_cmp(&a.1.as_f32())))
        .map(|(_, _, shown, figure)| {
            let at = |value: Pixels| (value.as_f32() * scale).round();
            Shown {
                name: format!(
                    "study-figure:{}:{:p}",
                    shown.file.display(),
                    Arc::as_ptr(&figure)
                ),
                figure,
                picture: Bounds::from_corners(
                    point(at(shown.picture.left()), at(shown.picture.top())),
                    point(at(shown.picture.right()), at(shown.picture.bottom())),
                ),
            }
        })
}

impl NoteStudy {
    /// Reads the figures in sight that have not been read, or were saved since, away from the
    /// page's thread. What was read before is shown until then.
    pub(super) fn read_figures(
        &mut self,
        study: &Study,
        editor: &Entity<Editor>,
        cx: &mut Context<Self>,
    ) {
        let Some(file_system) = editor
            .read(cx)
            .project()
            .map(|project| project.read(cx).fs().clone())
        else {
            return;
        };
        let ids = study
            .names
            .iter()
            .filter_map(|name| name.fig.clone())
            .collect::<Vec<_>>();
        // A lit part is painted in one colour, so another theme needs no new reading.
        let page = page_colors(cx);
        for figure in figures_on_page(editor, cx) {
            if !figure.seen.intersects(&figure.picture) {
                continue;
            }
            let reading = self
                .figures
                .entry(figure.file.clone())
                .or_insert_with(|| Reading {
                    figure: None,
                    changed: None,
                    _task: Task::ready(()),
                });
            let last = reading.changed;
            let read = cx.background_spawn({
                let (file, ids, file_system) =
                    (figure.file.clone(), ids.clone(), file_system.clone());
                async move {
                    let metadata = file_system.metadata(&file).await.ok()??;
                    let changed = metadata.mtime.timestamp_for_user();
                    if last == Some(changed) {
                        return None;
                    }
                    let text = file_system.load(&file).await.ok()?;
                    Some((changed, Arc::new(figure::read(&text, &ids, &page))))
                }
            });
            let file = figure.file;
            reading._task = cx.spawn(async move |note, cx| {
                let Some((changed, read)) = read.await else {
                    return;
                };
                note.update(cx, |note, cx| {
                    if let Some(reading) = note.figures.get_mut(&file) {
                        reading.figure = Some(read);
                        reading.changed = Some(changed);
                        note.redraw(cx);
                    }
                })
                .ok();
            });
        }
    }
}

/// The part of the figure that the thing which is meant speaks of, drawn over the figure, and what
/// the figure says of it.
pub(super) fn light_figure(
    shown: &Shown,
    laid: &Laid,
    light: Light,
    part_ids: &HashMap<usize, String>,
    words: &HashMap<usize, Words>,
    inks: Inks,
    column: TextColumn,
    font: &Font,
    size: Pixels,
    presence: f32,
    scale: f32,
    window: &mut Window,
    cx: &mut App,
) -> (Vec<Stroke>, Option<(Bounds<Pixels>, Div)>) {
    let lit = ids_of(laid, part_ids, light.lit);
    let before = ids_of(laid, part_ids, light.before);
    let going = before.iter().filter(|id| !lit.contains(id));
    // A part that goes out keeps the colour it had.
    let color = laid.colour_of(light.lit, inks);
    let had = laid.colour_of(light.before, inks);
    let strokes = lit
        .iter()
        .map(|id| {
            if before.contains(id) {
                (id, mix(had, color, light.turned), 1.)
            } else {
                (id, color, light.turned)
            }
        })
        .chain(going.map(|id| (id, had, 1. - light.turned)))
        .filter_map(|(id, color, strength)| {
            let part = shown.figure.parts.get(*id)?;
            (strength > 0.).then(|| Stroke::Sign {
                sprite: Sprite {
                    name: format!("{}:{id}", shown.name).into(),
                    data: part.picture.clone(),
                    place: shown.picture,
                },
                offset: point(0., 0.),
                scale: 1.,
                color: color.opacity(strength),
            })
        })
        .collect();

    let said = light.lit.and_then(|thing| laid.parts.things.get(thing));
    let said = said.and_then(|thing| {
        let (at, anchor) = lit
            .iter()
            .find_map(|id| shown.figure.parts.get(*id)?.said)?;
        let words = words.get(&thing.entry)?;
        let element = names::said(
            words,
            thing.is_term,
            font,
            size * 0.88,
            column,
            color,
            window,
            cx,
        )?;
        let element = element.opacity(light.turned * presence);
        let extent = names::measure(element, None, window, cx);
        let element = names::said(
            words,
            thing.is_term,
            font,
            size * 0.88,
            column,
            color,
            window,
            cx,
        )?
        .opacity(light.turned * presence);
        let back = match anchor {
            Anchor::Start => 0.,
            Anchor::Middle => 0.5,
            Anchor::End => 1.,
        };
        let picture = shown.picture;
        let origin = point(
            px((picture.left() + at.x * picture.size.width) / scale) - extent.width * back,
            px((picture.top() + at.y * picture.size.height) / scale) - extent.height / 2.,
        );
        Some((Bounds::new(origin, extent), element))
    });
    (strokes, said)
}

/// The parts of the figure that are there for a thing, in shares of the figure.
pub(super) fn ids_of<'a>(
    laid: &Laid,
    part_ids: &'a HashMap<usize, String>,
    thing: Option<usize>,
) -> Vec<&'a String> {
    let Some(thing) = thing.and_then(|thing| laid.parts.things.get(thing)) else {
        return Vec::new();
    };
    // A term without a part of its own has those of the signs in it.
    match part_ids.get(&thing.entry) {
        Some(id) => vec![id],
        None => thing
            .labels
            .iter()
            .filter_map(|&label| part_ids.get(&laid.parts.labels.get(label)?.entry))
            .collect(),
    }
}

/// Where the mouse can mean a thing on the figure, the smallest first. A part means a term before
/// one of its signs.
pub(super) fn figure_targets(
    shown: &Shown,
    laid: &Laid,
    part_ids: &HashMap<usize, String>,
    margin: f32,
) -> Vec<(Bounds<f32>, usize)> {
    let mut targets = Vec::new();
    for id in part_ids.values() {
        let Some(part) = shown.figure.parts.get(id) else {
            continue;
        };
        let things = &laid.parts.things;
        let means = |term: bool| {
            (0..things.len()).find(|&thing| {
                things[thing].is_term == term && ids_of(laid, part_ids, Some(thing)).contains(&id)
            })
        };
        let Some(thing) = means(true).or_else(|| means(false)) else {
            continue;
        };
        let picture = shown.picture;
        targets.extend(part.touch.iter().map(|share| {
            let bounds = Bounds::new(
                point(
                    picture.left() + share.origin.x * picture.size.width,
                    picture.top() + share.origin.y * picture.size.height,
                ),
                size(
                    share.size.width * picture.size.width,
                    share.size.height * picture.size.height,
                ),
            );
            (bounds.dilate(margin), thing)
        }));
    }
    targets.sort_by(|a, b| {
        let area = |bounds: &Bounds<f32>| bounds.size.width * bounds.size.height;
        area(&a.0).total_cmp(&area(&b.0))
    });
    targets
}
