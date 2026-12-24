//! Which diagram of a note plays: the one the reader started, or else the
//! topmost in sight of those whose line asks for it.
//!
//! Each notices while it is painted how much of it is in sight. Once a frame in
//! which that has changed is done, the note chooses among them.

use gpui::{App, Bounds, Context, Entity, Pixels, Window};

use super::{block::NoteDiagrams, diagram::Diagram, view::DiagramView, wish::PageWish};

/// What there was of a diagram on the screen when it was last painted.
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) struct Sight {
    is_seen: bool,
    /// Enough of it for it to start by itself.
    is_enough: bool,
    top: Pixels,
}

impl DiagramView {
    /// As the line in the note has it now that nobody is writing in it.
    pub(super) fn set_wish(&mut self, wish: PageWish, cx: &mut Context<Self>) {
        self.set_speed_in_line(wish.speed, cx);
        let before = std::mem::replace(&mut self.wish, wish);
        if before.autoplay == wish.autoplay {
            return;
        }
        if wish.autoplay {
            self.is_handled = false;
        } else if self.plays_by_itself() {
            self.stop_playing(cx);
        }
        // Has the note choose again once this is painted.
        self.sight = Sight::default();
    }

    pub(super) fn notice_sight(
        &mut self,
        diagram: &Diagram,
        drawing: Bounds<Pixels>,
        is_seen: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let shown = window.content_mask().bounds.intersect(&drawing);
        let sight = Sight {
            is_seen,
            is_enough: is_seen
                && shown.size.height * 2. >= drawing.size.height
                && diagram.setting_count() > 1
                && !cx.reduce_motion(),
            top: drawing.top(),
        };
        if self.sight != sight {
            self.sight = sight;
            self.choose_player(cx);
        }
    }

    pub(super) fn lose_sight(&mut self, cx: &mut Context<Self>) {
        self.sight = Sight::default();
        self.choose_player(cx);
    }

    /// The reader has moved it or stopped it. It does not start by itself
    /// anymore, but another may now.
    pub(super) fn take_by_hand(&mut self, cx: &mut Context<Self>) {
        self.is_handled = true;
        if self.playing.is_some() {
            self.stop_playing(cx);
            self.choose_player(cx);
        }
    }

    fn choose_player(&self, cx: &mut Context<Self>) {
        self.diagrams
            .update(cx, |diagrams, cx| diagrams.choose_player(cx))
            // The note is being closed.
            .ok();
    }

    fn plays_by_itself(&self) -> bool {
        self.playing
            .as_ref()
            .is_some_and(|playing| playing.is_by_itself)
    }

    fn plays_by_hand_in_sight(&self) -> bool {
        self.sight.is_seen && self.playing.is_some() && !self.plays_by_itself()
    }

    /// Whether it is to play by itself if no other one does. Where it plays
    /// already it goes on until nothing of it is seen anymore.
    fn wants_to_play(&self) -> bool {
        if self.playing.is_some() {
            self.plays_by_itself() && self.sight.is_seen
        } else {
            self.wish.autoplay && !self.is_handled && self.sight.is_enough
        }
    }
}

impl NoteDiagrams {
    /// Once whatever is going on is over, when all of them have been painted.
    fn choose_player(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.is_choosing_player, true) {
            return;
        }
        let diagrams = cx.weak_entity();
        cx.defer(move |cx| {
            let views = diagrams.update(cx, |diagrams, _| {
                diagrams.is_choosing_player = false;
                diagrams.all_views()
            });
            // It fails if the note was closed.
            if let Ok(views) = views {
                play_topmost(views, cx);
            }
        });
    }
}

fn play_topmost(views: Vec<Entity<DiagramView>>, cx: &mut App) {
    let is_taken = views
        .iter()
        .any(|view| view.read(cx).plays_by_hand_in_sight());
    let topmost = views
        .iter()
        .filter(|view| !is_taken && view.read(cx).wants_to_play())
        .min_by(|one, other| {
            let top = |view: &Entity<DiagramView>| f32::from(view.read(cx).sight.top);
            top(one).total_cmp(&top(other))
        })
        .cloned();
    // Out of sight and with nothing else to play, it only waits.
    if !is_taken && topmost.is_none() {
        return;
    }
    for view in &views {
        if Some(view) != topmost.as_ref() && view.read(cx).plays_by_itself() {
            view.update(cx, |view, cx| view.stop_playing(cx));
        }
    }
    if let Some(view) = topmost.filter(|view| view.read(cx).playing.is_none()) {
        cx.with_window(view.entity_id(), |window, cx| {
            view.update(cx, |view, cx| view.start_playing(true, window, cx));
        });
    }
}
