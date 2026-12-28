//! What a held Space does with the things of a line: the study part of Suzuri asks for them, and says
//! which one is shown. Enter goes to a thing, and Escape comes back from it.

use std::{cell::Cell, ops::Range, path::Path, rc::Rc, sync::Arc, time::Duration};

use editor::{Bias, DisplayPoint, Editor, TextOverlayContext};
use gpui::{
    AnyElement, App, Bounds, Entity, EntityId, Global, Hsla, Pixels, Point, TaskExt as _,
    WeakEntity, Window, px,
};
use markdown_live_preview::{FormulaOnPage, formulas_on_page, page_in_sight, text_on_page};
use multi_buffer::{Anchor, MultiBufferOffset, MultiBufferSnapshot, ToOffset as _};
use pdf_viewer::PdfViewer;
use suzuri_study::Elsewhere;
use workspace::{OpenOptions, Workspace};

use super::{
    blocks::Kind,
    draw,
    pages::is_hidden,
    within::{Thing, WithinReach, redrawn},
};
use crate::{line::hidden_in_view, page::go_to};

/// The arrow keys move a page by so many lines.
const ARROW: f32 = 3.;
const ARROW_LASTS: Duration = Duration::from_millis(160);
/// How far beyond what is in sight a callout can be written that is seen.
const AROUND: usize = 4000;
/// A place that was gone to is that far down its page.
const ARRIVES: f32 = 0.22;

struct Things {
    reach: Entity<WithinReach>,
    editor: WeakEntity<Editor>,
    thing_at: Rc<Cell<Bounds<Pixels>>>,
}

/// A line of the note where it was drawn last.
#[derive(Clone, Copy, Debug)]
pub struct OnPage {
    pub bounds: Bounds<Pixels>,
    /// What is behind it.
    pub paper: Hsla,
    pub is_formula: bool,
}

impl OnPage {
    pub fn moved(mut self, by: Point<Pixels>) -> Self {
        self.bounds.origin += by;
        self
    }

    fn of(
        editor: &Entity<Editor>,
        formulas: &[FormulaOnPage],
        range: Range<Anchor>,
        snapshot: &MultiBufferSnapshot,
        cx: &App,
    ) -> Option<Self> {
        let (start, end) = (
            range.start.to_offset(snapshot),
            range.end.to_offset(snapshot),
        );
        let formula = formulas.iter().find(|formula| {
            formula.range.start.to_offset(snapshot) < end
                && start < formula.range.end.to_offset(snapshot)
        });
        if let Some(formula) = formula {
            return Some(Self {
                bounds: formula.picture,
                paper: formula.paper,
                is_formula: true,
            });
        }
        let rows = text_on_page(editor, &range, cx);
        let paper = rows.first()?.paper;
        let bounds = rows.iter().map(|row| row.words.bounds);
        Some(Self {
            bounds: bounds.reduce(|one, other| one.union(&other))?,
            paper,
            is_formula: false,
        })
    }
}

impl WithinReach {
    /// Where the line is that things were made ready for.
    pub(super) fn on_page(&self, cx: &App) -> Option<OnPage> {
        let editor = self.editor.upgrade()?;
        let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
        let formulas = formulas_on_page(&editor, cx);
        if self.redrawn()
            != self
                .drawn_at(self.line.as_ref()?.start, cx)
                .as_ref()
                .and_then(redrawn)
        {
            return None;
        }
        OnPage::of(&editor, &formulas, self.line.clone()?, &snapshot, cx)
    }

