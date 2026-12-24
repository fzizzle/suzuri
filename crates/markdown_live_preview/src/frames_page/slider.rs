//! The row under a drawing: a mark that starts and stops it, the slider, and
//! what it is set to.

use std::sync::Arc;

use gpui::{
    App, Bounds, Font, FontFeatures, Hsla, PathBuilder, Pixels, Point, ShapedLine, SharedString,
    TextAlign, TextRun, Window, fill, point, px, size,
};
use settings::Settings as _;
use theme_settings::ThemeSettings;
use ui::prelude::*;
use util::ResultExt as _;

use super::{diagram::Diagram, speed::Speed, view::last_setting};

/// What the row adds to the height of a drawing.
pub(crate) const ROW_HEIGHT: f32 = 36.;

/// Around the mark, for the pointer.
const MARK_SPACE: f32 = 24.;
const MARK_HEIGHT: f32 = 10.;
const MARK_LEFT: f32 = 1.;
const TRACK_LEFT: f32 = 34.;
const TRACK_HEIGHT: f32 = 4.;
/// Without the space for its text, a row on a narrow drawing would have no
/// slider to speak of.
const SHORTEST_TRACK: f32 = 32.;
const DOT_SIZE: f32 = 14.;
const LARGE_DOT_SIZE: f32 = 17.;
const TICK_WIDTH: f32 = 1.5;
const TICK_HEIGHT: f32 = 12.;
const BEFORE_LABEL: f32 = 16.;
const BEFORE_VALUE: f32 = 8.;
const BEFORE_SPEED: f32 = 16.;
/// In a narrower row the slider needs the space more than the speed does.
const NARROWEST_WITH_SPEED: f32 = 280.;
/// Of the note's font.
const TEXT_SCALE: f32 = 16. / 21.;
const SPEED_SCALE: f32 = 14. / 21.;

/// What is at a place on a diagram.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Part {
    Picture,
    Mark,
    Track,
    Text,
    Speed,
}

/// How the diagram stands while its row is painted.
pub(super) struct RowState {
    pub(super) position: f32,
    /// Somewhere else than at the start.
    pub(super) has_left_start: bool,
    pub(super) is_playing: bool,
    pub(super) is_held: bool,
    /// Whoever moves by keys has to see where they are.
    pub(super) shows_focus: bool,
    pub(super) speed: Speed,
    /// Something else than the row itself wants the speed to be seen.
    pub(super) calls_for_speed: bool,
}

#[derive(Default)]
pub(super) struct SliderRow {
    /// Where they were last painted.
    row: Option<Bounds<Pixels>>,
    track: Bounds<Pixels>,
    /// The place of the speed, also when it is not to be seen.
    speed: Option<Bounds<Pixels>>,
    pub(super) under_pointer: Option<Part>,
    widest: Option<Widest>,
    #[cfg(test)]
    pub(super) seen_speed: Option<Speed>,
}

/// Measured once, as there can be 200 values.
struct Widest {
    diagram: Arc<Diagram>,
    font: Font,
    font_size: Pixels,
    value: Pixels,
    speed: Pixels,
}

impl SliderRow {
    /// There is nothing to choose from.
    pub(super) fn leave_out(&mut self) {
        self.row = None;
        self.speed = None;
    }

    pub(super) fn part_at(&self, position: Point<Pixels>) -> Part {
        let Some(row) = self.row.filter(|row| position.y >= row.top()) else {
            return Part::Picture;
        };
        let reach = px(LARGE_DOT_SIZE / 2.);
        if position.x < row.left() + px(MARK_SPACE) {
            Part::Mark
        } else if self.speed.is_some_and(|speed| position.x >= speed.left()) {
            Part::Speed
        } else if position.x <= self.track.right() + reach {
            Part::Track
        } else {
            Part::Text
        }
    }

    /// Where the menu with the speeds belongs.
    pub(super) fn below_speed(&self) -> Option<Point<Pixels>> {
        let speed = self.speed?;
        Some(point(speed.left(), speed.bottom() - px(6.)))
    }

