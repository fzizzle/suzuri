//! Draws two strokes beside a paragraph of which there are two versions, and both of them in the
//! page once they are asked for. The keys for that are there only as long.

use std::{
    any::{Any, TypeId},
    cell::{Cell, RefCell},
    rc::Rc,
};

use editor::{Addon, Editor, SelectionEffects, TextOverlayContext, scroll::Autoscroll};
use gpui::{
    App, Context, DispatchPhase, Div, Entity, EntityId, Focusable as _, FontStyle, KeyContext,
    Pixels, SharedString, Subscription, Window, px,
};
use markdown_live_preview::{
    FootHeight, LayerElements, PageLayer, TextColumn, covered_from, foot_below_line,
    is_partly_off_page, line_cut_at, on_a_click, reading::is_reading, text_column,
};
use multi_buffer::MultiBufferOffset;
use text::{ToOffset as _, ToPoint as _};
use ui::prelude::*;

use super::{
    spread::{Spread, whose},
    strokes::{Line, WIDTH, WORDS_SCALE, bounds_on_page, distance, inset, stroke_x},
    two_versions::{Keep, Look, Show, Switch, TwoVersions, Which},
};

const KEY_CONTEXT: &str = "SuzuriTwoVersions";
/// Between the two strokes.
pub(super) const APART: Pixels = px(4.);
/// Around the strokes, for the pointer.
const AROUND: Pixels = px(5.);
/// Of the height of the page. So near to its middle a paragraph is what the reader is at.
const IN_THE_MIDDLE: f32 = 0.25;

/// What was drawn last.
#[cfg(test)]
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct DrawnVersions {
    pub strokes: usize,
    /// The one from here, the other one, and which of them is lit.
    pub look: Option<(String, String, Which)>,
    pub said: Option<String>,
}

#[cfg(test)]
thread_local! {
    pub(super) static ASKED: RefCell<DrawnVersions> = RefCell::default();
}

/// There as long as something is asked about the note.
pub(super) struct DoubleStrokes {
    versions: Entity<TwoVersions>,
    editor: EntityId,
    sight: Rc<Sight>,
    spread: Rc<Spread>,
    /// Of the line at the foot of the page.
    foot_height: FootHeight,
    _subscriptions: [Subscription; 3],
}

/// Which of the questions the reader sees, by their number.
#[derive(Default)]
struct Sight {
    /// The nearest to the line that is written or read comes first.
    visible: RefCell<Vec<usize>>,
    /// The one that the reader is at.
    at: Cell<Option<usize>>,
    /// It was put off since the reader came to it.
    put_off: Cell<Option<usize>>,
    /// Page Down turns the page by the same action as Space, and always does.
    is_space: Cell<bool>,
}

/// The keys belong to the two versions while they are shown.
struct Keys(Entity<TwoVersions>, EntityId);

fn look_in(versions: &Entity<TwoVersions>, editor: EntityId, cx: &App) -> Option<Look> {
    let (_, look) = versions.read(cx).look()?;
    (look.editor == editor).then_some(look)
}

/// The questions that wait for nothing. One about a paragraph under the reader's sheet comes when
/// the paragraph does: its other version would say what is there.
fn uncovered(versions: &Entity<TwoVersions>, editor: &Editor, cx: &mut App) -> Vec<usize> {
    let covered = covered_from(editor, cx);
    let versions = versions.read(cx);
    let Some(text) = versions.text(cx) else {
        return Vec::new();
    };
    let open = versions.open().iter();
    open.filter(|open| covered.is_none_or(|from| open.range.end.to_point(&text) <= from))
        .map(|open| open.id)
        .collect()
}

impl Addon for Keys {
    fn extend_key_context(&self, context: &mut KeyContext, cx: &App) {
        if look_in(&self.0, self.1, cx).is_some() {
            context.add(KEY_CONTEXT);
        }
    }

    fn to_any(&self) -> &dyn Any {
        self
    }
}

