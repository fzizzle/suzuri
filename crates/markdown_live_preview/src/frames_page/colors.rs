//! The colors of a drawing on the note's own background.
//!
//! The paper becomes the background. If the drawing was made for a light page
//! and the note is dark, or the other way around, every other color keeps its
//! hue and trades its distance from the paper for the same one from the
//! background, so that what stood out still does. Strokes and labels on the
//! background are also lifted to a readable minimum contrast.

use gpui::{Hsla, rgb};
use theme::hsla_to_oklch;

use super::{
    diagram::{Anchor, Color, Diagram, Kind, Lettering, Shape},
    geometry::{Arc as Curve, Command},
};

const STROKE_AIM: f32 = 3.15;
const LABEL_AIM: f32 = 4.7;
const TINT_OPACITY: f32 = 0.35;

/// The colors of the diagram in their order, for a note with this background
/// and text.
pub(crate) fn note_colors(diagram: &Diagram, background: Hsla, text: Hsla) -> Vec<Hsla> {
    let paper = hsla_to_oklch(to_hsla(diagram.paper)).l;
    let note = hsla_to_oklch(background);
    let ink = hsla_to_oklch(text);
    let is_dark_drawing = paper < 0.5;
    let is_dark_note = note.l < ink.l;

    let mut colors: Vec<Hsla> = diagram
        .colors
        .iter()
        .map(|color| {
            if *color == diagram.paper {
                background
            } else if is_dark_drawing == is_dark_note {
                to_hsla(*color)
            } else {
                suzuri_ink::turned(to_hsla(*color), paper, note.l, ink.l)
            }
        })
        .collect();

    let count = diagram.colors.len();
    let on_filled = colors_on_filled_boxes(diagram, count);
    let mut required_ratio = vec![0.0f32; count];
    let mut lowest_opacity = vec![1.0f32; count];

    for paint in &diagram.paints {
        if paint.lettering.is_some()
            && let Some(fill) = paint.fill
            && fill.opacity >= TINT_OPACITY
        {
            let idx = fill.color as usize;
            if idx < count {
                required_ratio[idx] = required_ratio[idx].max(LABEL_AIM);
                lowest_opacity[idx] = lowest_opacity[idx].min(fill.opacity);
            }
        }
        if let Some(stroke) = &paint.stroke
            && stroke.ink.opacity >= TINT_OPACITY
        {
            let idx = stroke.ink.color as usize;
            if idx < count {
                required_ratio[idx] = required_ratio[idx].max(STROKE_AIM);
                lowest_opacity[idx] = lowest_opacity[idx].min(stroke.ink.opacity);
            }
        }
    }

    for (idx, color) in colors.iter_mut().enumerate() {
        if diagram.colors[idx] == diagram.paper || on_filled[idx] || required_ratio[idx] <= 0.0 {
            continue;
        }
        *color = suzuri_ink::readable(*color, lowest_opacity[idx], background, required_ratio[idx]);
    }

    colors
}

enum FilledBox {
    Rect { x: f32, y: f32, w: f32, h: f32 },
    Ellipse { cx: f32, cy: f32, rx: f32, ry: f32 },
}

impl FilledBox {
    fn contains(&self, px: f32, py: f32) -> bool {
        match *self {
            Self::Rect { x, y, w, h } => px >= x && px <= x + w && py >= y && py <= y + h,
            Self::Ellipse { cx, cy, rx, ry } => {
                let dx = (px - cx) / rx;
                let dy = (py - cy) / ry;
                dx * dx + dy * dy <= 1.0
            }
        }
    }
}

/// Marks colours used for labels or strokes that sit on top of an earlier
/// opaque filled rectangle or ellipse of the starting frame.
fn colors_on_filled_boxes(diagram: &Diagram, color_count: usize) -> Vec<bool> {
    let mut on_filled = vec![false; color_count];
    let mut boxes: Vec<FilledBox> = Vec::new();
    let mut last_text_pos: Option<(f32, f32)> = None;

    for &shape_id in diagram.placed(diagram.start) {
        let Some(shape) = diagram.shape(shape_id) else {
            continue;
        };
        let Some(paint) = diagram.paint(shape) else {
            continue;
        };
        let numbers = diagram.numbers(shape);

        match shape.kind {
            Kind::Text(_) => {
                if let &[x, y] = numbers {
                    last_text_pos = Some((x, y));
                    if !boxes.is_empty()
                        && let Some(fill) = paint.fill
                        && text_on_boxes(x, y, paint.lettering, &boxes)
                        && let Some(flag) = on_filled.get_mut(fill.color as usize)
                    {
                        *flag = true;
                    }
                }
            }
            Kind::MoreText(_) => {
                if let (&[dx, dy], Some((px, py))) = (numbers, last_text_pos) {
                    let (nx, ny) = (px + dx, py + dy);
                    last_text_pos = Some((nx, ny));
                    if !boxes.is_empty()
                        && let Some(fill) = paint.fill
                        && text_on_boxes(nx, ny, paint.lettering, &boxes)
                        && let Some(flag) = on_filled.get_mut(fill.color as usize)
                    {
                        *flag = true;
                    }
                }
            }
            Kind::Rectangle | Kind::Ellipse | Kind::Path(_) => {
                if !boxes.is_empty()
                    && let Some(stroke) = &paint.stroke
                    && shape_on_boxes(diagram, shape, &boxes)
                    && let Some(flag) = on_filled.get_mut(stroke.ink.color as usize)
                {
                    *flag = true;
                }
            }
        }

        if let Some(fill) = paint.fill
            && fill.opacity >= 0.5
            && diagram
                .colors
                .get(fill.color as usize)
                .is_some_and(|color| *color != diagram.paper)
        {
            match (shape.kind, numbers) {
                (Kind::Rectangle, &[x, y, w, h, ..]) if w > 0.0 && h > 0.0 => {
                    boxes.push(FilledBox::Rect { x, y, w, h });
                }
                (Kind::Ellipse, &[cx, cy, rx, ry]) if rx > 0.0 && ry > 0.0 => {
                    boxes.push(FilledBox::Ellipse { cx, cy, rx, ry });
                }
                _ => {}
            }
        }
    }

    on_filled
}

