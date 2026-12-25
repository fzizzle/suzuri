//! Adapts the colours of an SVG drawing so lines, marks, and words remain
//! readable on the page they stand on.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use gpui::{Hsla, SvgRenderer};
use theme::hsla_to_oklch;
use usvg::roxmltree::{Document, Node as XmlNode, ParsingOptions};
use usvg::tiny_skia_path::{self, PathSegment};
use usvg::{FillRule, Group, Node, Paint, Path, Rect, Transform};

use crate::color::{blend_over, contrast, readable, rgb_to_hsla, turned};
use crate::resolve::{apply_edits, cascade_for_fit, expand_leading_space, opening_tag_insert_pos};
use crate::{PageColors, hsla_to_rgb8};

const MAX_DRAWN_SHAPES: usize = 20_000;
/// Above 3:1 and 4.5:1, as a callout's tint behind a drawing takes up to a
/// fifth of the contrast with the page.
const LINE_MARK_AIM: f32 = 3.75;
const WORD_AIM: f32 = 5.6;
const TINT_OPACITY: f32 = 0.35;
const MARK_MAX_RATIO: f32 = 0.06;
const OWN_FILL_COVERAGE: f32 = 0.90;
const OWN_IMAGE_COVERAGE: f32 = 0.60;
const AREA_PROMOTE_CONTRAST: f32 = 1.5;
const OWN_STROKE_CONTRAST: f32 = 3.0;

/// Whether a drawing sits directly on the page or brings its own sheet/backdrop.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ground {
    Page,
    Own,
}

/// The outcome of fitting an SVG for a page.
#[derive(Clone, Debug)]
pub struct Fitted {
    pub svg: Vec<u8>,
    pub ground: Ground,
}

