//! Paints a setting of a diagram, or a place between two, the way the rest of
//! the app is painted: shapes as paths, labels as text. There is no picture of
//! it anywhere, so there is nothing to keep, to scale or to wait for.
//!
//! Every shape is a path of its own. Joining those of one color would save
//! little, as the cost is in the outlines and not in how many there are, and
//! where two overlap their windings could cancel out.

use std::{borrow::Cow, sync::Arc};

use gpui::{
    App, Bounds, ContentMask, FillOptions, FillRule, Font, FontWeight, Hsla, LineCap, LineJoin,
    Path, PathBuilder, PathStyle, Pixels, Point, ShapedLine, SharedString, StrokeOptions,
    TextAlign, TextRun, Window, fill, point, px,
};
use util::ResultExt as _;

use super::{
    colors::note_colors,
    diagram::{Anchor, Cap, Diagram, Ink, Join, Kind, Lettering, Paint, Shape, Stroke},
    geometry::{Arc as Curve, Command, Place, place},
    glide::{Between, shapes_at},
};

/// The font the drawings are made with. Their labels fit where they stand in
/// this one.
const DRAWING_FONT: &str = "Inter";
/// How far a curve may stray from a circle, in pixels of the screen.
const CURVE_TOLERANCE: f32 = 0.05;

/// What the drawing takes from the note around it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Surroundings {
    pub(crate) background: Hsla,
    pub(crate) text: Hsla,
    /// For labels, if the font they are made for is not there.
    pub(crate) font: Font,
}

/// Draws one place in a note where a diagram is shown, and keeps what it built
/// until something about it changes.
#[derive(Default)]
pub(crate) struct DiagramPainter {
    colors: Option<NoteColors>,
    built: Option<Built>,
    #[cfg(test)]
    pub(crate) build_count: usize,
    #[cfg(test)]
    pub(crate) color_count: usize,
}

struct NoteColors {
    diagram: Arc<Diagram>,
    surroundings: Surroundings,
    colors: Vec<Hsla>,
    font: Font,
}

struct Built {
    between: Between,
    bounds: Bounds<Pixels>,
    scale_factor: f32,
    marks: Vec<Mark>,
}

pub(crate) enum Mark {
    /// A rectangle that lies on whole pixels, where both ways look the same.
    Quad(Bounds<Pixels>, Hsla),
    Path(Path, Hsla),
    Label(ShapedLine, Point<Pixels>),
}

impl DiagramPainter {
    /// `position` counts settings from 0; between two of them the shapes are on
    /// their way. The height of `bounds` should be [`height_at`] its width.
    pub(crate) fn paint(
        &mut self,
        diagram: &Arc<Diagram>,
        position: f32,
        bounds: Bounds<Pixels>,
        surroundings: &Surroundings,
        window: &mut Window,
        cx: &mut App,
    ) {
        let marks = self.marks(diagram, position, bounds, surroundings, window);
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for mark in marks {
                match mark {
                    Mark::Quad(bounds, color) => window.paint_quad(fill(*bounds, *color)),
                    Mark::Path(path, color) => window.paint_path(path.clone(), *color),
                    Mark::Label(line, origin) => {
                        let line_height = line.ascent + line.descent;
                        line.paint(*origin, line_height, TextAlign::Left, None, window, cx)
                            .log_err();
                    }
                }
            }
        });
    }

    /// The font of the labels, once something was painted.
    pub(super) fn label_font(&self) -> Option<&Font> {
        self.colors.as_ref().map(|colors| &colors.font)
    }

    /// What to paint, built again only if it would come out different.
    pub(crate) fn marks(
        &mut self,
        diagram: &Arc<Diagram>,
        position: f32,
        bounds: Bounds<Pixels>,
        surroundings: &Surroundings,
        window: &Window,
    ) -> &[Mark] {
        let has_colors = self.colors.as_ref().is_some_and(|known| {
            Arc::ptr_eq(&known.diagram, diagram) && known.surroundings == *surroundings
        });
        if !has_colors {
            #[cfg(test)]
            {
                self.color_count += 1;
            }
            self.built = None;
            self.colors = Some(NoteColors {
                diagram: diagram.clone(),
                surroundings: surroundings.clone(),
                colors: note_colors(diagram, surroundings.background, surroundings.text),
                font: label_font(&surroundings.font, window),
            });
        }

        // A drawing halfway between two pixels would be blurred, and would
        // shimmer while the note scrolls.
        let bounds = Bounds::new(window.pixel_snap_point(bounds.origin), bounds.size);
        let between = Between::at(diagram, position);
        let scale_factor = window.scale_factor();
        let is_built = self.built.as_ref().is_some_and(|built| {
            built.between == between && built.bounds == bounds && built.scale_factor == scale_factor
        });
        if !is_built && let Some(NoteColors { colors, font, .. }) = &self.colors {
            #[cfg(test)]
            {
                self.build_count += 1;
            }
            let builder = Builder {
                diagram,
                colors,
                font,
                origin: bounds.origin,
                scale: bounds.size.width / px(diagram.canvas.width),
                window,
                marks: Vec::new(),
            };
            self.built = Some(Built {
                between,
                bounds,
                scale_factor,
                marks: builder.build(between),
            });
        }
        self.built.as_ref().map_or(&[], |built| &built.marks)
    }
}

