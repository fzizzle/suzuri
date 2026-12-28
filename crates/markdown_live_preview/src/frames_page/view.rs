//! A diagram where it stands in a note: the drawing, the row under it with the
//! slider, and what the mouse and the keys do to them. Or the quiet line that
//! stands for a page without drawings to move through.
//!
//! Which setting is chosen is known only here. It is never written to the note,
//! and another place with the same page has its own.

use std::{
    ops::Range,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, anyhow};
use editor::{
    Editor, EditorEvent,
    actions::{Copy, Cut, Paste},
};
use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, DispatchPhase, Entity, EntityId, FocusHandle,
    Focusable as _, Hitbox, HitboxBehavior, Image, ImageFormat, Keystroke, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Point, SharedString, Subscription, SvgRenderer,
    Task, WeakEntity, Window, canvas, point, px, size,
};
use multi_buffer::Anchor;
use ui::{ContextMenu, prelude::*};
use util::ResultExt as _;
use workspace::notifications::DetachAndPromptErr as _;

use super::{
    autoplay::Sight,
    block::{self, NoteDiagrams, Way},
    diagram::Diagram,
    drawing::{DiagramPainter, Surroundings, height_at},
    playing::Playing,
    reading::drawing_as_written,
    slider::{Part, ROW_HEIGHT, RowState, SliderRow},
    speed::Speeds,
    store::{DiagramState, ShownPage, load_page},
    wish::PageWish,
};
use crate::{
    PageClick as _,
    callout_block::{note_editor, range_in_note},
    note_menu::WaysOn,
    reading::{
        is_read,
        page::{self, Look},
    },
};

/// A hand that shakes while it presses is not dragging yet.
const DRAG_THRESHOLD: f32 = 4.;
pub(super) const GLIDE: Duration = Duration::from_millis(120);
const GLIDE_TO_START: Duration = Duration::from_millis(260);
const LONG_STEP: isize = 10;

/// What is shown at a place in a note.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PageTarget {
    File(PathBuf),
    Web(String),
}

/// The place on the slider, which can be on its way to another.
#[derive(Clone, Copy)]
pub(super) struct Motion {
    from: f32,
    to: f32,
    began: Instant,
    duration: Duration,
}

impl Motion {
    pub(super) fn resting(position: f32, now: Instant) -> Self {
        Self {
            from: position,
            to: position,
            began: now,
            duration: Duration::ZERO,
        }
    }

    fn is_over(&self, now: Instant) -> bool {
        now.duration_since(self.began) >= self.duration
    }

    fn position(&self, now: Instant) -> f32 {
        if self.is_over(now) {
            return self.to;
        }
        let part = now.duration_since(self.began).as_secs_f32() / self.duration.as_secs_f32();
        self.from + (self.to - self.from) * (1. - (1. - part).powi(3))
    }
}

/// A setting other than the start. Its value finds it again when the page has
/// changed.
struct Chosen {
    setting: usize,
    value: SharedString,
}

pub(super) struct Drag {
    /// Where the pointer went down on the picture, and the place on the slider
    /// it was at. `None` on the slider, where the dot is under the pointer.
    picture: Option<(Pixels, f32)>,
    /// The pointer has moved far enough.
    is_live: bool,
}

/// What a diagram needs only while it is in sight.
pub(super) struct Shown {
    page: ShownPage,
    painter: DiagramPainter,
    pub(super) slider: SliderRow,
    /// The element that ends this once it is not drawn anymore.
    element: EntityId,
    _changes: Subscription,
}