/// Resolves CSS rules and adapts unreadable colours in `svg` for `page`.
/// On any parse trouble, SVGZ input, or excessive size, returns the original
/// bytes with `Ground::Own`.
pub fn fit(svg: &[u8], page: &PageColors, renderer: &SvgRenderer) -> Fitted {
    let fallback = || Fitted {
        svg: svg.to_vec(),
        ground: Ground::Own,
    };

    // SVGZ (gzip) is not text and stays as it is.
    if svg.starts_with(&[0x1f, 0x8b]) {
        return fallback();
    }
    let Ok(text) = std::str::from_utf8(svg) else {
        return fallback();
    };

    let Some((work_text, had_dynamic_rules)) = cascade_for_fit(text, page) else {
        return fallback();
    };
    let unchanged_bytes = || {
        if had_dynamic_rules {
            work_text.clone().into_bytes()
        } else {
            svg.to_vec()
        }
    };

    let options = ParsingOptions {
        allow_dtd: true,
        ..ParsingOptions::default()
    };
    let Ok(doc) = Document::parse_with_options(&work_text, options) else {
        return fallback();
    };

    let (slots, probe_svg) = build_probe(&work_text, &doc);
    if slots.is_empty() {
        return Fitted {
            svg: unchanged_bytes(),
            ground: Ground::Page,
        };
    }

    let Ok(parsed) = renderer.parse_svg(probe_svg.as_bytes()) else {
        return fallback();
    };
    let tree = parsed.tree();
    let canvas_size = tree.size();
    let Some(canvas_rect) = Rect::from_xywh(0.0, 0.0, canvas_size.width(), canvas_size.height())
    else {
        return fallback();
    };

    let page_rgb = hsla_to_rgb8(page.ground);
    let mut state = WalkState {
        slots: &slots,
        page_rgb,
        canvas_rect,
        canvas_area: canvas_size.width() * canvas_size.height(),
        long_side: canvas_size.width().max(canvas_size.height()),
        drawn_shapes: 0,
        exceeded_limit: false,
        has_own_sheet: false,
        earlier_fills: Vec::new(),
        usages: Vec::new(),
    };

    walk_group(tree.root(), 1.0, &mut state);

    if state.exceeded_limit || state.has_own_sheet {
        return Fitted {
            svg: unchanged_bytes(),
            ground: Ground::Own,
        };
    }

    // Promote unstroked, empty-carrying, nearly invisible opaque areas on the page to marks.
    for usage in &mut state.usages {
        if usage.ground == PaintGround::Page
            && usage.part == PartKind::Area
            && !usage.has_stroke
            && usage.eff_opacity >= 0.5
        {
            let carries = usage
                .fill_index
                .is_some_and(|idx| state.earlier_fills[idx].carries_anything);
            if !carries {
                let slot = &slots[usage.slot];
                let orig = rgb_to_hsla(slot.rgb.0, slot.rgb.1, slot.rgb.2);
                let shown = blend_over(orig, usage.eff_opacity * page.strength, page.ground);
                if contrast(shown, page.ground) < AREA_PROMOTE_CONTRAST {
                    usage.part = PartKind::Mark;
                }
            }
        }
    }

    // Track slots that are painted on a non-page ground so we never break them.
    let mut off_page_slots: HashSet<usize> = HashSet::new();
    for usage in &state.usages {
        if usage.ground != PaintGround::Page {
            off_page_slots.insert(usage.slot);
        }
    }

    // Collect eligible page-ground usages.
    let mut checked_total = 0usize;
    let mut checked_missed = 0usize;
    let mut missed_on_ground_side = 0usize;
    let page_is_dark = page.is_dark();

    struct ColorGroup {
        has_checked: bool,
        has_word: bool,
        min_checked_opacity: f32,
        slots: Vec<usize>,
    }

    let mut groups: HashMap<(u8, u8, u8), ColorGroup> = HashMap::new();

    for usage in &state.usages {
        if usage.ground != PaintGround::Page || off_page_slots.contains(&usage.slot) {
            continue;
        }
        let slot = &slots[usage.slot];
        let orig = rgb_to_hsla(slot.rgb.0, slot.rgb.1, slot.rgb.2);

        // Exempt a shape's stroke when its own opaque fill has 3:1 on the page
        // and the stroke has 3:1 on that fill.
        if usage.part == PartKind::Line {
            if let Some(own_fill) = usage.own_opaque_fill {
                let stroke_on_fill = blend_over(orig, usage.eff_opacity * page.strength, own_fill);
                if contrast(own_fill, page.ground) >= OWN_STROKE_CONTRAST
                    && contrast(stroke_on_fill, own_fill) >= OWN_STROKE_CONTRAST
                {
                    continue;
                }
            }
        }

        let is_tint = usage.eff_opacity < TINT_OPACITY;
        if is_tint {
            let group = groups.entry(slot.rgb).or_insert_with(|| ColorGroup {
                has_checked: false,
                has_word: false,
                min_checked_opacity: 1.0,
                slots: Vec::new(),
            });
            group.slots.push(usage.slot);
            continue;
        }

        if usage.part == PartKind::Area {
            continue;
        }

        let aim = if usage.part == PartKind::Word {
            WORD_AIM
        } else {
            LINE_MARK_AIM
        };
        let shown = blend_over(orig, usage.eff_opacity * page.strength, page.ground);
        checked_total += 1;
        if contrast(shown, page.ground) < aim {
            checked_missed += 1;
            let l = hsla_to_oklch(orig).l;
            let on_ground_side = if page_is_dark { l < 0.5 } else { l > 0.5 };
            if on_ground_side {
                missed_on_ground_side += 1;
            }
        }

        let group = groups.entry(slot.rgb).or_insert_with(|| ColorGroup {
            has_checked: false,
            has_word: false,
            min_checked_opacity: 1.0,
            slots: Vec::new(),
        });
        group.has_checked = true;
        if usage.part == PartKind::Word {
            group.has_word = true;
        }
        group.min_checked_opacity = group.min_checked_opacity.min(usage.eff_opacity);
        group.slots.push(usage.slot);
    }

    let is_turned = checked_total > 0
        && checked_missed * 2 > checked_total
        && missed_on_ground_side * 2 > checked_missed;

    let ground_l = hsla_to_oklch(page.ground).l;
    let raw_ink_l = hsla_to_oklch(page.ink).l;
    let paper_l = if page_is_dark { 1.0 } else { 0.2 };

    let mut slot_new_rgb: HashMap<usize, (u8, u8, u8)> = HashMap::new();

    for (orig_rgb, group) in groups {
        let orig = rgb_to_hsla(orig_rgb.0, orig_rgb.1, orig_rgb.2);
        let group_aim = if group.has_word {
            WORD_AIM
        } else {
            LINE_MARK_AIM
        };

        let new_rgb = if is_turned {
            let orig_ok = hsla_to_oklch(orig);
            let ink_l = if orig_ok.chroma > 0.015 {
                if page_is_dark {
                    raw_ink_l.min(0.90)
                } else {
                    raw_ink_l.max(0.25)
                }
            } else {
                raw_ink_l
            };
            let mut col = turned(orig, paper_l, ground_l, ink_l);
            if group.has_checked {
                col = readable(
                    col,
                    group.min_checked_opacity * page.strength,
                    page.ground,
                    group_aim,
                );
            }
            hsla_to_rgb8(col)
        } else if group.has_checked {
            let alpha = group.min_checked_opacity * page.strength;
            if contrast(blend_over(orig, alpha, page.ground), page.ground) >= group_aim {
                orig_rgb
            } else {
                let col = readable(orig, alpha, page.ground, group_aim);
                hsla_to_rgb8(col)
            }
        } else {
            orig_rgb
        };

        if new_rgb != orig_rgb {
            for slot_idx in group.slots {
                slot_new_rgb.insert(slot_idx, new_rgb);
            }
        }
    }

    if slot_new_rgb.is_empty() {
        return Fitted {
            svg: unchanged_bytes(),
            ground: Ground::Page,
        };
    }

    let rewritten = rewrite_slots(&work_text, &slots, &slot_new_rgb);
    Fitted {
        svg: rewritten.into_bytes(),
        ground: Ground::Page,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PaintProp {
    Fill,
    Stroke,
}

impl PaintProp {
    fn attr_name(self) -> &'static str {
        match self {
            PaintProp::Fill => "fill",
            PaintProp::Stroke => "stroke",
        }
    }
}

#[derive(Clone)]
struct PaintSlot {
    tag_start: usize,
    attr_range: Option<Range<usize>>,
    prop: PaintProp,
    rgb: (u8, u8, u8),
    alpha: u8,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InheritedPaint {
    Color((u8, u8, u8), u8),
    Other,
}

fn parse_paint_attr(val: &str) -> Option<InheritedPaint> {
    match svgtypes::Paint::from_str(val).ok()? {
        svgtypes::Paint::Inherit => None,
        svgtypes::Paint::Color(c) => Some(InheritedPaint::Color((c.red, c.green, c.blue), c.alpha)),
        svgtypes::Paint::None
        | svgtypes::Paint::CurrentColor
        | svgtypes::Paint::FuncIRI(_, _)
        | svgtypes::Paint::ContextFill
        | svgtypes::Paint::ContextStroke => Some(InheritedPaint::Other),
    }
}

fn build_probe(svg: &str, doc: &Document<'_>) -> (Vec<PaintSlot>, String) {
    let use_targets = collect_use_targets(doc);
    let mut slots: Vec<PaintSlot> = Vec::new();
    let mut probe_updates: HashMap<usize, (u8, u8, u8)> = HashMap::new();

    let root = doc.root_element();
    tag_xml_node(
        root,
        InheritedPaint::Color((0, 0, 0), 255),
        InheritedPaint::Other,
        false,
        false,
        &use_targets,
        &mut slots,
        &mut probe_updates,
    );

    let probe = rewrite_slots(svg, &slots, &probe_updates);
    (slots, probe)
}

fn collect_use_targets(doc: &Document<'_>) -> HashSet<String> {
    let mut by_id: HashMap<&str, XmlNode<'_, '_>> = HashMap::new();
    let mut queue: Vec<String> = Vec::new();

    for node in doc.descendants() {
        if !node.is_element() {
            continue;
        }
        if let Some(id) = node.attribute("id") {
            by_id.entry(id).or_insert(node);
        }
        if node.tag_name().name() == "use" {
            if let Some(target_id) = use_href_id(node) {
                queue.push(target_id.to_string());
            }
        }
    }

    let mut visited: HashSet<String> = HashSet::new();
    while let Some(id) = queue.pop() {
        if !visited.insert(id.clone()) {
            continue;
        }
        if let Some(&target_node) = by_id.get(id.as_str()) {
            for desc in target_node.descendants() {
                if desc.is_element() && desc.tag_name().name() == "use" {
                    if let Some(nested) = use_href_id(desc) {
                        if !visited.contains(nested) {
                            queue.push(nested.to_string());
                        }
                    }
                }
            }
        }
    }
    visited
}

fn use_href_id<'a>(node: XmlNode<'a, '_>) -> Option<&'a str> {
    let mut fallback: Option<&'a str> = None;
    for attr in node.attributes() {
        if attr.name() == "href" {
            if attr.namespace().is_none() {
                return attr.value().trim().strip_prefix('#');
            }
            fallback = attr.value().trim().strip_prefix('#');
        }
    }
    fallback
}

fn tag_xml_node(
    node: XmlNode<'_, '_>,
    inherited_fill: InheritedPaint,
    inherited_stroke: InheritedPaint,
    in_use_target: bool,
    in_defs_like: bool,
    use_targets: &HashSet<String>,
    slots: &mut Vec<PaintSlot>,
    probe_updates: &mut HashMap<usize, (u8, u8, u8)>,
) {
    let tag = node.tag_name().name();
    if matches!(tag, "clipPath" | "mask" | "pattern" | "filter" | "style") {
        return;
    }

    let is_use_target_here = in_use_target
        || node
            .attribute("id")
            .is_some_and(|id| use_targets.contains(id));
    let is_defs_here = in_defs_like || matches!(tag, "defs" | "symbol");

    let mut fill_attr_range: Option<Range<usize>> = None;
    let mut stroke_attr_range: Option<Range<usize>> = None;
    let mut explicit_fill: Option<InheritedPaint> = None;
    let mut explicit_stroke: Option<InheritedPaint> = None;

    for attr in node.attributes() {
        if attr.namespace().is_some() {
            continue;
        }
        match attr.name() {
            "fill" => {
                fill_attr_range = Some(attr.range());
                explicit_fill = parse_paint_attr(attr.value());
            }
            "stroke" => {
                stroke_attr_range = Some(attr.range());
                explicit_stroke = parse_paint_attr(attr.value());
            }
            _ => {}
        }
    }

    let eff_fill = explicit_fill.unwrap_or(inherited_fill);
    let eff_stroke = explicit_stroke.unwrap_or(inherited_stroke);

    let mut allocate =
        |prop: PaintProp, attr_range: Option<Range<usize>>, rgb: (u8, u8, u8), alpha: u8| {
            if slots.len() >= 0x00ff_fffe {
                return;
            }
            let idx = slots.len();
            let id = (idx + 1) as u32;
            slots.push(PaintSlot {
                tag_start: node.range().start,
                attr_range,
                prop,
                rgb,
                alpha,
            });
            let encoded = (
                ((id >> 16) & 0xff) as u8,
                ((id >> 8) & 0xff) as u8,
                (id & 0xff) as u8,
            );
            probe_updates.insert(idx, encoded);
        };

    if is_use_target_here {
        // Inside a `<use>` target: leave inherited attributes off so elements
        // still inherit from `<use>`, but tag explicit plain colours.
        if let Some(InheritedPaint::Color(rgb, alpha)) = explicit_fill {
            allocate(PaintProp::Fill, fill_attr_range, rgb, alpha);
        }
        if let Some(InheritedPaint::Color(rgb, alpha)) = explicit_stroke {
            allocate(PaintProp::Stroke, stroke_attr_range, rgb, alpha);
        }
    } else if !is_defs_here && is_drawn_or_use_tag(tag) {
        if let InheritedPaint::Color(rgb, alpha) = eff_fill {
            allocate(PaintProp::Fill, fill_attr_range, rgb, alpha);
        }
        if let InheritedPaint::Color(rgb, alpha) = eff_stroke {
            allocate(PaintProp::Stroke, stroke_attr_range, rgb, alpha);
        }
    }

    for child in node.children() {
        if child.is_element() {
            // What a marker holds is drawn wherever a line asks for it.
            let child_defs = if tag == "marker" { false } else { is_defs_here };
            tag_xml_node(
                child,
                eff_fill,
                eff_stroke,
                is_use_target_here,
                child_defs,
                use_targets,
                slots,
                probe_updates,
            );
        }
    }
}

fn is_drawn_or_use_tag(tag: &str) -> bool {
    matches!(
        tag,
        "path"
            | "rect"
            | "circle"
            | "ellipse"
            | "line"
            | "polyline"
            | "polygon"
            | "text"
            | "tspan"
            | "textPath"
            | "use"
    )
}

fn rewrite_slots(svg: &str, slots: &[PaintSlot], updates: &HashMap<usize, (u8, u8, u8)>) -> String {
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    let mut insertions: HashMap<usize, Vec<(PaintProp, (u8, u8, u8), u8)>> = HashMap::new();

    for (&slot_idx, &new_rgb) in updates {
        let slot = &slots[slot_idx];
        if let Some(ref range) = slot.attr_range {
            edits.push((expand_leading_space(svg, range.clone()), String::new()));
        }
        insertions
            .entry(slot.tag_start)
            .or_default()
            .push((slot.prop, new_rgb, slot.alpha));
    }

    for (tag_start, mut attrs) in insertions {
        attrs.sort_by_key(|(prop, _, _)| prop.attr_name());
        if let Some(insert_pos) = opening_tag_insert_pos(svg, tag_start) {
            let mut text = String::new();
            for (prop, (r, g, b), alpha) in attrs {
                text.push(' ');
                text.push_str(prop.attr_name());
                text.push_str("=\"");
                if alpha == 255 {
                    text.push_str(&format!("#{r:02x}{g:02x}{b:02x}"));
                } else {
                    text.push_str(&format!("#{r:02x}{g:02x}{b:02x}{alpha:02x}"));
                }
                text.push('"');
            }
            edits.push((insert_pos..insert_pos, text));
        }
    }

    apply_edits(svg, edits)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PartKind {
    Word,
    Line,
    Mark,
    Area,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PaintGround {
    Page,
    Other,
}

struct PaintUsage {
    slot: usize,
    part: PartKind,
    eff_opacity: f32,
    ground: PaintGround,
    has_stroke: bool,
    fill_index: Option<usize>,
    own_opaque_fill: Option<Hsla>,
}

enum FillGeometry {
    Path {
        path: tiny_skia_path::Path,
        inv_transform: Option<Transform>,
        rule: FillRule,
    },
    Rect,
}

struct OpaqueFill {
    abs_bbox: Rect,
    geometry: FillGeometry,
    is_page_color: bool,
    carries_anything: bool,
}

impl OpaqueFill {
    fn contains_point(&self, px: f32, py: f32) -> bool {
        if px < self.abs_bbox.left()
            || px > self.abs_bbox.right()
            || py < self.abs_bbox.top()
            || py > self.abs_bbox.bottom()
        {
            return false;
        }
        match &self.geometry {
            FillGeometry::Rect => true,
            FillGeometry::Path {
                path,
                inv_transform,
                rule,
            } => {
                let Some(inv) = inv_transform else {
                    return false;
                };
                let mut pt = tiny_skia_path::Point::from_xy(px, py);
                inv.map_point(&mut pt);
                path_contains_point(path, pt.x, pt.y, *rule)
            }
        }
    }
}

struct WalkState<'a> {
    slots: &'a [PaintSlot],
    page_rgb: (u8, u8, u8),
    canvas_rect: Rect,
    canvas_area: f32,
    long_side: f32,
    drawn_shapes: usize,
    exceeded_limit: bool,
    has_own_sheet: bool,
    earlier_fills: Vec<OpaqueFill>,
    usages: Vec<PaintUsage>,
}

impl WalkState<'_> {
    fn decode_slot(&self, paint: &Paint) -> Option<usize> {
        let Paint::Color(c) = paint else {
            return None;
        };
        let id = (u32::from(c.red) << 16) | (u32::from(c.green) << 8) | u32::from(c.blue);
        if id >= 1 && (id as usize) <= self.slots.len() {
            Some((id - 1) as usize)
        } else {
            None
        }
    }

    fn find_ground(&mut self, points: &[(f32, f32); 5]) -> PaintGround {
        for idx in (0..self.earlier_fills.len()).rev() {
            let hits = points
                .iter()
                .filter(|&&(x, y)| self.earlier_fills[idx].contains_point(x, y))
                .count();
            if hits >= 3 {
                self.earlier_fills[idx].carries_anything = true;
                return if self.earlier_fills[idx].is_page_color {
                    PaintGround::Page
                } else {
                    PaintGround::Other
                };
            }
        }
        PaintGround::Page
    }
}

fn walk_group(group: &Group, parent_opacity: f32, state: &mut WalkState<'_>) {
    if state.exceeded_limit || state.has_own_sheet {
        return;
    }
    let group_opacity = parent_opacity * group.opacity().get();
    if group_opacity <= 0.0 {
        return;
    }

    for node in group.children() {
        if state.exceeded_limit || state.has_own_sheet {
            return;
        }
        match node {
            Node::Group(g) => walk_group(g, group_opacity, state),
            Node::Path(path) => visit_path(path, group_opacity, state),
            Node::Text(text) => visit_text(text, group_opacity, state),
            Node::Image(image) => {
                if !image.is_visible() {
                    continue;
                }
                state.drawn_shapes += 1;
                if state.drawn_shapes > MAX_DRAWN_SHAPES {
                    state.exceeded_limit = true;
                    return;
                }
                let abs_bbox = image.abs_bounding_box();
                let coverage =
                    rect_intersection_area(abs_bbox, state.canvas_rect) / state.canvas_area;
                if group_opacity >= 0.95 && coverage >= OWN_IMAGE_COVERAGE {
                    state.has_own_sheet = true;
                    return;
                }
                if group_opacity >= 0.5 {
                    state.earlier_fills.push(OpaqueFill {
                        abs_bbox,
                        geometry: FillGeometry::Rect,
                        is_page_color: false,
                        carries_anything: false,
                    });
                }
            }
        }
    }
}

fn visit_path(path: &Path, group_opacity: f32, state: &mut WalkState<'_>) {
    if !path.is_visible() {
        return;
    }
    state.drawn_shapes += 1;
    if state.drawn_shapes > MAX_DRAWN_SHAPES {
        state.exceeded_limit = true;
        return;
    }

    let has_stroke = path.stroke().is_some();
    let abs_bbox = path.abs_bounding_box();

    let mut own_opaque_fill: Option<Hsla> = None;
    let mut new_opaque_fill: Option<OpaqueFill> = None;
    let mut new_fill_index: Option<usize> = None;

    if let Some(fill) = path.fill()
        && path_can_have_fill(path, abs_bbox)
    {
        let eff_opacity = group_opacity * fill.opacity().get();
        if eff_opacity > 0.0 {
            let slot_idx = state.decode_slot(fill.paint());
            let fill_rgb = slot_idx.map(|i| state.slots[i].rgb);
            let is_page_color = fill_rgb.is_some_and(|rgb| rgb_close(rgb, state.page_rgb));

            if eff_opacity >= 0.95 {
                if let Some((r, g, b)) = fill_rgb {
                    own_opaque_fill = Some(rgb_to_hsla(r, g, b));
                }
                if !is_page_color {
                    let bbox_cov =
                        rect_intersection_area(abs_bbox, state.canvas_rect) / state.canvas_area;
                    if bbox_cov >= OWN_FILL_COVERAGE
                        && path_canvas_coverage(path, fill.rule(), state.canvas_rect)
                            >= OWN_FILL_COVERAGE
                    {
                        state.has_own_sheet = true;
                        return;
                    }
                }
            }

            let points = if abs_bbox.width() > 0.0 && abs_bbox.height() > 0.0 {
                box_five_points(abs_bbox)
            } else {
                path_five_points(path)
            };
            let ground = state.find_ground(&points);

            let short_side = abs_bbox.width().min(abs_bbox.height());
            let part = if eff_opacity >= 0.5
                && short_side <= MARK_MAX_RATIO * state.long_side
                && !(is_page_color && has_stroke)
            {
                PartKind::Mark
            } else {
                PartKind::Area
            };

            if eff_opacity >= 0.5 {
                new_fill_index = Some(state.earlier_fills.len());
                new_opaque_fill = Some(OpaqueFill {
                    abs_bbox,
                    geometry: FillGeometry::Path {
                        path: path.data().clone(),
                        inv_transform: path.abs_transform().invert(),
                        rule: fill.rule(),
                    },
                    is_page_color,
                    carries_anything: false,
                });
            }

            if let Some(slot) = slot_idx {
                state.usages.push(PaintUsage {
                    slot,
                    part,
                    eff_opacity,
                    ground,
                    has_stroke,
                    fill_index: new_fill_index,
                    own_opaque_fill: None,
                });
            }
        }
    }

    if let Some(stroke) = path.stroke() {
        let eff_opacity = group_opacity * stroke.opacity().get();
        if eff_opacity > 0.0 {
            if let Some(slot) = state.decode_slot(stroke.paint()) {
                let points = path_five_points(path);
                let ground = state.find_ground(&points);
                state.usages.push(PaintUsage {
                    slot,
                    part: PartKind::Line,
                    eff_opacity,
                    ground,
                    has_stroke: true,
                    fill_index: None,
                    own_opaque_fill,
                });
            }
        }
    }

    if let Some(opaque) = new_opaque_fill {
        state.earlier_fills.push(opaque);
    }
}

fn visit_text(text: &usvg::Text, group_opacity: f32, state: &mut WalkState<'_>) {
    state.drawn_shapes += 1;
    if state.drawn_shapes > MAX_DRAWN_SHAPES {
        state.exceeded_limit = true;
        return;
    }

    let abs_bbox = text.abs_bounding_box();
    let points = box_five_points(abs_bbox);

    for chunk in text.chunks() {
        for span in chunk.spans() {
            if !span.is_visible() {
                continue;
            }
            let slice = chunk.text().get(span.start()..span.end()).unwrap_or("");
            if slice.trim().is_empty() {
                continue;
            }
            if let Some(fill) = span.fill() {
                let eff_opacity = group_opacity * fill.opacity().get();
                if eff_opacity > 0.0 {
                    if let Some(slot) = state.decode_slot(fill.paint()) {
                        let ground = state.find_ground(&points);
                        state.usages.push(PaintUsage {
                            slot,
                            part: PartKind::Word,
                            eff_opacity,
                            ground,
                            has_stroke: span.stroke().is_some(),
                            fill_index: None,
                            own_opaque_fill: None,
                        });
                    }
                }
            }
            if let Some(stroke) = span.stroke() {
                let eff_opacity = group_opacity * stroke.opacity().get();
                if eff_opacity > 0.0 {
                    if let Some(slot) = state.decode_slot(stroke.paint()) {
                        let ground = state.find_ground(&points);
                        state.usages.push(PaintUsage {
                            slot,
                            part: PartKind::Line,
                            eff_opacity,
                            ground,
                            has_stroke: true,
                            fill_index: None,
                            own_opaque_fill: None,
                        });
                    }
                }
            }
        }
    }
}

fn path_can_have_fill(path: &Path, abs_bbox: Rect) -> bool {
    if abs_bbox.width() <= 0.0 || abs_bbox.height() <= 0.0 {
        return false;
    }
    let mut line_segments = 0usize;
    for seg in path.data().segments() {
        match seg {
            PathSegment::MoveTo(_) | PathSegment::Close => {}
            PathSegment::QuadTo(..) | PathSegment::CubicTo(..) => return true,
            PathSegment::LineTo(_) => {
                line_segments += 1;
                if line_segments >= 2 {
                    return true;
                }
            }
        }
    }
    false
}

fn box_five_points(r: Rect) -> [(f32, f32); 5] {
    let x = r.left();
    let y = r.top();
    let w = r.width();
    let h = r.height();
    [
        (x + 0.5 * w, y + 0.5 * h),
        (x + 0.25 * w, y + 0.25 * h),
        (x + 0.75 * w, y + 0.25 * h),
        (x + 0.25 * w, y + 0.75 * h),
        (x + 0.75 * w, y + 0.75 * h),
    ]
}

fn path_five_points(path: &Path) -> [(f32, f32); 5] {
    let ts = path.abs_transform();
    let mut segments: Vec<((f32, f32), (f32, f32), f32)> = Vec::new();
    let mut total_len = 0.0f32;

    let mut push_edge = |a: tiny_skia_path::Point, b: tiny_skia_path::Point| {
        let mut pa = a;
        let mut pb = b;
        ts.map_point(&mut pa);
        ts.map_point(&mut pb);
        let len = (pb.x - pa.x).hypot(pb.y - pa.y);
        if len > 1e-4 {
            total_len += len;
            segments.push(((pa.x, pa.y), (pb.x, pb.y), len));
        }
    };

    flatten_path_edges(path.data(), false, &mut push_edge);

    if segments.is_empty() || total_len <= 1e-4 {
        return box_five_points(path.abs_stroke_bounding_box());
    }

    let targets = [0.1, 0.3, 0.5, 0.7, 0.9];
    let mut out = [(0.0f32, 0.0f32); 5];
    for (slot, frac) in out.iter_mut().zip(targets) {
        let want = frac * total_len;
        let mut acc = 0.0f32;
        let mut chosen = segments[0].0;
        for &((ax, ay), (bx, by), len) in &segments {
            if acc + len >= want {
                let t = ((want - acc) / len).clamp(0.0, 1.0);
                chosen = (ax + (bx - ax) * t, ay + (by - ay) * t);
                break;
            }
            acc += len;
            chosen = (bx, by);
        }
        *slot = chosen;
    }
    out
}

fn rect_intersection_area(a: Rect, b: Rect) -> f32 {
    let left = a.left().max(b.left());
    let right = a.right().min(b.right());
    let top = a.top().max(b.top());
    let bottom = a.bottom().min(b.bottom());
    if right <= left || bottom <= top {
        0.0
    } else {
        (right - left) * (bottom - top)
    }
}

fn path_canvas_coverage(path: &Path, rule: FillRule, canvas: Rect) -> f32 {
    let Some(inv) = path.abs_transform().invert() else {
        return 0.0;
    };
    const GRID: usize = 10;
    let mut hits = 0usize;
    for gy in 0..GRID {
        let y = canvas.top() + (gy as f32 + 0.5) / GRID as f32 * canvas.height();
        for gx in 0..GRID {
            let x = canvas.left() + (gx as f32 + 0.5) / GRID as f32 * canvas.width();
            let mut pt = tiny_skia_path::Point::from_xy(x, y);
            inv.map_point(&mut pt);
            if path_contains_point(path.data(), pt.x, pt.y, rule) {
                hits += 1;
            }
        }
    }
    hits as f32 / (GRID * GRID) as f32
}

fn path_contains_point(path: &tiny_skia_path::Path, px: f32, py: f32, rule: FillRule) -> bool {
    let mut winding = 0i32;

    flatten_path_edges(path, true, &mut |a, b| {
        let (x0, y0) = (a.x, a.y);
        let (x1, y1) = (b.x, b.y);
        if y0 <= py && y1 > py {
            let x_cross = x0 + (py - y0) * (x1 - x0) / (y1 - y0);
            if x_cross > px {
                winding += 1;
            }
        } else if y0 > py && y1 <= py {
            let x_cross = x0 + (py - y0) * (x1 - x0) / (y1 - y0);
            if x_cross > px {
                winding -= 1;
            }
        }
    });

    match rule {
        FillRule::NonZero => winding != 0,
        FillRule::EvenOdd => (winding & 1) != 0,
    }
}

fn flatten_path_edges(
    path: &tiny_skia_path::Path,
    close_open_contours: bool,
    emit: &mut impl FnMut(tiny_skia_path::Point, tiny_skia_path::Point),
) {
    let mut start = tiny_skia_path::Point::zero();
    let mut cur = tiny_skia_path::Point::zero();
    let mut has_contour = false;

    for seg in path.segments() {
        match seg {
            PathSegment::MoveTo(p) => {
                if close_open_contours && has_contour && cur != start {
                    emit(cur, start);
                }
                start = p;
                cur = p;
                has_contour = true;
            }
            PathSegment::LineTo(p) => {
                emit(cur, p);
                cur = p;
            }
            PathSegment::QuadTo(p1, p2) => {
                const STEPS: usize = 8;
                let p0 = cur;
                let mut prev = p0;
                for s in 1..=STEPS {
                    let t = s as f32 / STEPS as f32;
                    let mt = 1.0 - t;
                    let x = mt * mt * p0.x + 2.0 * mt * t * p1.x + t * t * p2.x;
                    let y = mt * mt * p0.y + 2.0 * mt * t * p1.y + t * t * p2.y;
                    let next = tiny_skia_path::Point::from_xy(x, y);
                    emit(prev, next);
                    prev = next;
                }
                cur = p2;
            }
            PathSegment::CubicTo(p1, p2, p3) => {
                const STEPS: usize = 12;
                let p0 = cur;
                let mut prev = p0;
                for s in 1..=STEPS {
                    let t = s as f32 / STEPS as f32;
                    let mt = 1.0 - t;
                    let mt2 = mt * mt;
                    let t2 = t * t;
                    let x = mt2 * mt * p0.x
                        + 3.0 * mt2 * t * p1.x
                        + 3.0 * mt * t2 * p2.x
                        + t2 * t * p3.x;
                    let y = mt2 * mt * p0.y
                        + 3.0 * mt2 * t * p1.y
                        + 3.0 * mt * t2 * p2.y
                        + t2 * t * p3.y;
                    let next = tiny_skia_path::Point::from_xy(x, y);
                    emit(prev, next);
                    prev = next;
                }
                cur = p3;
            }
            PathSegment::Close => {
                if has_contour && cur != start {
                    emit(cur, start);
                }
                cur = start;
            }
        }
    }

    if close_open_contours && has_contour && cur != start {
        emit(cur, start);
    }
}

fn rgb_close(a: (u8, u8, u8), b: (u8, u8, u8)) -> bool {
    a.0.abs_diff(b.0) <= 1 && a.1.abs_diff(b.1) <= 1 && a.2.abs_diff(b.2) <= 1
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gpui::{Hsla, SvgRenderer, rgb};
    use theme::{hsla_to_oklab, hsla_to_oklch};
    use usvg::{Group, Node, Paint};

    use super::*;
    use crate::color::{blend_over, contrast, rgb_to_hsla};

    fn renderer() -> SvgRenderer {
        SvgRenderer::new(Arc::new(assets::Assets))
    }

    fn page(ground: u32, ink: u32, strength: f32) -> PageColors {
        PageColors {
            ground: rgb(ground).into(),
            ink: rgb(ink).into(),
            strength,
            is_print: false,
        }
    }

    fn dark_pages() -> [PageColors; 2] {
        [page(0x121314, 0xe4e3ec, 1.0), page(0x1c1d28, 0xe4e3ec, 1.0)]
    }

    fn light_pages() -> [PageColors; 2] {
        [page(0xffffff, 0x1b1b2b, 1.0), page(0xeeeff8, 0x1b1b2b, 1.0)]
    }

    fn collect_tree_paints(svg: &[u8], renderer: &SvgRenderer) -> (Vec<Hsla>, Vec<Hsla>) {
        fn walk(group: &Group, lines: &mut Vec<Hsla>, words: &mut Vec<Hsla>) {
            for node in group.children() {
                match node {
                    Node::Group(g) => walk(g, lines, words),
                    Node::Path(p) => {
                        if let Some(stroke) = p.stroke() {
                            if let Paint::Color(c) = stroke.paint() {
                                lines.push(rgb_to_hsla(c.red, c.green, c.blue));
                            }
                        }
                        if let Some(fill) = p.fill() {
                            if let Paint::Color(c) = fill.paint() {
                                lines.push(rgb_to_hsla(c.red, c.green, c.blue));
                            }
                        }
                    }
                    Node::Text(t) => {
                        for chunk in t.chunks() {
                            for span in chunk.spans() {
                                if let Some(fill) = span.fill() {
                                    if let Paint::Color(c) = fill.paint() {
                                        words.push(rgb_to_hsla(c.red, c.green, c.blue));
                                    }
                                }
                            }
                        }
                    }
                    Node::Image(_) => {}
                }
            }
        }

        let parsed = renderer.parse_svg(svg).expect("parse fitted SVG");
        let mut lines = Vec::new();
        let mut words = Vec::new();
        walk(parsed.tree().root(), &mut lines, &mut words);
        (lines, words)
    }

    fn hue_diff(a: f32, b: f32) -> f32 {
        let d = (a - b).abs() % 360.0;
        if d > 180.0 { 360.0 - d } else { d }
    }

    fn oklab_distance(a: Hsla, b: Hsla) -> f32 {
        let oa = hsla_to_oklab(a);
        let ob = hsla_to_oklab(b);
        ((oa.l - ob.l).powi(2) + (oa.a - ob.a).powi(2) + (oa.b - ob.b).powi(2)).sqrt()
    }

    #[test]
    fn dark_ink_on_nothing_can_be_read_on_a_dark_page() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100" fill="none" stroke="#1b1b2b" stroke-width="2">
<path d="M10 20H190"/>
<path d="M10 40H190"/>
<text x="20" y="80" fill="#1b1b2b" stroke="none" font-size="16">Hello</text>
</svg>"##;
        let orig_ok = hsla_to_oklch(rgb(0x1b1b2b).into());
        let r = renderer();
        for p in dark_pages() {
            let fitted = fit(svg.as_bytes(), &p, &r);
            assert_eq!(fitted.ground, Ground::Page);
            let (lines, words) = collect_tree_paints(&fitted.svg, &r);
            assert!(!lines.is_empty());
            assert!(!words.is_empty());
            for c in &lines {
                assert!(contrast(*c, p.ground) >= 3.0);
                let ok = hsla_to_oklch(*c);
                if ok.chroma > 0.01 {
                    assert!(hue_diff(ok.hue, orig_ok.hue) <= 3.0);
                }
            }
            for c in &words {
                assert!(contrast(*c, p.ground) >= 4.5);
                let ok = hsla_to_oklch(*c);
                if ok.chroma > 0.01 {
                    assert!(hue_diff(ok.hue, orig_ok.hue) <= 3.0);
                }
            }
        }
    }

    #[test]
    fn light_ink_on_nothing_can_be_read_on_a_light_page() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 300 120" fill="none" stroke-width="2">
<path d="M10 20H290" stroke="#e4e3ec"/>
<path d="M10 40H290" stroke="#87c8ff"/>
<path d="M10 60H290" stroke="#a9a8b8"/>
<text x="20" y="95" fill="#e4e3ec" font-size="16">Main</text>
<text x="100" y="95" fill="#87c8ff" font-size="16">Blue</text>
<text x="180" y="95" fill="#a9a8b8" font-size="16">Muted</text>
</svg>"##;
        let r = renderer();
        for p in light_pages() {
            let fitted = fit(svg.as_bytes(), &p, &r);
            assert_eq!(fitted.ground, Ground::Page);
            let (lines, words) = collect_tree_paints(&fitted.svg, &r);
            assert_eq!(lines.len(), 3);
            assert_eq!(words.len(), 3);
            for c in &lines {
                assert!(contrast(*c, p.ground) >= 3.0);
            }
            for c in &words {
                assert!(contrast(*c, p.ground) >= 4.5);
            }
        }
    }

    #[test]
    fn a_faint_guide_is_lifted_and_stays_the_faintest() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100" fill="none" stroke-width="2">
<path id="guide" d="M10 20H190" stroke="#3a3b4c"/>
<path id="main" d="M10 50H190" stroke="#e4e3ec"/>
</svg>"##;
        let p = page(0x121314, 0xe4e3ec, 1.0);
        let r = renderer();
        let fitted = fit(svg.as_bytes(), &p, &r);
        assert_eq!(fitted.ground, Ground::Page);
        let parsed = r.parse_svg(&fitted.svg).unwrap();
        let stroke_of = |id: &str| {
            let Node::Path(path) = parsed.tree().node_by_id(id).unwrap() else {
                panic!("expected path");
            };
            let Paint::Color(c) = path.stroke().unwrap().paint() else {
                panic!("expected color");
            };
            rgb_to_hsla(c.red, c.green, c.blue)
        };
        let guide = stroke_of("guide");
        let main = stroke_of("main");
        let guide_c = contrast(guide, p.ground);
        assert!(
            (LINE_MARK_AIM - 0.1..=LINE_MARK_AIM + 0.25).contains(&guide_c),
            "guide contrast was {guide_c}"
        );
        assert_eq!(hsla_to_rgb8(main), (0xe4, 0xe3, 0xec));
    }

    #[test]
    fn different_inks_stay_different() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100" fill="none" stroke-width="2">