impl DoubleStrokes {
    pub(super) fn new(
        versions: Entity<TwoVersions>,
        editor: &mut Editor,
        cx: &mut Context<Editor>,
    ) -> Self {
        let id = cx.entity_id();
        let sight = Rc::new(Sight::default());
        editor.register_addon(Keys(versions.clone(), id));
        let last_key = cx.intercept_keystrokes({
            let sight = sight.clone();
            move |event, _, _| sight.is_space.set(event.keystroke.key == "space")
        });
        let spread = Rc::new(Spread::new(versions.clone(), cx));
        spread.follow(editor, cx);
        let follows = cx.observe(&versions, {
            let spread = spread.clone();
            move |editor, _, cx| spread.follow(editor, cx)
        });
        let weak_editor = cx.weak_entity();
        let actions = editor.register_action_renderer({
            let (versions, sight, spread) = (versions.clone(), sight.clone(), spread.clone());
            move |editor, window, cx| {
                if is_partly_off_page(editor) || uncovered(&versions, editor, cx).is_empty() {
                    return;
                }
                let is_page = is_reading(editor);
                let on = |action: TypeId,
                          window: &mut Window,
                          act: Box<dyn Fn(&mut Window, &mut App)>| {
                    window.on_action(action, move |_, phase, window, cx| {
                        if phase == DispatchPhase::Bubble {
                            act(window, cx);
                        }
                    });
                };
                if look_in(&versions, id, cx).is_some() {
                    let of = versions.clone();
                    let switch =
                        move |_: &mut Window, cx: &mut App| of.update(cx, TwoVersions::switch);
                    on(TypeId::of::<Switch>(), window, Box::new(switch));
                    let of = versions.clone();
                    let keep = move |_: &mut Window, cx: &mut App| of.update(cx, TwoVersions::keep);
                    on(TypeId::of::<Keep>(), window, Box::new(keep));
                }
                let (of, seen, weak_editor) =
                    (versions.clone(), sight.clone(), weak_editor.clone());
                let show = move |window: &mut Window, cx: &mut App| {
                    if let Some(editor) = weak_editor.upgrade() {
                        show_nearest(&of, &seen, &editor, window, cx);
                    }
                };
                on(TypeId::of::<Show>(), window, Box::new(show));
                let (versions, sight) = (versions.clone(), sight.clone());
                let turns = spread.clone();
                let page_down = TypeId::of::<editor::actions::MovePageDown>();
                window.on_action(page_down, move |_, phase, _, cx| {
                    // Before the page is turned.
                    if phase != DispatchPhase::Capture {
                        // Or the editor under this never hears of the key.
                        cx.propagate();
                        return;
                    }
                    let is_space = is_page && sight.is_space.get();
                    if is_space && sight.space(&versions, id, cx) {
                        cx.stop_propagation();
                    } else if turns.is_open(cx) {
                        turns.turn_page(true, cx);
                        cx.stop_propagation();
                    }
                });
                let turns = spread.clone();
                let page_up = TypeId::of::<editor::actions::MovePageUp>();
                window.on_action(page_up, move |_, phase, _, cx| {
                    if phase != DispatchPhase::Capture {
                        cx.propagate();
                        return;
                    }
                    if turns.is_open(cx) {
                        turns.turn_page(false, cx);
                        cx.stop_propagation();
                    }
                });
            }
        });
        Self {
            versions,
            editor: id,
            sight,
            spread,
            foot_height: FootHeight::default(),
            _subscriptions: [last_key, actions, follows],
        }
    }