    /// The place on the slider that has this horizontal position on the screen.
    pub(super) fn position_under(&self, x: Pixels, diagram: &Diagram) -> f32 {
        let part = (x - self.track.left()) / self.track.size.width.max(px(1.));
        part.clamp(0., 1.) * last_setting(diagram)
    }

    pub(super) fn paint(
        &mut self,
        diagram: &Arc<Diagram>,
        row: Bounds<Pixels>,
        state: RowState,
        label_font: &Font,
        window: &mut Window,
        cx: &mut App,
    ) {
        let colors = cx.theme().colors();
        let (muted, text, accent) = (colors.text_muted, colors.text, colors.text_accent);
        let background = colors.editor_background;
        // Some have the lines between panes taken away, which are this color.
        let track_color = if colors.border.a < 0.1 {
            muted.opacity(0.3)
        } else {
            colors.border
        };
        self.row = Some(row);

        let mut font = label_font.clone();
        // Or the value would tremble while it changes.
        font.features = FontFeatures(Arc::new(vec![("tnum".into(), 1)]));
        let note_font_size = ThemeSettings::get_global(cx).buffer_font_size(cx);
        let font_size = note_font_size * TEXT_SCALE;
        let shape_at = |text: SharedString, font_size: Pixels, color: Hsla| {
            let run = TextRun {
                len: text.len(),
                font: font.clone(),
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            window
                .text_system()
                .shape_line(text, font_size, &[run], None)
        };
        let shape = |text: SharedString, color: Hsla| shape_at(text, font_size, color);
        let shape_speed = |speed: Speed, color: Hsla| {
            shape_at(speed.label(), note_font_size * SPEED_SCALE, color)
        };
        let setting = diagram.nearest(state.position);
        let label = shape(diagram.short_label(), muted);
        let value = shape(
            diagram.values.get(setting).cloned().unwrap_or_default(),
            text,
        );
        let is_measured = self.widest.as_ref().is_some_and(|known| {
            Arc::ptr_eq(&known.diagram, diagram)
                && known.font == font
                && known.font_size == font_size
        });
        if !is_measured {
            let value = diagram
                .values
                .iter()
                .map(|value| shape(value.clone(), text).width)
                .fold(Pixels::ZERO, Pixels::max);
            let speed = Speed::ALL
                .into_iter()
                .map(|speed| shape_speed(speed, text).width)
                .fold(Pixels::ZERO, Pixels::max);
            self.widest = Some(Widest {
                diagram: diagram.clone(),
                font: font.clone(),
                font_size,
                value,
                speed,
            });
        }
        let (value_width, speed_width) = self
            .widest
            .as_ref()
            .map_or_else(Default::default, |widest| (widest.value, widest.speed));

        let before_value = if label.width > Pixels::ZERO {
            label.width + px(BEFORE_VALUE)
        } else {
            Pixels::ZERO
        };
        let left = row.left() + px(TRACK_LEFT);
        let fits = |right: Pixels| right - left >= px(SHORTEST_TRACK);
        let speed_space = speed_width + px(BEFORE_SPEED);
        let without_speed = row.right() - value_width - before_value - px(BEFORE_LABEL);
        let has_speed =
            row.size.width >= px(NARROWEST_WITH_SPEED) && fits(without_speed - speed_space);
        let text_right = if has_speed {
            row.right() - speed_space
        } else {
            row.right()
        };
        let without_label = text_right - value_width - px(BEFORE_LABEL);
        let (right, has_label, has_value) = if fits(without_label - before_value) {
            (without_label - before_value, true, true)
        } else if fits(without_label) {
            (without_label, false, true)
        } else {
            (row.right() - px(LARGE_DOT_SIZE / 2.), false, false)
        };

        self.speed = has_speed.then(|| {
            // With some space around it for the pointer.
            let left = text_right + px(BEFORE_SPEED / 2.);
            Bounds::from_corners(point(left, row.top()), row.bottom_right())
        });
        let shows_speed = has_speed
            && (state.calls_for_speed
                || state.is_playing
                || self.under_pointer.is_some()
                || state.speed != Speed::ORDINARY);
        #[cfg(test)]
        {
            self.seen_speed = shows_speed.then_some(state.speed);
        }
        let speed_color = if self.under_pointer == Some(Part::Speed) {
            text
        } else {
            muted
        };
        let speed = shows_speed.then(|| shape_speed(state.speed, speed_color));

        let middle = row.center().y;
        let mark = point(row.left() + px(MARK_LEFT), middle);
        let mark_color = if self.under_pointer == Some(Part::Mark) {
            text
        } else {
            muted
        };
        paint_mark(mark, state.is_playing, mark_color, window);

        let track_top = window
            .pixel_snap_point(point(left, middle - px(TRACK_HEIGHT / 2.)))
            .y;
        self.track = Bounds::from_corners(
            point(left, track_top),
            point(right.max(left), track_top + px(TRACK_HEIGHT)),
        );
        let track = self.track;
        let middle = track.center().y;
        let last = last_setting(diagram).max(1.);
        let across = |position: f32| left + track.size.width * (position / last);
        let paint_round = |bounds: Bounds<Pixels>, color: Hsla, window: &mut Window| {
            let radius = bounds.size.height / 2.;
            window.paint_quad(fill(bounds, color).corner_radii(radius));
        };
        let dot = point(across(state.position), middle);
        paint_round(track, track_color, window);
        paint_round(
            Bounds::from_corners(track.origin, point(dot.x, track.bottom())),
            accent,
            window,
        );
        if state.has_left_start {
            let tick = Bounds::centered_at(
                point(across(diagram.start as f32), middle),
                size(px(TICK_WIDTH), px(TICK_HEIGHT)),
            );
            window.paint_quad(fill(tick, muted));
        }
        let is_large = state.is_held || self.under_pointer == Some(Part::Track);
        let dot_size = if is_large { LARGE_DOT_SIZE } else { DOT_SIZE };
        let mut paint_dot = |dot_size: f32, color: Hsla| {
            let bounds = Bounds::centered_at(dot, size(px(dot_size), px(dot_size)));
            paint_round(bounds, color, window);
        };
        if state.shows_focus {
            paint_dot(dot_size + 9., accent);
            paint_dot(dot_size + 6., background);
        }
        paint_dot(dot_size, accent);

        let mut paint_text = |line: ShapedLine, left: Pixels| {
            line.paint(
                point(left, row.top()),
                row.size.height,
                TextAlign::Left,
                None,
                window,
                cx,
            )
            .log_err();
        };
        if has_label {
            paint_text(label, right + px(BEFORE_LABEL));
        }
        if has_value {
            paint_text(value, text_right - value_width);
        }
        if let Some(speed) = speed {
            let left = row.right() - speed.width;
            paint_text(speed, left);
        }
    }

    #[cfg(test)]
    pub(super) fn track(&self) -> Bounds<Pixels> {
        self.track
    }

    #[cfg(test)]
    pub(super) fn place_of_speed(&self) -> Option<Bounds<Pixels>> {
        self.speed
    }
}

/// `left` is the middle of its left edge.
fn paint_mark(left: Point<Pixels>, is_playing: bool, color: Hsla, window: &mut Window) {
    const BAR: f32 = 3.;
    const BETWEEN_BARS: f32 = 2.;
    let half = px(MARK_HEIGHT / 2.);
    if is_playing {
        for x in [0., BAR + BETWEEN_BARS] {
            let top = window.pixel_snap_point(point(left.x + px(x), left.y - half));
            let bar = Bounds::new(top, size(px(BAR), px(MARK_HEIGHT)));
            window.paint_quad(fill(bar, color));
        }
        return;
    }
    let mut triangle = PathBuilder::fill();
    triangle.move_to(point(left.x, left.y - half));
    triangle.line_to(point(left.x + px(9.), left.y));
    triangle.line_to(point(left.x, left.y + half));
    triangle.close();
    if let Some(triangle) = triangle.build().log_err() {
        window.paint_path(triangle, color);
    }
}