<path id="a" d="M10 20H190" stroke="#182b4a"/>
<path id="b" d="M10 50H190" stroke="#4a182b"/>
<path id="c" d="M10 80H190" stroke="#184a2b"/>
</svg>"##;
        let p = page(0x121314, 0xe4e3ec, 1.0);
        let r = renderer();
        let fitted = fit(svg.as_bytes(), &p, &r);
        assert_eq!(fitted.ground, Ground::Page);
        let (lines, _) = collect_tree_paints(&fitted.svg, &r);
        assert_eq!(lines.len(), 3);
        for c in &lines {
            assert!(contrast(*c, p.ground) >= 3.0);
        }
        for i in 0..3 {
            for j in (i + 1)..3 {
                let d = oklab_distance(lines[i], lines[j]);
                assert!(d >= 0.03, "colors {i} and {j} too close: {d}");
            }
        }
    }

    #[test]
    fn words_on_their_own_box_stay() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 240 100">
<rect id="box" x="10" y="10" width="90" height="60" fill="#f0f0f0" stroke="none"/>
<text id="label" x="22" y="46" fill="#1b1b2b" stroke="none" font-size="16">Inside</text>
<path id="line" d="M120 40H230" fill="none" stroke="#1b1b2b" stroke-width="2"/>
</svg>"##;
        let p = page(0x121314, 0xe4e3ec, 1.0);
        let r = renderer();
        let fitted = fit(svg.as_bytes(), &p, &r);
        assert_eq!(fitted.ground, Ground::Page);
        let parsed = r.parse_svg(&fitted.svg).unwrap();

        let Node::Path(box_node) = parsed.tree().node_by_id("box").unwrap() else {
            panic!("box");
        };
        let Paint::Color(box_c) = box_node.fill().unwrap().paint() else {
            panic!("box fill");
        };
        assert_eq!((box_c.red, box_c.green, box_c.blue), (0xf0, 0xf0, 0xf0));

        let Node::Text(text_node) = parsed.tree().node_by_id("label").unwrap() else {
            panic!("label");
        };
        let Paint::Color(text_c) = text_node.chunks()[0].spans()[0].fill().unwrap().paint() else {
            panic!("text fill");
        };
        assert_eq!((text_c.red, text_c.green, text_c.blue), (0x1b, 0x1b, 0x2b));

        let Node::Path(line_node) = parsed.tree().node_by_id("line").unwrap() else {
            panic!("line");
        };
        let Paint::Color(line_c) = line_node.stroke().unwrap().paint() else {
            panic!("line stroke");
        };
        let line_hsla = rgb_to_hsla(line_c.red, line_c.green, line_c.blue);
        assert!(contrast(line_hsla, p.ground) >= 3.0);
    }

    #[test]
    fn a_sheet_of_its_own_is_left_alone() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100">