    /// The bounds of each that is in sight, from the top of the page.
    fn strokes(
        &self,
        page: &TextOverlayContext,
        editor: &Entity<Editor>,
        uncovered: &[usize],
        cx: &App,
    ) -> Vec<(usize, Pixels, Pixels)> {
        let versions = self.versions.read(cx);
        let (Some(text), Some(line)) = (versions.text(cx), Line::of(editor, page, cx)) else {
            return Vec::new();
        };
        let y = line.y(page);
        let mut seen = Vec::new();
        let shown = versions.open().iter();
        for open in shown.filter(|open| uncovered.contains(&open.id)) {
            let range = open.range.start.to_offset(&text)..open.range.end.to_offset(&text);
            if let Some(bounds) = bounds_on_page(range, editor, cx) {
                seen.push((open.id, bounds));
            }
        }
        let near = page.text_bounds.size.height * IN_THE_MIDDLE;
        let mut nearest = seen
            .iter()
            .map(|(id, bounds)| (*id, distance(bounds, y)))
            .collect::<Vec<_>>();
        nearest.sort_by_key(|(_, distance)| *distance);
        let at = nearest.first().filter(|(_, distance)| *distance <= near);
        let at = at.map(|(id, _)| *id);
        self.sight.at.set(at);
        if self.sight.put_off.get() != at {
            self.sight.put_off.set(None);
        }
        let nearest = nearest.into_iter().map(|(id, _)| id);
        self.sight.visible.replace(nearest.collect());
        let top = page.text_bounds.top();
        seen.into_iter()
            .map(|(id, bounds)| {
                let inset = inset(&bounds);
                (
                    id,
                    bounds.top() + inset - top,
                    bounds.size.height - inset * 2.,
                )
            })
            .collect()
    }
}

impl Sight {
    /// Resolves to whether the page stays as it is.
    fn space(&self, versions: &Entity<TwoVersions>, editor: EntityId, cx: &mut App) -> bool {
        if self.put_away(versions, editor, cx) {
            return true;
        }
        let at = self.at.get().filter(|at| self.put_off.get() != Some(*at));
        if let Some(at) = at {
            versions.update(cx, |versions, cx| versions.open_look(at, editor, cx));
        }
        at.is_some()
    }

    fn put_away(&self, versions: &Entity<TwoVersions>, editor: EntityId, cx: &mut App) -> bool {
        let look = look_in(versions, editor, cx);
        if let Some(look) = look {
            self.put_off.set(Some(look.id));
            versions.update(cx, |versions, cx| versions.close_look(cx));
        }
        look.is_some()
    }
}

/// Or the first one, if none is in sight.
fn show_nearest(
    versions: &Entity<TwoVersions>,
    sight: &Sight,
    editor: &Entity<Editor>,
    window: &mut Window,
    cx: &mut App,
) {
    let visible = sight.visible.borrow().first().copied();
    let uncovered = editor.update(cx, |editor, cx| uncovered(versions, editor, cx));
    let id = visible.or_else(|| uncovered.first().copied());
    let Some(id) = id else {
        return;
    };
    let place = {
        let versions = versions.read(cx);
        let open = versions.open().iter().find(|open| open.id == id);
        open.zip(versions.text(cx))
            .map(|(open, text)| MultiBufferOffset(open.range.start.to_offset(&text)))
    };
    if visible.is_none()
        && let Some(place) = place
    {
        editor.update(cx, |editor, cx| {
            let effects = SelectionEffects::scroll(Autoscroll::center());
            editor.change_selections(effects, window, cx, |selections| {
                selections.select_ranges([place..place])
            })
        });
    }
    let editor = editor.entity_id();
    versions.update(cx, |versions, cx| versions.open_look(id, editor, cx));
}

/// One quiet line, as wide as the note's own text.
fn at_the_foot(said: SharedString, column: TextColumn, cx: &App) -> Div {
    let colors = cx.theme().colors();
    let mut font = column.font(cx);
    font.style = FontStyle::Italic;
    h_flex()
        .w_full()
        .bg(colors.editor_background)
        .pl(column.left)
        .pt_2()
        .pb_4()
        .child(
            div()
                .w(column.width)
                .font(font)
                .text_size((column.text_size(cx) * WORDS_SCALE).max(px(12.)))
                .text_color(colors.text_muted)
                .child(said),
        )
}