pub(crate) struct DiagramView {
    target: PageTarget,
    /// The page is shown instead of the picture beside it.
    replaces_picture: bool,
    pub(super) diagrams: WeakEntity<NoteDiagrams>,
    /// The editor that draws it, which may be that of a callout, and its lines
    /// there.
    pub(super) editor: WeakEntity<Editor>,
    range: Range<Anchor>,
    /// The editor of the note, which outlives that of a callout.
    note: WeakEntity<Editor>,
    pub(super) focus_handle: FocusHandle,
    chosen: Option<Chosen>,
    pub(super) motion: Motion,
    pub(super) playing: Option<Playing>,
    pub(super) speeds: Speeds,
    pub(super) wish: PageWish,
    pub(super) sight: Sight,
    /// The reader has moved it or stopped it.
    pub(super) is_handled: bool,
    pub(super) drag: Option<Drag>,
    pressed: Option<(Part, Point<Pixels>)>,
    pub(super) shown: Option<Shown>,
    /// How wide the drawing was when it was last painted.
    width: Pixels,
    /// Where the cursor was in its line when it stepped onto the diagram, as a
    /// distance from the left side of the text.
    column: Option<Pixels>,
    /// Take the keys and give them back. Only while it has the focus.
    holding: Option<[Subscription; 2]>,
    /// The reader has gone back to the text from here.
    is_left: bool,
    _focus: [Subscription; 2],
}

/// Lives as long as the element it was made for is drawn.
pub(crate) struct InSight;

impl InSight {
    pub(crate) fn new(view: &Entity<DiagramView>, cx: &mut Context<Self>) -> Self {
        let element = cx.entity_id();
        let view = view.downgrade();
        cx.on_release(move |_, cx| {
            view.update(cx, |view, cx| {
                if view.shown.as_ref().map(|shown| shown.element) == Some(element) {
                    view.shown = None;
                    if let Some(playing) = &mut view.playing {
                        playing.wait();
                    }
                    view.lose_sight(cx);
                    view.leave_undrawn(cx);
                }
            })
            // The note was closed.
            .ok();
        })
        .detach();
        Self
    }
}

impl DiagramView {
    pub(crate) fn new(
        target: PageTarget,
        replaces_picture: bool,
        wish: PageWish,
        editor: WeakEntity<Editor>,
        range: Range<Anchor>,
        diagrams: WeakEntity<NoteDiagrams>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        let blur = cx.on_blur(&focus_handle, window, |this, _, cx| {
            this.holding = None;
            cx.notify();
        });
        // A window that is active again gives the focus back, and so does the
        // editor after a dialog. The editor may still do so when the reader has
        // gone on to the text since.
        let focus = cx.on_focus(&focus_handle, window, |this, window, cx| {
            if this.is_left {
                if let Some(note) = note_editor(&this.editor, cx).upgrade() {
                    window.focus(&note.focus_handle(cx), cx);
                }
            } else if this.holding.is_none() {
                this.hold_keys(window, cx);
            }
        });
        Self {
            target,
            replaces_picture,
            diagrams,
            note: note_editor(&editor, cx),
            editor,
            range,
            focus_handle,
            chosen: None,
            motion: Motion::resting(0., cx.background_executor().now()),
            playing: None,
            speeds: Speeds::in_line(wish.speed),
            wish,
            sight: Sight::default(),
            is_handled: false,
            drag: None,
            pressed: None,
            shown: None,
            width: Pixels::ZERO,
            column: None,
            holding: None,
            is_left: false,
            _focus: [focus, blur],
        }
    }

    /// The editor of a callout is made anew when the callout comes back into
    /// sight.
    pub(crate) fn move_to(&mut self, editor: WeakEntity<Editor>, range: Range<Anchor>) {
        self.editor = editor;
        self.range = range;
    }

    pub(crate) fn come_into_sight(&mut self, element: EntityId, cx: &mut Context<Self>) {
        if let Some(shown) = &mut self.shown {
            shown.element = element;
            return;
        }
        let PageTarget::File(path) = &self.target else {
            return;
        };
        let store = self
            .diagrams
            .update(cx, |diagrams, cx| diagrams.store(cx))
            .ok()
            .flatten();
        let Some(store) = store else {
            return;
        };
        let page = store.update(cx, |store, cx| store.show(path, cx));
        let changes = cx.observe(page.page(), |this, _, cx| this.page_changed(cx));
        self.shown = Some(Shown {
            page,
            painter: DiagramPainter::default(),
            slider: SliderRow::default(),
            element,
            _changes: changes,
        });
        self.settle(cx);
    }