fn text_on_boxes(x: f32, y: f32, lettering: Option<Lettering>, boxes: &[FilledBox]) -> bool {
    let (size, anchor) = lettering.map_or((16.0, Anchor::Start), |l| (l.size, l.anchor));
    let dx = match anchor {
        Anchor::Start => size * 0.25,
        Anchor::Middle => 0.0,
        Anchor::End => -size * 0.25,
    };
    let mid_y = y - size * 0.35;
    boxes
        .iter()
        .any(|b| b.contains(x + dx, mid_y) || b.contains(x, y))
}

fn shape_on_boxes(diagram: &Diagram, shape: &Shape, boxes: &[FilledBox]) -> bool {
    let numbers = diagram.numbers(shape);
    let mut points: Vec<(f32, f32)> = Vec::new();
    match shape.kind {
        Kind::Rectangle => {
            if let &[x, y, w, h, ..] = numbers {
                points.extend_from_slice(&[
                    (x + w * 0.5, y + h * 0.5),
                    (x, y),
                    (x + w, y),
                    (x, y + h),
                    (x + w, y + h),
                ]);
            }
        }
        Kind::Ellipse => {
            if let &[cx, cy, rx, ry] = numbers {
                points.extend_from_slice(&[
                    (cx, cy),
                    (cx - rx, cy),
                    (cx + rx, cy),
                    (cx, cy - ry),
                    (cx, cy + ry),
                ]);
            }
        }
        Kind::Path(_) => {
            let mut rest = numbers;
            for command in diagram.commands(shape) {
                let count = command.number_count().min(rest.len());
                let (own, after) = rest.split_at(count);
                rest = after;
                match command {
                    Command::Move | Command::Line => {
                        if let &[x, y] = own {
                            points.push((x, y));
                        }
                    }
                    Command::Quadratic => {
                        if let &[_, _, x, y] = own {
                            points.push((x, y));
                        }
                    }
                    Command::Cubic => {
                        if let &[_, _, _, _, x, y] = own {
                            points.push((x, y));
                        }
                    }
                    Command::Arc => {
                        if let Ok(arr) = <[f32; 7]>::try_from(own) {
                            let arc = Curve::from_numbers(arr);
                            for t in [0.0, 0.5, 1.0] {
                                let p = arc.at(t);
                                points.push((p.x, p.y));
                            }
                        }
                    }
                    Command::Close => {}
                }
            }
            if points.len() >= 2 {
                let (mut min_x, mut max_x) = (f32::INFINITY, f32::NEG_INFINITY);
                let (mut min_y, mut max_y) = (f32::INFINITY, f32::NEG_INFINITY);
                for &(x, y) in &points {
                    min_x = min_x.min(x);
                    max_x = max_x.max(x);
                    min_y = min_y.min(y);
                    max_y = max_y.max(y);
                }
                points.push(((min_x + max_x) * 0.5, (min_y + max_y) * 0.5));
            }
        }
        Kind::Text(_) | Kind::MoreText(_) => {}
    }

    if points.is_empty() {
        return false;
    }
    let inside = points
        .iter()
        .filter(|&&(x, y)| boxes.iter().any(|b| b.contains(x, y)))
        .count();
    inside * 2 > points.len()
}