<rect x="0" y="0" width="200" height="100" fill="#ffffff"/>
<path d="M10 50H190" fill="none" stroke="#1b1b2b" stroke-width="2"/>
</svg>"##;
        let p = page(0x121314, 0xe4e3ec, 1.0);
        let fitted = fit(svg.as_bytes(), &p, &renderer());
        assert_eq!(fitted.ground, Ground::Own);
        assert_eq!(fitted.svg, svg.as_bytes());
    }

    #[test]
    fn an_embedded_photo_is_left_alone() {
        // 1x1 opaque blue PNG as base64.
        let png_b64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgYPgPAAEDAQAIicLsAAAAAElFTkSuQmCC";
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
<image x="0" y="0" width="100" height="100" href="data:image/png;base64,{png_b64}"/>
<path d="M10 50H90" fill="none" stroke="#1b1b2b" stroke-width="2"/>
</svg>"##
        );
        let p = page(0x121314, 0xe4e3ec, 1.0);
        let fitted = fit(svg.as_bytes(), &p, &renderer());
        assert_eq!(fitted.ground, Ground::Own);
        assert_eq!(fitted.svg, svg.as_bytes());
    }

    #[test]
    fn a_part_used_twice_keeps_the_ink_of_each_place() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100" fill="none" stroke-width="2">