    fn page_changed(&mut self, cx: &mut Context<Self>) {
        self.settle(cx);
        cx.notify();
        let is_unusable = self.shown.as_ref().is_some_and(|shown| {
            matches!(shown.page.page().read(cx).state(), DiagramState::Unusable)
        });
        if is_unusable {
            self.lose_sight(cx);
        }
        if is_unusable
            && self.replaces_picture
            && let PageTarget::File(page) = &self.target
        {
            self.diagrams
                .update(cx, |diagrams, cx| diagrams.show_picture_again(page, cx))
                .log_err();
        }
        // Its height may be another one now, which is the editor's to give.
        self.editor
            .update(cx, |_, cx| cx.notify())
            // The callout has gone out of sight.
            .ok();
    }

    pub(super) fn diagram<'a>(&self, cx: &'a App) -> Option<&'a std::sync::Arc<Diagram>> {
        match self.shown.as_ref()?.page.page().read(cx).state() {
            DiagramState::Ready(diagram) => Some(diagram),
            DiagramState::Reading | DiagramState::Unusable => None,
        }
    }

    /// Finds the chosen setting in a page that was just read.
    fn settle(&mut self, cx: &App) {
        let Some(diagram) = self.diagram(cx).cloned() else {
            return;
        };
        self.chosen = self.chosen.take().and_then(|chosen| {
            let is_there = diagram.values.get(chosen.setting) == Some(&chosen.value);
            let setting = if is_there {
                chosen.setting
            } else {
                diagram.setting_with_value(&chosen.value)?
            };
            Some(Chosen { setting, ..chosen })
        });
        self.drag = None;
        self.pressed = None;
        if diagram.setting_count() < 2 {
            self.playing = None;
        }
        let setting = self.setting(&diagram);
        let position = match &mut self.playing {
            Some(playing) => playing.settle(setting),
            None => setting as f32,
        };
        self.motion = Motion::resting(position, cx.background_executor().now());
    }

    pub(super) fn setting(&self, diagram: &Diagram) -> usize {
        self.chosen
            .as_ref()
            .map_or(diagram.start, |chosen| chosen.setting)
    }

    pub(super) fn position(&self, cx: &App) -> f32 {
        self.motion.position(cx.background_executor().now())
    }

    pub(super) fn choose(&mut self, setting: usize, diagram: &Diagram) {
        self.chosen = (setting != diagram.start).then(|| Chosen {
            setting,
            value: diagram.values.get(setting).cloned().unwrap_or_default(),
        });
    }

    pub(super) fn glide_to(&mut self, setting: usize, duration: Duration, cx: &mut Context<Self>) {
        self.glide_to_place(setting as f32, duration, cx);
    }

    fn glide_to_place(&mut self, to: f32, duration: Duration, cx: &mut Context<Self>) {
        let Some(diagram) = self.diagram(cx).cloned() else {
            return;
        };
        let setting = diagram.nearest(to);
        self.choose(setting, &diagram);
        let to = if cx.reduce_motion() {
            setting as f32
        } else {
            to
        };
        let now = cx.background_executor().now();
        let from = self.motion.position(now);
        self.motion = if from == to || cx.reduce_motion() {
            Motion::resting(to, now)
        } else {
            Motion {
                from,
                to,
                began: now,
                duration,
            }
        };
        cx.notify();
    }

    /// Follows the hand, between settings too.
    fn follow_to(&mut self, position: f32, cx: &mut Context<Self>) {
        let Some(diagram) = self.diagram(cx).cloned() else {
            return;
        };
        let position = position.clamp(0., last_setting(&diagram));
        let setting = diagram.nearest(position);
        self.choose(setting, &diagram);
        let position = if cx.reduce_motion() {
            setting as f32
        } else {
            position
        };
        if self.position(cx) != position {
            self.motion = Motion::resting(position, cx.background_executor().now());
            cx.notify();
        }
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        self.take_by_hand(cx);
        let Some(diagram) = self.diagram(cx) else {
            return;
        };
        let last = diagram.setting_count().saturating_sub(1);
        let setting = self.setting(diagram).saturating_add_signed(by).min(last);
        self.glide_to(setting, GLIDE, cx);
    }

    /// Returns false if it is there already.
    fn go_back_to_start(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(diagram) = self.diagram(cx) else {
            return false;
        };
        let start = diagram.start;
        if self.playing.is_none() && self.chosen.is_none() && self.motion.to == start as f32 {
            return false;
        }
        self.take_by_hand(cx);
        self.glide_to(start, GLIDE_TO_START, cx);
        true
    }

    // --- Keys ---

    pub(crate) fn step_onto(
        &mut self,
        column: Option<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.take_focus(window, cx);
        self.column = column;
    }

    pub(crate) fn take_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_left = false;
        window.focus(&self.focus_handle, cx);
        self.column = None;
        self.hold_keys(window, cx);
        cx.notify();
    }

    fn hold_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = note_editor(&self.editor, cx).upgrade() else {
            return;
        };
        let this = cx.weak_entity();
        // Before the editor gets them, which it would as the diagram is part of
        // it: the cursor is still in the note, out of the reader's mind.
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            let is_taken = this
                .update(cx, |this, cx| this.press(&event.keystroke, window, cx))
                .unwrap_or(false);
            if is_taken {
                cx.stop_propagation();
            }
        });
        // A command that does get through, such as undo, goes on in the note.
        let commands = cx.subscribe_in(&note, window, |this, note, event, window, cx| {
            if matches!(event, EditorEvent::SelectionsChanged { local: true })
                && this.focus_handle.is_focused(window)
            {
                this.is_left = true;
                window.focus(&note.focus_handle(cx), cx);
            }
        });
        self.holding = Some([keys, commands]);
    }

    /// Returns whether the key is not for anything else.
    fn press(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.focus_handle.is_focused(window) {
            return false;
        }
        if self.press_speed_key(keystroke, cx) {
            return true;
        }
        let modifiers = keystroke.modifiers;
        let key = keystroke.key.as_str();
        // It would edit the note at a cursor nobody is looking at.
        let edits = matches!(key, "backspace" | "delete" | "enter" | "space" | "tab");
        if modifiers.control || modifiers.platform {
            return edits && key != "tab";
        }
        if modifiers.alt {
            // They lead from page to page while notes are read.
            let turns_pages = matches!(key, "left" | "right") && is_read(&self.editor, cx);
            return edits || !turns_pages && matches!(key, "left" | "right" | "up" | "down");
        }
        let steps = if modifiers.shift { LONG_STEP } else { 1 };
        match key {
            "left" => self.step(-steps, cx),
            "right" => self.step(steps, cx),
            "home" => self.step(isize::MIN, cx),
            "end" => self.step(isize::MAX, cx),
            "space" => self.toggle_playing(window, cx),
            "escape" if self.playing.is_some() => self.take_by_hand(cx),
            "escape" => {
                if !self.go_back_to_start(cx) {
                    self.leave(Way::ToText, window, cx);
                }
            }
            "up" => self.leave(Way::Back, window, cx),
            "down" => self.leave(Way::Onward, window, cx),
            "enter" if self.is_quiet_line(cx) => self.open(cx),
            _ => return edits || keystroke.key_char.is_some() || key.chars().count() == 1,
        }
        true
    }

    fn leave(&mut self, way: Way, window: &mut Window, cx: &mut Context<Self>) {
        self.is_left = true;
        let (note, range) = range_in_note(&self.editor, self.range.clone(), cx);
        if let Some(note) = note.upgrade() {
            block::leave(&note, &range, way, self.column, window, cx);
        }
    }

    pub(super) fn leave_if_focused(&mut self, window: &Window) {
        self.is_left |= self.focus_handle.is_focused(window);
    }

    /// The editor goes on drawing the block that has the focus after it was
    /// scrolled away. Whoever types then is writing in the note.
    fn leave_unseen(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let is_seen = note_editor(&self.editor, cx).upgrade().is_none_or(|note| {
            let note = note.read(cx).last_bounds();
            note.is_none_or(|note| note.intersects(&bounds))
        });
        if is_seen {
            return;
        }
        let this = cx.weak_entity();
        window.defer(cx, move |window, cx| {
            this.update(cx, |this, cx| this.give_keys_to_note(window, cx))
                // The note was closed.
                .ok();
        });
    }

    /// The note shows its source now, or a sheet covers it. The editor has the
    /// focus back and would give it to the diagram again.
    fn leave_undrawn(&self, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            cx.with_window(this.entity_id(), |window, cx| {
                this.update(cx, |this, cx| {
                    if this.shown.is_none()
                        && let Some(note) = this.note.upgrade()
                        && (this.focus_handle.is_focused(window)
                            || note.focus_handle(cx).is_focused(window))
                    {
                        note.update(cx, |note, _| note.forget_focused_descendant());
                        this.give_keys_to_note(window, cx);
                    }
                })
                // The note was closed.
                .ok();
            });
        });
    }

    fn give_keys_to_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.focus_handle.is_focused(window)
            && let Some(note) = self.note.upgrade()
        {
            self.is_left = true;
            window.focus(&note.focus_handle(cx), cx);
        }
    }

    // --- Mouse ---

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // The editor would select text, or put its cursor here.
        window.prevent_default();
        cx.stop_propagation();
        self.drag = None;
        self.pressed = None;
        match event.button {
            MouseButton::Left => {}
            MouseButton::Right => return self.open_menu(event.position, window, cx),
            _ => return,
        }
        self.take_focus(window, cx);
        let Some(shown) = &self.shown else { return };
        let part = shown.slider.part_at(event.position);
        if matches!(part, Part::Mark | Part::Speed) || event.click_count > 1 {
            // Pressing the word again dismisses the menu that's already open.
            if part != Part::Speed || !self.speeds.is_menu_open() {
                self.pressed = Some((part, event.position));
            }
            return;
        }
        match part {
            Part::Picture => {
                self.drag = Some(Drag {
                    picture: Some((event.position.x, self.position(cx))),
                    is_live: false,
                });
                if self.playing.is_some() {
                    self.take_by_hand(cx);
                }
            }
            Part::Track => {
                self.take_by_hand(cx);
                self.drag = Some(Drag {
                    picture: None,
                    is_live: true,
                });
                if let Some(position) = self.position_under(event.position.x, cx) {
                    self.glide_to_place(position, GLIDE, cx);
                }
            }
            Part::Mark | Part::Text | Part::Speed => {}
        }
    }

    fn release(
        &mut self,
        up: &MouseUpEvent,
        hitbox: &Hitbox,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((part, at)) = self.pressed.take() else {
            return;
        };
        cx.stop_propagation();
        let Some(shown) = &self.shown else { return };
        if !hitbox.is_hovered(window)
            || !crate::let_go::is_a_click(MouseButton::Left, at, up)
            || shown.slider.part_at(up.position) != part
        {
            return;
        }
        match part {
            Part::Mark => self.toggle_playing(window, cx),
            Part::Speed => self.open_speed_menu(
                shown.slider.below_speed().unwrap_or(up.position),
                window,
                cx,
            ),
            _ => {
                self.go_back_to_start(cx);
            }
        }
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let stands_at = self.position(cx);
        let Some(drag) = &mut self.drag else {
            return;
        };
        // It was let go of outside the window.
        if event.pressed_button != Some(MouseButton::Left) {
            return self.let_go(cx);
        }
        cx.stop_propagation();
        let x = event.position.x;
        if !drag.is_live
            && let Some((from, position)) = &mut drag.picture
        {
            if f32::from(x - *from).abs() < DRAG_THRESHOLD {
                return;
            }
            // The press may have stopped it between two settings, and since
            // then it has come to rest.
            *position = stands_at;
            drag.is_live = true;
            self.is_handled = true;
        }
        let position = match drag.picture {
            Some((from, position)) => {
                let part = (x - from) / self.width.max(px(1.));
                self.diagram(cx)
                    .map(|diagram| position + part * last_setting(diagram))
            }
            None => self.position_under(x, cx),
        };
        if let Some(position) = position {
            self.follow_to(position, cx);
        }
    }

    /// Comes to rest on a real setting.
    fn let_go(&mut self, cx: &mut Context<Self>) {
        if let Some(Drag { is_live: true, .. }) = self.drag.take()
            && let Some(diagram) = self.diagram(cx)
        {
            self.glide_to(self.setting(diagram), GLIDE, cx);
        }
    }

    /// The place on the slider that has this horizontal position on the screen.
    fn position_under(&self, x: Pixels, cx: &App) -> Option<f32> {
        let slider = &self.shown.as_ref()?.slider;
        Some(slider.position_under(x, self.diagram(cx)?))
    }

    fn looks_different_under(&self, pointer: Point<Pixels>, is_hovered: bool) -> bool {
        self.shown.as_ref().is_some_and(|shown| {
            let part = is_hovered.then(|| shown.slider.part_at(pointer));
            part != shown.slider.under_pointer
        })
    }

    // --- The page itself ---

    fn open(&self, cx: &App) {
        match &self.target {
            PageTarget::File(path) => cx.open_with_system(path),
            PageTarget::Web(address) => cx.open_url(address),
        }
    }

    fn open_menu(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let entry = |act: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            let this = this.clone();
            move |window: &mut Window, cx: &mut App| {
                this.update(cx, |this, cx| act(this, window, cx)).log_err();
            }
        };
        let speeds = self
            .diagram(cx)
            .is_some_and(|diagram| diagram.setting_count() > 1)
            .then(|| self.speed_entries(cx));
        let note = note_editor(&self.editor, cx).upgrade().map(|note| {
            note.update(cx, |note, cx| {
                (WaysOn::new(note, cx), note.focus_handle(cx))
            })
        });
        let menu = ContextMenu::build(window, cx, |menu, _, _| {
            let menu = menu
                .entry("Copy Picture", None, entry(Self::copy_picture))
                .entry("Save Picture As…", None, entry(Self::save_picture))
                .entry("Open in Browser", None, entry(|this, _, cx| this.open(cx)))
                .when_some(speeds, |menu, speeds| {
                    menu.separator()
                        .submenu("Speed", move |menu, _, _| speeds(menu))
                });
            match note {
                Some((ways_on, focus_handle)) => ways_on.lines(menu.context(focus_handle)),
                None => menu,
            }
        });
        self.show_menu(menu, position, window, cx);
    }

    /// The chosen setting as SVG, from the file. What is kept of the page is
    /// not enough to write it again.
    fn picture(&self, cx: &mut Context<Self>) -> Option<Task<Result<String>>> {
        let PageTarget::File(path) = &self.target else {
            return None;
        };
        let diagram = self.diagram(cx)?;
        let setting = self.setting(diagram);
        let value = diagram.values.get(setting)?.clone();
        let path = path.clone();
        let store = self
            .diagrams
            .update(cx, |diagrams, cx| diagrams.store(cx))
            .ok()??;
        let fs = store.read(cx).fs().clone();
        Some(cx.background_spawn(async move {
            let page = load_page(&fs, &path)
                .await
                .map_err(|reason| anyhow!("{reason}"))?;
            drawing_as_written(&page, setting, &value)
        }))
    }

    fn copy_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picture) = self.picture(cx) else {
            return;
        };
        let renderer = cx.svg_renderer();
        let png = cx.background_spawn(async move { to_png(&picture.await?, &renderer) });
        cx.spawn(async move |_, cx| {
            let image = Image::from_bytes(ImageFormat::Png, png.await?);
            cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_image(&image)));
            anyhow::Ok(())
        })
        .detach_and_prompt_err("Could not copy the picture", window, cx, |_, _, _| None);
    }

    fn save_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(picture), Some(diagram), PageTarget::File(page)) =
            (self.picture(cx), self.diagram(cx), &self.target)
        else {
            return;
        };
        let name = picture_name(page, &diagram.caption(self.setting(diagram)));
        let folder = page.parent().unwrap_or(page);
        let destination = cx.prompt_for_new_path(folder, Some(&name));
        cx.spawn(async move |_, cx| {
            let Some(destination) = destination.await.context("the dialog was closed")?? else {
                return Ok(());
            };
            let picture = picture.await?;
            cx.background_spawn(async move {
                std::fs::write(&destination, picture)
                    .with_context(|| format!("writing {}", destination.display()))
            })
            .await
        })
        .detach_and_prompt_err("Could not save the picture", window, cx, |_, _, _| None);
    }

    // --- Drawing ---

    fn is_quiet_line(&self, cx: &App) -> bool {
        self.shown.as_ref().is_none_or(|shown| {
            matches!(shown.page.page().read(cx).state(), DiagramState::Unusable)
        })
    }

    /// What the quiet line says.
    fn name(&self) -> SharedString {
        match &self.target {
            PageTarget::File(path) => path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned()
                .into(),
            PageTarget::Web(address) => address.clone().into(),
        }
    }

    fn paint(
        &mut self,
        bounds: Bounds<Pixels>,
        hitbox: &Hitbox,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(diagram) = self.diagram(cx).cloned() else {
            return;
        };
        let is_seen = window.content_mask().bounds.intersects(&bounds);
        self.play_on(&diagram, is_seen, window, cx);
        let now = cx.background_executor().now();
        let position = self.motion.position(now);
        let origin = window.pixel_snap_point(bounds.origin);
        let width = bounds.size.width;
        let height = height_at(&diagram, width);
        self.width = width;
        let drawing = Bounds::new(origin, size(width, height));
        self.notice_sight(&diagram, drawing, is_seen, window, cx);

        let is_focused = self.focus_handle.is_focused(window);
        let colors = cx.theme().colors();
        let look = Look::of_weak(&self.editor, cx);
        let surroundings = Surroundings {
            background: page::background(&self.editor, cx),
            text: colors.text,
            font: look.font(cx),
        };
        let mut cursor = CursorStyle::Arrow;
        let speed = self.speed(cx);
        if let Some(shown) = &mut self.shown {
            shown
                .painter
                .paint(&diagram, position, drawing, &surroundings, window, cx);
            let pointer = window.mouse_position();
            shown.slider.under_pointer = hitbox
                .is_hovered(window)
                .then(|| shown.slider.part_at(pointer));
            if diagram.setting_count() < 2 {
                shown.slider.leave_out();
            } else {
                let state = RowState {
                    position,
                    has_left_start: self.chosen.is_some() || position != diagram.start as f32,
                    is_playing: self.playing.is_some(),
                    is_held: self.drag.as_ref().is_some_and(|drag| drag.is_live),
                    shows_focus: is_focused && window.last_input_was_keyboard(),
                    speed,
                    calls_for_speed: is_focused || self.speeds.is_menu_open(),
                };
                let row = Bounds::new(
                    point(origin.x, origin.y + height),
                    size(width, px(ROW_HEIGHT)),
                );
                let font = shown.painter.label_font().unwrap_or(&surroundings.font);
                let text_size = look.text_size(cx);
                let background = surroundings.background;
                shown.slider.paint(
                    &diagram, row, state, font, text_size, background, window, cx,
                );
                cursor = match shown.slider.under_pointer {
                    _ if self.drag.is_some() => CursorStyle::ResizeLeftRight,
                    Some(Part::Mark | Part::Track | Part::Speed) => CursorStyle::PointingHand,
                    Some(Part::Text) => CursorStyle::Arrow,
                    Some(Part::Picture) | None => CursorStyle::ResizeLeftRight,
                };
            }
        }

        if !self.motion.is_over(now) {
            window.request_animation_frame();
        }
        window.set_cursor_style(cursor, hitbox);
    }

    fn listen(view: &Entity<Self>, hitbox: Hitbox, window: &mut Window) {
        window.on_mouse_event({
            let view = view.clone();
            let hitbox = hitbox.clone();
            move |event: &MouseDownEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble && hitbox.is_hovered(window) {
                    view.update(cx, |view, cx| view.mouse_down(event, window, cx));
                }
            }
        });
        // Before anything else under the pointer, which may be far from the
        // diagram by now.
        window.on_mouse_event({
            let view = view.clone();
            let hitbox = hitbox.clone();
            move |event: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                let is_hovered = hitbox.is_hovered(window);
                if view
                    .read(cx)
                    .looks_different_under(event.position, is_hovered)
                {
                    view.update(cx, |_, cx| cx.notify());
                }
                if view.read(cx).drag.is_some() {
                    view.update(cx, |view, cx| view.mouse_move(event, cx));
                }
            }
        });
        window.on_mouse_event({
            let view = view.clone();
            move |event: &MouseUpEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                if view.read(cx).pressed.is_some() {
                    view.update(cx, |view, cx| view.release(event, &hitbox, window, cx));
                } else if event.button == MouseButton::Left && view.read(cx).drag.is_some() {
                    view.update(cx, |view, cx| view.let_go(cx));
                }
            }
        });
    }

    fn render_quiet_line(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let color = if self.focus_handle.is_focused(window) {
            colors.text_accent
        } else {
            colors.text_muted
        };
        div()
            .id("quiet-line")
            .max_w_full()
            .truncate()
            .text_color(color)
            .cursor_pointer()
            .on_page_click(cx.listener(|this, _, _, cx| this.open(cx)))
            .child(self.name())
    }
}