/// How high a diagram is at this width.
pub(crate) fn height_at(diagram: &Diagram, width: Pixels) -> Pixels {
    width * (diagram.canvas.height / diagram.canvas.width)
}

fn label_font(fallback: &Font, window: &Window) -> Font {
    let wanted = Font {
        family: SharedString::new_static(DRAWING_FONT),
        ..fallback.clone()
    };
    let text_system = window.text_system();
    // A family that is not there resolves to another font.
    let is_there = text_system
        .get_font_for_id(text_system.resolve_font(&wanted))
        .is_some_and(|font| font.family.eq_ignore_ascii_case(DRAWING_FONT));
    if is_there { wanted } else { fallback.clone() }
}

struct Builder<'a> {
    diagram: &'a Diagram,
    colors: &'a [Hsla],
    font: &'a Font,
    origin: Point<Pixels>,
    /// Pixels for each unit of the canvas.
    scale: f32,
    window: &'a Window,
    marks: Vec<Mark>,
}

impl Builder<'_> {
    fn build(mut self, between: Between) -> Vec<Mark> {
        // The pieces of a label are placed together, once all are known.
        let mut label = Vec::new();
        for (shape, numbers) in shapes_at(self.diagram, between) {
            if !matches!(shape.kind, Kind::MoreText(_)) {
                self.add_label(&mut label);
            }
            let Some(paint) = self.diagram.paint(shape) else {
                continue;
            };
            match (shape.kind, paint.lettering) {
                (Kind::Text(_) | Kind::MoreText(_), Some(lettering)) => {
                    label.push((shape, numbers, paint, lettering))
                }
                _ => self.add_shape(shape, &numbers, paint),
            }
        }
        self.add_label(&mut label);
        self.marks
    }

    fn at(&self, at: Place) -> Point<Pixels> {
        point(
            self.origin.x + px((at.x - self.diagram.canvas.x) * self.scale),
            self.origin.y + px((at.y - self.diagram.canvas.y) * self.scale),
        )
    }

    fn color(&self, ink: Ink) -> Hsla {
        self.colors
            .get(ink.color as usize)
            .copied()
            .unwrap_or_default()
            .opacity(ink.opacity)
    }

    fn add_shape(&mut self, shape: &Shape, numbers: &[f32], paint: &Paint) {
        // One without any extent is not drawn, not even its line.
        if let (Kind::Rectangle, &[_, _, width, height, ..])
        | (Kind::Ellipse, &[_, _, width, height]) = (shape.kind, numbers)
            && (width <= 0. || height <= 0.)
        {
            return;
        }
        if let Some(ink) = paint.fill {
            let color = self.color(ink);
            match self.whole_pixels(shape, numbers) {
                Some(bounds) => self.marks.push(Mark::Quad(bounds, color)),
                None => {
                    let rule = if paint.even_odd {
                        FillRule::EvenOdd
                    } else {
                        FillRule::NonZero
                    };
                    let builder = PathBuilder::fill()
                        .with_style(PathStyle::Fill(FillOptions { fill_rule: rule }));
                    self.add_path(builder, shape, numbers, color);
                }
            }
        }
        if let Some(stroke) = &paint.stroke {
            let color = self.color(stroke.ink);
            self.add_path(self.stroke(stroke), shape, numbers, color);
        }
    }

    /// The bounds of a plain rectangle whose sides all lie between two pixels.
    fn whole_pixels(&self, shape: &Shape, numbers: &[f32]) -> Option<Bounds<Pixels>> {
        const TOLERANCE: f32 = 0.02;
        let (Kind::Rectangle, &[x, y, width, height, radius_x, radius_y]) = (shape.kind, numbers)
        else {
            return None;
        };
        if radius_x > 0. && radius_y > 0. {
            return None;
        }
        let bounds =
            Bounds::from_corners(self.at(place(x, y)), self.at(place(x + width, y + height)));
        let snapped = self.window.pixel_snap_bounds(bounds);
        let is_close = |a: Pixels, b: Pixels| {
            (f32::from(a) - f32::from(b)).abs() * self.window.scale_factor() <= TOLERANCE
        };
        (is_close(bounds.left(), snapped.left())
            && is_close(bounds.top(), snapped.top())
            && is_close(bounds.right(), snapped.right())
            && is_close(bounds.bottom(), snapped.bottom()))
        .then_some(snapped)
    }

    fn stroke(&self, stroke: &Stroke) -> PathBuilder {
        let builder = PathBuilder::stroke(px(1.)).with_style(PathStyle::Stroke(StrokeOptions {
            line_width: stroke.width * self.scale,
            line_cap: match stroke.cap {
                Cap::Butt => LineCap::Butt,
                Cap::Round => LineCap::Round,
                Cap::Square => LineCap::Square,
            },
            line_join: match stroke.join {
                Join::Miter => LineJoin::Miter,
                Join::Round => LineJoin::Round,
                Join::Bevel => LineJoin::Bevel,
            },
            miter_limit: stroke.miter_limit,
        }));
        if stroke.dashes.is_empty() {
            return builder;
        }
        let dashes = stroke
            .dashes
            .iter()
            .map(|dash| px(dash * self.scale))
            .collect::<Vec<_>>();
        builder.dash_array(&dashes)
    }

    fn add_path(&mut self, mut path: PathBuilder, shape: &Shape, numbers: &[f32], color: Hsla) {
        match (shape.kind, numbers) {
            (Kind::Rectangle, &[x, y, width, height, radius_x, radius_y]) => {
                self.trace_rectangle(
                    &mut path,
                    place(x, y),
                    place(x + width, y + height),
                    place(radius_x.min(width / 2.), radius_y.min(height / 2.)),
                );
            }
            (Kind::Ellipse, &[x, y, across, down]) => {
                let circle = Curve::around(place(x, y), place(across, down));
                path.move_to(self.at(circle.at(0.)));
                self.trace_arc(&mut path, &circle);
                path.close();
            }
            _ => self.trace_commands(&mut path, self.diagram.commands(shape), numbers),
        }
        // Too short to be seen, or places too far away: nothing to draw.
        if let Some(path) = path.build().log_err() {
            self.marks.push(Mark::Path(path, color));
        }
    }

    fn trace_rectangle(
        &self,
        path: &mut PathBuilder,
        top_left: Place,
        bottom_right: Place,
        radii: Place,
    ) {
        use std::f32::consts::{FRAC_PI_2, PI};
        let (left, top) = (top_left.x, top_left.y);
        let (right, bottom) = (bottom_right.x, bottom_right.y);
        if radii.x <= 0. || radii.y <= 0. {
            path.move_to(self.at(top_left));
            path.line_to(self.at(place(right, top)));
            path.line_to(self.at(bottom_right));
            path.line_to(self.at(place(left, bottom)));
            path.close();
            return;
        }
        path.move_to(self.at(place(left + radii.x, top)));
        for (center, start) in [
            (place(right - radii.x, top + radii.y), -FRAC_PI_2),
            (place(right - radii.x, bottom - radii.y), 0.),
            (place(left + radii.x, bottom - radii.y), FRAC_PI_2),
            (place(left + radii.x, top + radii.y), PI),
        ] {
            let corner = Curve {
                center,
                radii,
                turn: 0.,
                start,
                sweep: FRAC_PI_2,
            };
            path.line_to(self.at(corner.at(0.)));
            self.trace_arc(path, &corner);
        }
        path.close();
    }

    fn trace_arc(&self, path: &mut PathBuilder, arc: &Curve) {
        let tolerance = CURVE_TOLERANCE / (self.scale * self.window.scale_factor());
        arc.for_each_quadratic(tolerance, |control, to| {
            path.curve_to(self.at(to), self.at(control));
        });
    }

    fn trace_commands(&self, path: &mut PathBuilder, commands: &[Command], numbers: &[f32]) {
        let mut rest = numbers;
        for command in commands {
            let Some((own, after)) = rest.split_at_checked(command.number_count()) else {
                return;
            };
            rest = after;
            match (command, own) {
                (Command::Move, &[x, y]) => path.move_to(self.at(place(x, y))),
                (Command::Line, &[x, y]) => path.line_to(self.at(place(x, y))),
                (Command::Quadratic, &[control_x, control_y, x, y]) => {
                    path.curve_to(self.at(place(x, y)), self.at(place(control_x, control_y)))
                }
                (Command::Cubic, &[first_x, first_y, second_x, second_y, x, y]) => path
                    .cubic_bezier_to(
                        self.at(place(x, y)),
                        self.at(place(first_x, first_y)),
                        self.at(place(second_x, second_y)),
                    ),
                (Command::Arc, own) => {
                    if let Ok(numbers) = <[f32; 7]>::try_from(own) {
                        self.trace_arc(path, &Curve::from_numbers(numbers));
                    }
                }
                (Command::Close, _) => path.close(),
                _ => {}
            }
        }
    }

    fn add_label(&mut self, pieces: &mut Vec<(&Shape, Cow<[f32]>, &Paint, Lettering)>) {
        let mut anchor = Anchor::Start;
        let mut start = place(0., 0.);
        let mut width = 0.;
        let mut lines = Vec::new();
        for (index, (shape, numbers, paint, lettering)) in pieces.drain(..).enumerate() {
            let &[x, y] = &*numbers else {
                continue;
            };
            let mut line_offset = place(width, 0.);
            if index == 0 {
                anchor = lettering.anchor;
                start = place(x, y);
            } else {
                let previous: Option<&(ShapedLine, Place)> = lines.last();
                line_offset.x += x * self.scale;
                line_offset.y = previous.map_or(0., |(_, offset)| offset.y) + y * self.scale;
            }
            let (Some(text), Some(ink)) = (self.diagram.text(shape), paint.fill) else {
                continue;
            };
            let run = TextRun {
                len: text.len(),
                font: Font {
                    weight: FontWeight(lettering.weight),
                    ..self.font.clone()
                },
                color: self.color(ink),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line = self.window.text_system().shape_line(
                text.clone(),
                px(lettering.size * self.scale),
                &[run],
                None,
            );
            width = line_offset.x + f32::from(line.width());
            lines.push((line, line_offset));
        }
        let before_anchor = match anchor {
            Anchor::Start => 0.,
            Anchor::Middle => width / 2.,
            Anchor::End => width,
        };
        let start = self.at(start);
        for (line, offset) in lines {
            let origin = start + point(px(offset.x - before_anchor), px(offset.y) - line.ascent);
            self.marks.push(Mark::Label(line, origin));
        }
    }
}