    /// The nearest line in sight that needs something, at most `reach` away from a height of the
    /// window.
    fn line_near(&self, y: Pixels, reach: Pixels, cx: &App) -> Option<Range<usize>> {
        let read = self.read()?;
        let editor = self.editor.upgrade()?;
        let seen = page_in_sight(&editor, cx)?;
        let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
        let formulas = formulas_on_page(&editor, cx);
        let drawn = editor.read(cx).drawn_text()?;
        let (rows, map) = (drawn.visible_rows(), drawn.snapshot());
        let offset = |point: DisplayPoint, bias| {
            let point = map.clip_point(point, bias);
            point.to_offset(map, bias).0
        };
        let first = offset(DisplayPoint::new(rows.start, 0), Bias::Left);
        let last = offset(DisplayPoint::new(rows.end, 0), Bias::Right);
        let in_sight = first.saturating_sub(AROUND)..last.saturating_add(AROUND);
        let all = &read.reach.blocks.all;
        let near = all.iter().enumerate().filter(|(_, block)| {
            matches!(block.kind, Kind::Text | Kind::Formula)
                && block.range.start < in_sight.end
                && in_sight.start < block.range.end
        });
        let near = near.filter_map(|(index, block)| {
            let anchors = snapshot.anchor_after(MultiBufferOffset(block.range.start))
                ..snapshot.anchor_before(MultiBufferOffset(block.range.end));
            let bounds = OnPage::of(&editor, &formulas, anchors, &snapshot, cx)?.bounds;
            if bounds.bottom() <= seen.top() || bounds.top() >= seen.bottom() {
                return None;
            }
            let away = (bounds.top() - y).max(y - bounds.bottom()).max(px(0.));
            (away <= reach).then_some((index, block, away))
        });
        let mut near = near.collect::<Vec<_>>();
        near.sort_by_key(|(_, _, away)| *away);
        let mut near = near.into_iter();
        let (_, block, _) = near.find(|(index, _, _)| read.reach.needs_something(*index))?;
        Some(block.range.clone())
    }
}

impl Elsewhere for Things {
    fn revision(&self, cx: &App) -> usize {
        self.reach.read(cx).revision()
    }

    fn line_near(&self, y: Pixels, reach: Pixels, cx: &App) -> Option<Range<usize>> {
        self.reach.read(cx).line_near(y, reach, cx)
    }

    fn prepare(&self, line: Option<usize>, window: &mut Window, cx: &mut App) {
        self.reach
            .update(cx, |reach, cx| reach.prepare(line, window, cx));
    }

    fn hold(&self, line: usize, cx: &mut App) -> usize {
        self.reach
            .update(cx, |reach, cx| reach.hold(line, cx).len())
    }

    fn show(&self, thing: Option<usize>, cx: &mut App) -> Duration {
        self.reach.update(cx, |reach, cx| reach.show(thing, cx))
    }

    fn drop_all(&self, cx: &mut App) {
        self.reach.update(cx, |reach, cx| reach.put_away(cx));
    }

    fn scroll(&self, direction: f32, cx: &mut App) {
        let line = markdown_live_preview::reading::measures::Measures::new(cx).line_height();
        self.reach.update(cx, |reach, cx| {
            reach.scroll_by(line * ARROW * direction, ARROW_LASTS, cx)
        });
    }

    fn bounds(&self, cx: &App) -> Option<Bounds<Pixels>> {
        Some(self.reach.read(cx).on_page(cx)?.bounds)
    }

    fn draw(
        &self,
        page: &TextOverlayContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        draw::draw(&self.reach, page, window, cx)
    }

    fn is_at(&self, position: Point<Pixels>) -> bool {
        self.thing_at.get().contains(&position)
    }

    fn go(&self, window: &mut Window, cx: &mut App) -> Option<Range<usize>> {
        let reach = self.reach.read(cx);
        let (path, place) = match reach.shown? {
            Thing::Question => {
                let question = reach.question.as_ref()?.range.clone();
                let hidden = hidden_in_view(&self.editor.upgrade()?, cx);
                return Some(question).filter(|question| !is_hidden(&hidden, question));
            }
            Thing::Book => {
                let book = reach.book.as_ref()?;
                (
                    book.path.clone(),
                    Place::Text(book.source.clone(), book.start),
                )
            }
            Thing::Sheet => {
                let sheet = reach.sheet(cx)?;
                let page = sheet.place.pieces.first()?.page;
                (sheet.path.clone(), Place::Page(page))
            }
        };
        let note = self.editor.upgrade()?;
        go_away(note, path, place, window, cx);
        None
    }
}

