//! How fast a diagram plays: one of five speeds, which the reader chooses while
//! the note is open, or else its line in the note, or else the settings.

use editor::Editor;
use gpui::{
    Context, DismissEvent, Entity, Focusable as _, Keystroke, Pixels, Point, SharedString,
    WeakEntity, Window,
};
use settings::Settings as _;
use ui::{ContextMenu, prelude::*};
use util::ResultExt as _;

use super::view::DiagramView;
use crate::{callout_block::note_editor, note_style::MarkdownLivePreviewSettings};

/// Times the ordinary speed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Speed(f32);

impl Speed {
    pub(super) const ORDINARY: Self = Self(1.);
    pub(super) const ALL: [Self; 5] = [Self(0.25), Self(0.5), Self::ORDINARY, Self(1.5), Self(2.)];

    /// The one that comes closest to what someone wrote.
    pub(crate) fn nearest(asked: f32) -> Self {
        let asked = asked.clamp(0., 10.);
        let distance = |speed: &Self| (speed.0 - asked).abs();
        Self::ALL
            .into_iter()
            .min_by(|one, other| distance(one).total_cmp(&distance(other)))
            .unwrap_or(Self::ORDINARY)
    }

    pub(super) fn factor(self) -> f32 {
        self.0
    }

    pub(crate) fn label(self) -> SharedString {
        format!("{}×", self.0).into()
    }

    fn slower(self) -> Self {
        let slower = Self::ALL.into_iter().rev().find(|speed| speed.0 < self.0);
        slower.unwrap_or(self)
    }

    fn faster(self) -> Self {
        let faster = Self::ALL.into_iter().find(|speed| speed.0 > self.0);
        faster.unwrap_or(self)
    }
}

/// What a diagram has been told about its speed.
#[derive(Default)]
pub(super) struct Speeds {
    chosen: Option<Speed>,
    in_line: Option<Speed>,
    /// Lives as long as it is open.
    menu: Option<WeakEntity<ContextMenu>>,
}

impl Speeds {
    pub(super) fn in_line(asked: Option<f32>) -> Self {
        Self {
            in_line: asked.map(Speed::nearest),
            ..Self::default()
        }
    }

    pub(super) fn is_menu_open(&self) -> bool {
        self.menu
            .as_ref()
            .is_some_and(|menu| menu.upgrade().is_some())
    }
}

impl DiagramView {
    pub(crate) fn speed(&self, cx: &App) -> Speed {
        self.speeds
            .chosen
            .or(self.speeds.in_line)
            .unwrap_or_else(|| {
                Speed::nearest(MarkdownLivePreviewSettings::get_global(cx).diagram_speed)
            })
    }

    /// What the line of the note asks for, in times the ordinary speed.
    pub(crate) fn set_speed_in_line(&mut self, asked: Option<f32>, cx: &mut Context<Self>) {
        let in_line = asked.map(Speed::nearest);
        if self.speeds.in_line != in_line {
            self.speeds.in_line = in_line;
            cx.notify();
        }
    }

    fn choose_speed(&mut self, speed: Speed, cx: &mut Context<Self>) {
        self.speeds.chosen = Some(speed);
        cx.notify();
    }

    /// Returns whether the key is for the speed. The typed character counts, as
    /// it is on another key, or behind other modifiers, on every keyboard.
    pub(super) fn press_speed_key(
        &mut self,
        keystroke: &Keystroke,
        cx: &mut Context<Self>,
    ) -> bool {
        let modifiers = keystroke.modifiers;
        // Windows sends AltGr as both.
        if modifiers.platform || modifiers.control && !modifiers.alt {
            return false;
        }
        let speed = self.speed(cx);
        match keystroke.key_char.as_deref() {
            Some("<") => self.choose_speed(speed.slower(), cx),
            Some(">") => self.choose_speed(speed.faster(), cx),
            _ => return false,
        }
        true
    }

    pub(super) fn open_speed_menu(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // It closes on a press outside of it, also on the word it hangs from.
        if self.speeds.is_menu_open() {
            return;
        }
        let entries = self.speed_entries(cx);
        let menu = ContextMenu::build(window, cx, |menu, _, _| entries(menu));
        self.speeds.menu = Some(menu.downgrade());
        self.show_menu(menu, position, window, cx);
    }

    /// Adds the five speeds to a menu.
    pub(super) fn speed_entries(
        &self,
        cx: &mut Context<Self>,
    ) -> impl Fn(ContextMenu) -> ContextMenu + 'static {
        let this = cx.weak_entity();
        let current = self.speed(cx);
        move |menu| {
            Speed::ALL.into_iter().fold(menu, |menu, speed| {
                let this = this.clone();
                menu.toggleable_entry(
                    speed.label(),
                    speed == current,
                    IconPosition::Start,
                    None,
                    move |_, cx| {
                        this.update(cx, |this, cx| this.choose_speed(speed, cx))
                            .log_err();
                    },
                )
            })
        }
    }

    /// Whoever moved the diagram by keys goes on with them afterwards. The
    /// editor would have them go on in the text.
    pub(super) fn show_menu(
        &self,
        menu: Entity<ContextMenu>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.focus_handle.is_focused(window) {
            // Before the editor, which does so if the menu still has the focus.
            cx.subscribe_in(&menu, window, |this, menu, _: &DismissEvent, window, cx| {
                if menu.focus_handle(cx).contains_focused(window, cx) {
                    this.take_focus(window, cx);
                }
            })
            .detach();
        }
        note_editor(&self.editor, cx)
            .update(cx, |editor: &mut Editor, cx| {
                if crate::note_menu::close_field(editor, window, cx).is_none() {
                    return;
                }
                editor.deploy_mouse_context_menu(position, menu, window, cx);
                cx.notify();
            })
            .log_err();
    }
}

#[cfg(test)]
impl DiagramView {
    pub(crate) fn seen_speed(&self) -> Option<Speed> {
        self.shown.as_ref()?.slider.seen_speed
    }

    pub(crate) fn place_of_speed(&self) -> Option<gpui::Bounds<Pixels>> {
        self.shown.as_ref()?.slider.place_of_speed()
    }
}