fn to_hsla(color: Color) -> Hsla {
    rgb(color.0).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frames_page::{
        drawing::{DiagramPainter, Surroundings},
        reading::read_diagram,
    };
    use gpui::{Bounds, TestAppContext, font, point, px, size};
    use serde_json::json;
    use std::sync::Arc;

    fn frames_diagram(svgs: &[String]) -> Diagram {
        let values: Vec<usize> = (1..=svgs.len()).collect();
        let data = json!({
            "label": "x",
            "values": values,
            "start": 0,
            "svgs": svgs,
        });
        let html = format!(r#"<script id="frames" type="application/json">{data}</script>"#);
        read_diagram(html.as_bytes()).expect("diagram should be read")
    }

    #[test]
    fn frames_can_be_read_on_both_pages() {
        // Light-page diagram with low-contrast strokes and labels, plus dark
        // text sitting inside a pale filled rectangle.
        let light_svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100">
  <rect width="200" height="100" fill="#ffffff"/>
  <line x1="10" y1="20" x2="190" y2="20" stroke="#1b1b2b" stroke-width="2"/>
  <line x1="10" y1="40" x2="190" y2="40" stroke="#c8c9d4" stroke-width="2"/>
  <text x="20" y="70" font-size="14" fill="#9a9baa">axis</text>
  <rect x="110" y="55" width="70" height="30" fill="#f5e6a8"/>
  <text x="145" y="74" font-size="12" text-anchor="middle" fill="#222018">badge</text>
</svg>"##
            .to_string();

        // Dark-page diagram with light strokes and labels.
        let dark_svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100">
  <rect width="200" height="100" fill="#121314"/>
  <line x1="10" y1="20" x2="190" y2="20" stroke="#e4e3ec" stroke-width="2"/>
  <line x1="10" y1="40" x2="190" y2="40" stroke="#3a3b4c" stroke-width="2"/>
  <text x="20" y="70" font-size="14" fill="#87c8ff">flow</text>
</svg>"##
            .to_string();

        let grounds: [(u32, u32); 4] = [
            (0x121314, 0xe4e3ec),
            (0x1c1d28, 0xe4e3ec),
            (0xffffff, 0x1b1b2b),
            (0xeeeff8, 0x1b1b2b),
        ];

        for diagram in [frames_diagram(&[light_svg]), frames_diagram(&[dark_svg])] {
            let on_filled = colors_on_filled_boxes(&diagram, diagram.colors.len());
            for (ground_hex, text_hex) in grounds {
                let bg: Hsla = rgb(ground_hex).into();
                let fg: Hsla = rgb(text_hex).into();
                let resolved = note_colors(&diagram, bg, fg);

                for paint in &diagram.paints {
                    if let Some(stroke) = &paint.stroke {
                        let idx = stroke.ink.color as usize;
                        if !on_filled[idx] && diagram.colors[idx] != diagram.paper {
                            let ratio = suzuri_ink::contrast(resolved[idx], bg);
                            assert!(
                                ratio >= 3.0,
                                "stroke contrast {ratio:.2} < 3.0 on #{ground_hex:06x}"
                            );
                        }
                    }
                    if paint.lettering.is_some()
                        && let Some(fill) = paint.fill
                    {
                        let idx = fill.color as usize;
                        if !on_filled[idx] && diagram.colors[idx] != diagram.paper {
                            let ratio = suzuri_ink::contrast(resolved[idx], bg);
                            assert!(
                                ratio >= 4.5,
                                "label contrast {ratio:.2} < 4.5 on #{ground_hex:06x}"
                            );
                        }
                    }
                }
            }
        }

        // A dark label on a pale filled rectangle keeps its own contrast on
        // the box instead of being lifted against a dark background.
        let badge_on_dark = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100">
  <rect width="200" height="100" fill="#121314"/>
  <rect x="20" y="20" width="80" height="40" fill="#f5e6a8"/>
  <text x="60" y="45" font-size="14" text-anchor="middle" fill="#1b1b2b">V</text>
</svg>"##
            .to_string();
        let diagram = frames_diagram(&[badge_on_dark]);
        let bg: Hsla = rgb(0x121314).into();
        let fg: Hsla = rgb(0xe4e3ec).into();
        let resolved = note_colors(&diagram, bg, fg);
        let text_idx = diagram
            .colors
            .iter()
            .position(|c| *c == Color(0x1b1b2b))
            .expect("badge text color");
        assert_eq!(resolved[text_idx], rgb(0x1b1b2b).into());
    }

    #[gpui::test]
    fn moving_the_slider_works_out_no_colours(cx: &mut TestAppContext) {
        let frame = |x: u32| {
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100">
  <rect width="200" height="100" fill="#ffffff"/>
  <line x1="10" y1="50" x2="{x}" y2="50" stroke="#1b1b2b" stroke-width="2"/>
  <text x="{x}" y="30" font-size="12" fill="#1b1b2b">x</text>
</svg>"##
            )
        };
        let diagram = Arc::new(frames_diagram(&[frame(40), frame(180)]));
        let window = cx.add_empty_window();
        let mut painter = DiagramPainter::default();
        let surroundings = Surroundings {
            background: rgb(0x121314).into(),
            text: rgb(0xe4e3ec).into(),
            font: font("Helvetica"),
        };
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(400.), px(200.)));

        for step in 0..50 {
            let pos = step as f32 / 49.0;
            window.update(|window, _| {
                painter.marks(&diagram, pos, bounds, &surroundings, window);
            });
        }

        assert_eq!(painter.color_count, 1);
        assert!(painter.build_count > 1);
    }
}