impl Render for DiagramView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = if self.is_quiet_line(cx) {
            self.render_quiet_line(window, cx).into_any_element()
        } else {
            let view = cx.entity();
            canvas(
                |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
                move |bounds, hitbox, window, cx| {
                    view.update(cx, |view, cx| view.paint(bounds, &hitbox, window, cx));
                    Self::listen(&view, hitbox, window);
                },
            )
            .size_full()
            .into_any_element()
        };
        div()
            .size_full()
            .flex()
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &Copy, window, cx| this.copy_picture(window, cx)))
            // The line the cursor is on would be cut, or pasted into.
            .on_action(|_: &Cut, _, _| {})
            .on_action(|_: &Paste, _, _| {})
            .child(content)
            .when(self.focus_handle.is_focused(window), |this| {
                let view = cx.entity();
                let give_up =
                    move |bounds: Bounds<Pixels>, _, window: &mut Window, cx: &mut App| {
                        view.update(cx, |view, cx| view.leave_unseen(bounds, window, cx));
                    };
                this.child(canvas(|_, _, _| (), give_up).absolute().size_full())
            })
    }
}

pub(super) fn last_setting(diagram: &Diagram) -> f32 {
    diagram.setting_count().saturating_sub(1) as f32
}

fn picture_name(page: &Path, caption: &str) -> String {
    let page = page.file_stem().unwrap_or_default().to_string_lossy();
    format!("{page}, {caption}.svg")
        .chars()
        .map(|character| match character {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            character => character,
        })
        .collect()
}