enum Place {
    /// What stands there, and where it stood when the file was read.
    Text(String, usize),
    Page(usize),
}

/// Goes to a place in another file.
fn go_away(note: Entity<Editor>, path: Arc<Path>, place: Place, window: &mut Window, cx: &mut App) {
    let Some(workspace) = note.read(cx).workspace() else {
        return;
    };
    let drawn = note.read(cx).drawn_text().map(|drawn| drawn.bounds());
    let opened = workspace.update(cx, |workspace, cx| {
        workspace.open_abs_path(path.to_path_buf(), OpenOptions::default(), window, cx)
    });
    window
        .spawn(cx, async move |cx| {
            let item = opened.await?;
            cx.update(|window, cx| {
                match place {
                    Place::Text(source, start) => {
                        if let Some(book) = item.downcast::<Editor>() {
                            let place = go_to(&book, &source, start, false, window, cx);
                            let y = drawn
                                .map_or(px(0.), |drawn| drawn.top() + drawn.size.height * ARRIVES);
                            book.update(cx, |book, cx| {
                                book.scroll_text_to_window_y(place.start, y, cx)
                            });
                        }
                    }
                    Place::Page(page) => {
                        if let Some(sheet) = item.downcast::<PdfViewer>() {
                            sheet.update(cx, |sheet, cx| sheet.show_page(page, cx));
                        }
                    }
                }
                window.focus(&item.item_focus_handle(cx), cx);
                cx.set_global(Away {
                    note: note.downgrade(),
                    there: item.item_id(),
                    workspace: workspace.downgrade(),
                });
            })?;
            anyhow::Ok(())
        })
        .detach_and_log_err(cx);
}

/// Somebody went from a note to what a line of it needs, and has only looked around there since.
struct Away {
    note: WeakEntity<Editor>,
    there: EntityId,
    workspace: WeakEntity<Workspace>,
}

impl Global for Away {}

impl Away {
    /// Returns false if it is not there any more that somebody is.
    fn come_back(self, window: &mut Window, cx: &mut App) -> bool {
        let (Some(note), Some(workspace)) = (self.note.upgrade(), self.workspace.upgrade()) else {
            return false;
        };
        let there = workspace.read(cx).active_item(cx);
        let is_there = there.is_some_and(|there| {
            there.item_id() == self.there
                && there.item_focus_handle(cx).contains_focused(window, cx)
        });
        is_there
            && workspace.update(cx, |workspace, cx| {
                workspace.activate_item(&note, true, true, window, cx)
            })
    }
}

/// What was opened last, to look into.
#[cfg(test)]
pub(super) struct Last(pub(super) Entity<WithinReach>);

#[cfg(test)]
impl Global for Last {}

pub(crate) fn init(cx: &mut App) {
    suzuri_study::look_elsewhere(cx, |editor, cx| {
        let reach = WithinReach::new(editor, cx)?;
        #[cfg(test)]
        cx.set_global(Last(reach.clone()));
        let things = Things {
            thing_at: reach.read(cx).thing_at.clone(),
            editor: editor.downgrade(),
            reach,
        };
        Some(Rc::new(things))
    });
    cx.intercept_keystrokes(|event, window, cx| {
        const LOOKS_AROUND: [&str; 8] = [
            "up", "down", "left", "right", "pageup", "pagedown", "home", "end",
        ];
        let key = event.keystroke.key.as_str();
        if !cx.has_global::<Away>() || LOOKS_AROUND.contains(&key) {
            return;
        }
        let away = cx.remove_global::<Away>();
        if key == "escape" && !event.keystroke.modifiers.modified() && away.come_back(window, cx) {
            cx.stop_propagation();
        }
    })
    .detach();
}