impl PageLayer for DoubleStrokes {
    fn draw(
        &self,
        page: &TextOverlayContext,
        editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut App,
    ) -> LayerElements {
        // The other version of a part that is kept from the reader would say what it is.
        let is_kept_from_view = is_partly_off_page(editor.read(cx));
        let uncovered = editor.update(cx, |editor, cx| uncovered(&self.versions, editor, cx));
        let look = look_in(&self.versions, self.editor, cx);
        let is_look_covered = look.is_some_and(|look| !uncovered.contains(&look.id));
        if look.is_some() && (is_kept_from_view || is_look_covered) {
            let versions = self.versions.clone();
            cx.defer(move |cx| versions.update(cx, TwoVersions::close_look));
            self.spread.put_away_later(cx);
        }
        if is_kept_from_view {
            self.sight.visible.take();
            self.sight.at.set(None);
            self.spread.put_away_later(cx);
            #[cfg(test)]
            ASKED.take();
            return LayerElements::default();
        }
        let spread = match is_look_covered {
            true => None,
            false => self.spread.draw(page, editor, window, cx),
        };
        let strokes = self.strokes(page, editor, &uncovered, cx);
        let versions = self.versions.read(cx);
        let look = versions
            .look()
            .filter(|(_, look)| look.editor == self.editor && !is_look_covered)
            .and_then(|(open, look)| Some((open, versions.here(open, cx)?, look.which)));
        let said = versions.said(is_reading(editor.read(cx)));
        #[cfg(test)]
        ASKED.set(DrawnVersions {
            strokes: strokes.len(),
            look: look
                .as_ref()
                .map(|(open, here, which)| (here.clone(), open.question.theirs.clone(), *which)),
            said: said.as_ref().map(|said| said.to_string()),
        });
        let column = text_column(page, editor, window, cx);
        let is_lent = self.spread.is_lent(editor.read(cx), cx);
        let foot = match look {
            // The keys that it names are somebody else's for now.
            Some(_) if is_lent => None,
            Some((open, _, which)) => {
                let keys = "Tab: the other one. Enter: keep it. Esc: not now.";
                // Where the margin has no room for it, the foot says whose version is lit.
                let has_names = spread.as_ref().is_some_and(|spread| spread.has_names);
                let line = match which {
                    _ if has_names => keys.to_string(),
                    Which::Here => format!("Here. {keys}"),
                    Which::Elsewhere => {
                        let whose = whose(open.question.written);
                        format!("{}. {keys}", ui::utils::capitalize(&whose))
                    }
                };
                let foot = at_the_foot(line.into(), column, cx);
                Some(foot.debug_selector(|| "suzuri-two-versions".into()))
            }
            None => said.map(|said| {
                at_the_foot(said, column, cx).debug_selector(|| "suzuri-which-stays".into())
            }),
        };
        let foot = foot.map(|foot| {
            let top = page.text_bounds.bottom() - self.foot_height.get();
            let room = match self.spread.line_cut_at(top) {
                Some(of_other) => of_other,
                None => line_cut_at(editor, top, cx),
            };
            foot_below_line(foot.into_any_element(), self.foot_height.clone(), room, cx)
        });

        let ink = cx.theme().colors().editor_foreground;
        let left = stroke_x(page) - page.text_bounds.left() - APART;
        let mut over_page = div().size_full().relative();
        // They come apart there, one to each version.
        let apart = spread.as_ref().and_then(|spread| spread.id);
        for (id, top, height) in strokes {
            if apart == Some(id) {
                continue;
            }
            let stroke = |x| div().absolute().left(x).w(WIDTH).h_full().bg(ink);
            let (versions, editor) = (self.versions.clone(), editor.clone());
            over_page = over_page.child(
                div()
                    .debug_selector(|| "suzuri-double-stroke".into())
                    .absolute()
                    .left(left - AROUND)
                    .top(top)
                    .w(APART + WIDTH + AROUND * 2.)
                    .h(height)
                    .occlude()
                    .cursor_pointer()
                    .child(stroke(AROUND))
                    .child(stroke(AROUND + APART))
                    .id(("suzuri-double-stroke", f32::from(top).to_bits()))
                    .on_click(on_a_click(move |_, window, cx| {
                        window.focus(&editor.focus_handle(cx), cx);
                        let editor = editor.entity_id();
                        versions.update(cx, |versions, cx| versions.open_look(id, editor, cx));
                    })),
            );
        }
        let over_page = over_page.children(spread.map(|spread| spread.element));
        LayerElements {
            over_page: Some(over_page.into_any_element()),
            foot,
        }
    }

    fn dismiss(&self, _: &mut Window, cx: &mut App) -> bool {
        self.sight.put_away(&self.versions, self.editor, cx)
    }
}