/// Twice as many pixels as the drawing has units, up to a size any program can
/// open.
fn to_png(svg: &str, renderer: &SvgRenderer) -> Result<Vec<u8>> {
    const SCALE: f32 = 2.;
    const MAX_SIDE: f32 = 8192.;
    let tree = renderer.parse_svg(svg.trim().as_bytes())?;
    // The scale is doubled by the renderer.
    let natural = renderer.render_parsed(&tree, 0.5)?.size(0);
    let longest_side = natural.width.0.max(natural.height.0).max(1) as f32;
    let picture = renderer.render_parsed(&tree, SCALE.min(MAX_SIDE / longest_side) / 2.)?;
    let size = picture.size(0);
    let mut pixels = picture
        .as_bytes(0)
        .context("the drawing has no pixels")?
        .to_vec();
    // From blue, green, red.
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let picture = image::RgbaImage::from_raw(size.width.0 as u32, size.height.0 as u32, pixels)
        .context("the drawing has another number of pixels")?;
    let mut png = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut png, image::ImageFormat::Png)?;
    Ok(png.into_inner())
}

#[cfg(test)]
impl DiagramView {
    /// The chosen setting and the place on the slider.
    pub(crate) fn place(&self, cx: &App) -> Option<(usize, f32)> {
        let diagram = self.diagram(cx)?;
        Some((self.setting(diagram), self.position(cx)))
    }

    pub(crate) fn track(&self) -> Option<Bounds<Pixels>> {
        Some(self.shown.as_ref()?.slider.track())
    }

    pub(crate) fn is_focused(&self, window: &Window) -> bool {
        self.focus_handle.is_focused(window)
    }

    /// As an editor does that remembers it had the focus.
    pub(crate) fn get_focus_back(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus_handle, cx);
    }

    pub(crate) fn build_count(&self) -> Option<usize> {
        Some(self.shown.as_ref()?.painter.build_count)
    }
}