<defs><path id="seg" d="M10 0H90"/></defs>
<g stroke="#1b1b2b"><use href="#seg" y="25"/></g>
<g stroke="#e4e3ec"><use href="#seg" y="75"/></g>
</svg>"##;
        let p = page(0x121314, 0xe4e3ec, 1.0);
        let r = renderer();
        let fitted = fit(svg.as_bytes(), &p, &r);
        assert_eq!(fitted.ground, Ground::Page);
        let (lines, _) = collect_tree_paints(&fitted.svg, &r);
        assert_eq!(lines.len(), 2);
        let c0 = hsla_to_rgb8(lines[0]);
        let c1 = hsla_to_rgb8(lines[1]);
        assert_ne!(c0, c1, "the two uses should keep distinct inks");
        assert!(contrast(lines[0], p.ground) >= 3.0);
        assert_eq!(c1, (0xe4, 0xe3, 0xec));
    }

    #[test]
    fn the_whole_way_of_an_invented_cart() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100" width="200" height="100">
<style>
svg{--ink:#e4e3ec;--page:#1c1d28;fill:none;stroke:var(--ink);stroke-width:2}
@media (prefers-color-scheme:light){svg{--ink:#1b1b2b;--page:#eeeff8}}
.paper{fill:var(--page)}
</style>
<path d="M10 10H60V70H10Z"/>
<path class="paper" d="M70 10H180V66H70Z"/>
<path class="paper" d="M70 72H180V80H70Z"/>
</svg>"##;
        let r = renderer();
        for (p, expected_ink) in [
            (page(0x121314, 0xe4e3ec, 1.0), (0xe4u8, 0xe3u8, 0xecu8)),
            (page(0xffffff, 0x1b1b2b, 1.0), (0x1bu8, 0x1bu8, 0x2bu8)),
        ] {
            let fitted = fit(svg.as_bytes(), &p, &r);
            assert_eq!(fitted.ground, Ground::Page);
            let img = r.render_single_frame(&fitted.svg, 1.0).unwrap();
            let bytes = img.as_bytes(0).unwrap();
            let size = img.size(0);
            let w = i32::from(size.width) as usize;
            let scale = w / 200;
            let pixel_at = |x: usize, y: usize| -> (u8, u8, u8, u8) {
                let px = x * scale;
                let py = y * scale;
                let off = (py * w + px) * 4;
                // Straight BGRA
                (bytes[off + 2], bytes[off + 1], bytes[off], bytes[off + 3])
            };

            // Inside the open shape (left rectangle): must stay transparent (not filled).
            let (_, _, _, open_a) = pixel_at(35, 40);
            assert_eq!(open_a, 0, "open shape must not be filled");

            // Inside the .paper box and thin .paper chassis beam: must match page ground.
            let expected_ground = hsla_to_rgb8(p.ground);
            for (bx, by) in [(125, 38), (125, 76)] {
                let (pr, pg, pb, pa) = pixel_at(bx, by);
                assert_eq!(pa, 255);
                assert!(
                    rgb_close((pr, pg, pb), expected_ground),
                    "paper interior at ({bx},{by}) ({pr},{pg},{pb}) != page ground {expected_ground:?}"
                );
            }

            // On the box's top edge (x=125, y=10): must match ink.
            let (er, eg, eb, ea) = pixel_at(125, 10);
            assert!(ea > 200, "edge should be drawn");
            assert!(
                rgb_close((er, eg, eb), expected_ink),
                "edge ({er},{eg},{eb}) != ink {expected_ink:?}"
            );
        }
    }

    #[test]
    fn what_can_be_read_already_is_drawn_from_its_own_bytes() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
<path d="M10 50H90" fill="none" stroke="#e4e3ec" stroke-width="2"/>
<text x="10" y="80" fill="#e4e3ec" font-size="16">Clear</text>
</svg>"##;
        let p = page(0x121314, 0xe4e3ec, 1.0);
        let fitted = fit(svg.as_bytes(), &p, &renderer());
        assert_eq!(fitted.ground, Ground::Page);
        assert_eq!(fitted.svg, svg.as_bytes());
    }

    #[test]
    fn strength_counts() {
        // #656674 on #121314 has ~3.2 contrast at strength 1.0, but drops below 3.0 at strength 0.82.
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100" fill="none" stroke-width="2">
<path d="M10 30H90" stroke="#656674"/>
<path d="M10 70H90" stroke="#e4e3ec"/>
</svg>"##;
        let p = page(0x121314, 0xe4e3ec, 0.82);
        let r = renderer();
        let orig = rgb(0x656674).into();
        assert!(contrast(orig, p.ground) >= 3.0);
        assert!(contrast(blend_over(orig, p.strength, p.ground), p.ground) < 3.0);

        let fitted = fit(svg.as_bytes(), &p, &r);
        let (lines, _) = collect_tree_paints(&fitted.svg, &r);
        for c in lines {
            let shown = blend_over(c, p.strength, p.ground);
            assert!(
                contrast(shown, p.ground) >= 3.0,
                "contrast at strength 0.82 was {}",
                contrast(shown, p.ground)
            );
        }
    }
}
