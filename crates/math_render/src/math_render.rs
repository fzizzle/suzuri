//! Crate for rendering LaTeX math strings to SVG strings.
//!
//! The entrypoint to this crate is [`render_to_svg`]. It mirrors the shape of
//! [`mermaid_render`](../../mermaid_render), the fork's other "embedded
//! technical content" renderer, so both feed the same `usvg`/`resvg`
//! rasterization path in `gpui`.
//!
//! Rendering goes through [RaTeX](https://github.com/erweixin/RaTeX), a
//! KaTeX-compatible math engine written in Rust: `ratex-parser` parses the
//! LaTeX, `ratex-layout` lays it out into a display list, and `ratex-svg`
//! exports that list to SVG.
//!
//! Two properties of the emitted SVG matter to callers:
//!
//! 1. Glyphs are emitted as `<path>` outlines rather than `<text>` elements
//!    (via [`ratex_svg::SvgOptions::embed_glyphs`] plus the `embed-fonts`
//!    feature). `usvg` therefore needs no font database to rasterize the
//!    result, and output does not shift with the user's installed fonts.
//! 2. The returned [`RenderedMath`] carries `width_em`, `height_em` and
//!    `depth_em` alongside the SVG, so a caller can size and place the element
//!    without rasterizing first. Inline math has to sit on the surrounding
//!    text's baseline, and an SVG alone cannot say where within its box that
//!    baseline falls; callers offset by `depth_em` to align it. Both include
//!    a small margin ([`EDGE_EM`]) that is part of the picture, so that ink
//!    reaching past the typesetter's box is not cut off.
//! 3. Glyph outlines are stroked as well as filled, by [`GLYPH_WEIGHT_EM`], to
//!    make up the weight a coverage-only rasterizer loses against a browser's
//!    gamma-corrected text blending.
//!
//! Keeping the engine behind this crate boundary is deliberate: `math_render`
//! is the only place that names RaTeX, so swapping engines does not reach into
//! the editor.

mod colors;
mod cover_rows;
mod equation_numbers;
mod font_spacing;
mod literal_text;
mod more_commands;
mod number_check;
mod open_row;
mod pieces;
mod relations;
mod row_places;
mod sign_places;
mod struck;
mod units;

pub use colors::{ColorLayer, Ink};
pub use cover_rows::{cover_rows, row_count, row_starts};
pub use equation_numbers::{NUMBER_GAP_EM, NumbersPlace};
pub use number_check::{NumberMismatch, check_numbers, count_checked_pairs};
pub use open_row::{
    Caret, DrawnRow, OpenRows, RowEdit, RowKind, WrittenRow, draw_row, next_open_row, rows_to_open,
};
pub use pieces::{Area, Pieces, Sign, cut};
pub use relations::{
    BOX_EM, FirstRow, Redrawn, Relation, cut_at_relations, is_chain, unnumbered_result, without_box,
};
pub use row_places::RowPlace;
pub use sign_places::{DrawnSign, Letter, sign_places, source_position};

use anyhow::{Context as _, Result};
use gpui::{Hsla, Rgba};
use ratex_layout::{LayoutBox, LayoutOptions, layout, to_display_list};
use ratex_parser::ParseNode;
use ratex_svg::{SvgOptions, render_to_svg as ratex_render_to_svg};
use ratex_types::{display_item::DisplayList, math_style::MathStyle as RatexMathStyle};

/// Whether a formula was written inline in a paragraph or as its own block.
///
/// This selects TeX's math style, which is not merely cosmetic: display style
/// sets limits above and below large operators and uses full-size fractions,
/// while text style tucks limits beside the operator and shrinks fractions so
/// the formula fits within a line of prose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MathStyle {
    /// `$...$` — sized to sit within a line of prose.
    #[default]
    Inline,
    /// `$$...$$` — sized to stand alone on its own lines.
    Display,
}

impl From<MathStyle> for RatexMathStyle {
    fn from(style: MathStyle) -> Self {
        match style {
            MathStyle::Inline => RatexMathStyle::Text,
            MathStyle::Display => RatexMathStyle::Display,
        }
    }
}

/// Theme and sizing inputs for a single formula.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MathTheme {
    /// Color of the rendered glyphs, normally the editor's foreground color.
    ///
    /// A caller that paints the result through an alpha mask (as `gpui`'s
    /// `svg()` element does) never sees this, because the mask keeps only
    /// coverage.
    pub text_color: Hsla,
    /// Em size in SVG user units — the coordinate scale the document is laid
    /// out in. The outlines are vectors, so the value does not bound the
    /// quality of any later rasterization; it only sets the precision of the
    /// emitted coordinates, and the scale [`GLYPH_WEIGHT_EM`] is measured in.
    pub font_size: f32,
}

impl Default for MathTheme {
    fn default() -> Self {
        Self {
            text_color: gpui::black(),
            font_size: 40.0,
        }
    }
}

/// A rendered formula, plus the metrics needed to place it.
#[derive(Debug, Clone, PartialEq)]
pub struct RenderedMath {
    /// A standalone SVG document with glyphs as `<path>` outlines.
    pub svg: String,
    /// The same apart by its colours, if some of it does not have the colour of the text or is
    /// a frame.
    pub colored: Option<Ink>,
    /// Width of the picture, in em, which includes a small margin on both
    /// sides (see [`EDGE_EM`]). Callers size the element with this rather
    /// than rasterizing first to read the image's aspect ratio. Of a formula
    /// with `numbers` it is that of the part without them.
    pub width_em: f32,
    /// Distance from the baseline to the top of the picture, in em, margin
    /// included.
    pub height_em: f32,
    /// Distance from the baseline to the bottom of the picture, in em, margin
    /// included.
    ///
    /// Just the margin for a formula that sits entirely on the baseline
    /// (`E = mc^2`); more when something descends below it (`\frac{a}{b}`).
    pub depth_em: f32,
    /// Where each row that [`row_starts`] finds in the source is drawn, top to
    /// bottom. Empty when the formula has no rows, or they cannot be told
    /// apart in the drawing.
    pub rows: Vec<RowPlace>,
    pub first_row: FirstRow,
    /// The part of the picture behind the formula with its numbers. Only a
    /// display formula has an edge of the page to put them at.
    pub numbers: Option<NumbersPlace>,
    /// Commands the engine did not know, each once with its leading `\`, drawn
    /// in code letters where they stood.
    pub unknown: Vec<String>,
}

impl RenderedMath {
    /// The width of all of the picture, in em.
    pub fn picture_width_em(&self) -> f32 {
        self.numbers
            .map_or(self.width_em, |numbers| numbers.right_em)
    }

    /// The fraction of the image's total height that sits below the baseline.
    ///
    /// Callers position inline math by shifting it down by this fraction of
    /// the image height, which puts the formula's baseline on the text's.
    pub fn baseline_fraction(&self) -> f32 {
        let total = self.height_em + self.depth_em;
        if total > 0.0 {
            self.depth_em / total
        } else {
            0.0
        }
    }
}

/// Renders a LaTeX math string to SVG.
///
/// `source` is the formula body *without* its `$` delimiters. Errors are
/// returned rather than panicking, because callers re-render on every
/// keystroke and a half-typed formula is the common case, not the exception.
pub fn render_to_svg(source: &str, style: MathStyle, theme: &MathTheme) -> Result<RenderedMath> {
    render_weighted(source, style, theme, GLYPH_WEIGHT_EM)
}

/// [`render_to_svg`] for paper, where nothing is lost that thicker outlines would have to make up.
pub fn render_for_paper(source: &str, style: MathStyle, theme: &MathTheme) -> Result<RenderedMath> {
    render_weighted(source, style, theme, 0.)
}

/// [`render_to_svg`] with the outline thickening left open, so a test can
/// measure what the compensation is worth against the raw engine output.
fn render_weighted(
    source: &str,
    style: MathStyle,
    theme: &MathTheme,
    weight_em: f64,
) -> Result<RenderedMath> {
    let read = read_to_draw(source)?;
    let (root, display_list) = lay_out(&read.nodes, style, theme);
    let edge = EDGE_EM as f32;
    let split = match style {
        MathStyle::Display => equation_numbers::split(&read.nodes, &root),
        MathStyle::Inline => None,
    };
    let picture_width_em = display_list.width as f32 + 2.0 * edge;
    Ok(RenderedMath {
        svg: svg_of(&display_list, theme, weight_em),
        colored: colors::colored(&display_list, theme, weight_em),
        width_em: split.map_or(picture_width_em, |(width, _)| width as f32 + 2.0 * edge),
        numbers: split.map(|(_, left)| NumbersPlace {
            left_em: left as f32,
            right_em: picture_width_em,
            baseline_em: equation_numbers::first_baseline(&display_list, left) + edge,
        }),
        height_em: display_list.height as f32 + edge,
        depth_em: display_list.depth as f32 + edge,
        rows: rows_in_picture(source, &root, &display_list),
        first_row: relations::first_row(source, &root, &display_list),
        unknown: read.unknown,
    })
}

/// A formula as it is parsed to be drawn.
fn parse_to_draw(source: &str) -> Result<Vec<ParseNode>> {
    read_to_draw(source).map(|read| read.nodes)
}

fn read_to_draw(source: &str) -> Result<literal_text::Read> {
    let mut read = literal_text::read(source)
        .map_err(|error| anyhow::anyhow!("{}", error.message))
        .context("parsing LaTeX math")?;
    prepare(&mut read.nodes);
    Ok(read)
}

/// The drawing and the copy that finds the places of signs must agree.
fn prepare(nodes: &mut Vec<ParseNode>) {
    font_spacing::space_operators_in_fonts(nodes);
    equation_numbers::set_apart(nodes);
    for node in nodes {
        row_places::space_rows(node);
    }
}

pub(crate) fn lay_out_boxes(nodes: &[ParseNode], options: &LayoutOptions) -> LayoutBox {
    let mut root = layout(nodes, options);
    struck::draw_lines(&mut root);
    root
}

fn lay_out(nodes: &[ParseNode], style: MathStyle, theme: &MathTheme) -> (LayoutBox, DisplayList) {
    let options = LayoutOptions {
        style: style.into(),
        color: hsla_to_ratex_color(theme.text_color),
        ..Default::default()
    };
    let root = lay_out_boxes(nodes, &options);
    let display_list = to_display_list(&root);
    (root, display_list)
}

/// The SVG document of what was laid out.
fn svg_of(display_list: &DisplayList, theme: &MathTheme, weight_em: f64) -> String {
    let with_frames = colors::with_drawn_frames(display_list, theme);
    let svg = ratex_render_to_svg(
        with_frames.as_ref().unwrap_or(display_list),
        &SvgOptions {
            font_size: theme.font_size as f64,
            // Ink reaches a little past the typesetter's box (curves, the
            // thickened outlines) and the picture cuts it off at its edge.
            // The margin is part of the picture, and every metric says so,
            // which keeps the baseline where `depth_em` puts it.
            padding: EDGE_EM * theme.font_size as f64,
            stroke_width: 0.024 * theme.font_size as f64,
            embed_glyphs: true,
            ..Default::default()
        },
    );
    thicken_outlines(&svg, weight_em * theme.font_size as f64)
}

/// The rows of a formula, measured from the top left of its picture.
fn rows_in_picture(source: &str, root: &LayoutBox, display_list: &DisplayList) -> Vec<RowPlace> {
    row_places::row_places(source, root, display_list)
        .into_iter()
        .map(|row| row.moved(EDGE_EM as f32))
        .collect()
}

/// Margin around the typesetter's box on every side, in em, drawn as part of
/// the picture. Measured over a wide range of formulas, ink reaches at most
/// 0.042 em past the box (below it, for `\mathcal{F}` and `\nabla`), and at
/// most 0.03 em on the other sides; this leaves a little more than that.
pub const EDGE_EM: f64 = 0.05;

/// Extra outline width, as a fraction of an em, added to every glyph.
///
/// `resvg` antialiases by coverage alone, while a browser's text rasterizer
/// blends in a gamma-corrected space that darkens partial coverage. Rendering
/// the same formula both ways at the same size and measuring ink per unit
/// area puts KaTeX-in-Chrome 19% heavier than the plain coverage raster, which
/// is why formulas read as washed out beside the prose around them. Stroking
/// each outline by this much restores the missing weight (measured at +20%);
/// `outline_thickening_restores_browser_glyph_weight` pins the ratio.
const GLYPH_WEIGHT_EM: f64 = 0.012;

/// Strokes every filled glyph outline in its own fill colour, widening it by
/// `stroke_width` user units.
///
/// Each outline carries its colour in its own `fill`, so the stroke is taken
/// from the element rather than re-derived from the theme — the two must match
/// exactly or the stroke shows up as a halo.
fn thicken_outlines(svg: &str, stroke_width: f64) -> String {
    if stroke_width <= 0.0 {
        return svg.to_string();
    }
    const STROKE_NONE: &str = r#"stroke="none""#;
    let mut out = String::with_capacity(svg.len() + svg.len() / 4);
    let mut rest = svg;
    while let Some(element_start) = rest.find("<path ") {
        let after_tag = element_start + "<path ".len();
        let element_end = rest[after_tag..]
            .find('>')
            .map_or(rest.len(), |offset| after_tag + offset);
        let element = &rest[after_tag..element_end];

        match fill_paint(element).filter(|_| element.contains(STROKE_NONE)) {
            Some(paint) => {
                out.push_str(&rest[..after_tag]);
                out.push_str(&element.replace(
                    STROKE_NONE,
                    &format!(
                        r#"stroke="{paint}" stroke-width="{stroke_width}" stroke-linejoin="round""#
                    ),
                ));
            }
            None => out.push_str(&rest[..element_end]),
        }
        rest = &rest[element_end..];
    }
    out.push_str(rest);
    out
}

/// The value of an element's `fill` attribute, unless it paints nothing.
fn fill_paint(element: &str) -> Option<&str> {
    let after = element.split_once(r#"fill=""#)?.1;
    let paint = after.split_once('"')?.0;
    (paint != "none").then_some(paint)
}

fn hsla_to_ratex_color(color: Hsla) -> ratex_types::color::Color {
    let Rgba { r, g, b, a } = Rgba::from(color);
    ratex_types::color::Color { r, g, b, a }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rasterizer is given no font database, so any `<text>` element would
    /// silently render as nothing. Everything must be outlines.
    #[test]
    fn glyphs_are_outlines_not_text_elements() {
        for source in [
            r"E = mc^2",
            r"\int_0^\infty e^{-x^2}\,dx",
            r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}",
            r"\sqrt{\frac{1}{1 + \sqrt{x}}}",
        ] {
            let rendered = render_to_svg(source, MathStyle::Display, &MathTheme::default())
                .expect("formula should render");
            assert!(
                !rendered.svg.contains("<text"),
                "{source:?} emitted a <text> element, which needs font resolution"
            );
            assert!(
                rendered.svg.contains("<path"),
                "{source:?} emitted no glyph outlines"
            );
        }
    }

    /// Pins the property the whole pipeline depends on: `usvg` can parse the
    /// output with a default (empty) font database.
    #[test]
    fn output_parses_with_usvg_and_no_fontdb() {
        let rendered = render_to_svg(
            r"\sum_{i=1}^{n} i = \frac{n(n+1)}{2}",
            MathStyle::Display,
            &MathTheme::default(),
        )
        .expect("formula should render");

        let tree = usvg::Tree::from_str(&rendered.svg, &usvg::Options::default())
            .expect("usvg should parse the SVG without a font database");
        assert!(tree.size().width() > 0.0 && tree.size().height() > 0.0);
    }

    /// Rasterizes at `scale` and returns mean coverage per pixel — the "ink"
    /// measure that distinguishes heavier strokes from a bigger formula.
    fn ink_density(svg: &str, scale: f32) -> f32 {
        let tree = usvg::Tree::from_str(svg, &usvg::Options::default())
            .expect("usvg should parse the SVG");
        let size = tree.size();
        let (width, height) = (
            (size.width() * scale).ceil() as u32,
            (size.height() * scale).ceil() as u32,
        );
        let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height).expect("non-empty pixmap");
        resvg::render(
            &tree,
            resvg::tiny_skia::Transform::from_scale(
                width as f32 / size.width(),
                height as f32 / size.height(),
            ),
            &mut pixmap.as_mut(),
        );
        let ink: f32 = pixmap
            .pixels()
            .iter()
            .map(|pixel| pixel.alpha() as f32 / 255.0)
            .sum();
        ink / (width * height) as f32
    }

    /// The reason [`GLYPH_WEIGHT_EM`] exists. Measured against KaTeX rendered
    /// in Chrome at the same size, a plain coverage raster is 19% light; this
    /// pins the compensation to that neighbourhood, so a future engine change
    /// that already emits heavier outlines shows up as a failure here rather
    /// than as visibly bold math.
    #[test]
    fn outline_thickening_restores_browser_glyph_weight() {
        let source = r"E(S) = \sum_{i=1}^{c} -p_i \log_2 p_i";
        let theme = MathTheme::default();
        let thickened = render_weighted(source, MathStyle::Display, &theme, GLYPH_WEIGHT_EM)
            .expect("formula should render")
            .svg;
        let plain = render_weighted(source, MathStyle::Display, &theme, 0.0)
            .expect("formula should render")
            .svg;
        assert!(
            plain.contains(r#"stroke="none""#) && !thickened.contains(r#"stroke="none""#),
            "thickening should replace the engine's own `stroke=\"none\"`"
        );

        let ratio = ink_density(&thickened, 1.0) / ink_density(&plain, 1.0);
        assert!(
            (1.1..=1.3).contains(&ratio),
            "thickening changed ink by {ratio:.3}x, expected roughly 1.2x"
        );
    }

    /// The element is sized from `width_em` without rasterizing, so it has to
    /// agree with the SVG the same call returns, or formulas get letterboxed.
    #[test]
    fn width_em_matches_the_svg_aspect_ratio() {
        for source in [
            r"E = mc^2",
            r"\sum_{i=1}^{n} i = \frac{n(n+1)}{2}",
            r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}",
        ] {
            let rendered = render_to_svg(source, MathStyle::Display, &MathTheme::default())
                .expect("formula should render");
            let tree = usvg::Tree::from_str(&rendered.svg, &usvg::Options::default())
                .expect("usvg should parse the SVG");
            let svg_aspect = tree.size().width() / tree.size().height();
            let metric_aspect = rendered.width_em / (rendered.height_em + rendered.depth_em);
            assert!(
                (svg_aspect - metric_aspect).abs() / svg_aspect < 0.02,
                "{source:?}: metrics say {metric_aspect:.4}, SVG says {svg_aspect:.4}"
            );
        }
    }

    #[test]
    fn depth_distinguishes_descending_formulas() {
        let flat = render_to_svg("E = mc^2", MathStyle::Inline, &MathTheme::default())
            .expect("formula should render");
        let descending = render_to_svg(r"\frac{a}{b}", MathStyle::Inline, &MathTheme::default())
            .expect("formula should render");

        // Only the margin is below the baseline.
        assert_eq!(flat.depth_em, EDGE_EM as f32);
        assert!(descending.depth_em > EDGE_EM as f32);
        assert!(descending.baseline_fraction() > flat.baseline_fraction());
    }

    /// Inline style must be visibly more compact than display style, otherwise
    /// formulas in prose blow up the line height.
    #[test]
    fn inline_style_is_more_compact_than_display() {
        let source = r"\sum_{i=1}^{n} i";
        let inline = render_to_svg(source, MathStyle::Inline, &MathTheme::default())
            .expect("formula should render");
        let display = render_to_svg(source, MathStyle::Display, &MathTheme::default())
            .expect("formula should render");

        let inline_total = inline.height_em + inline.depth_em;
        let display_total = display.height_em + display.depth_em;
        assert!(
            inline_total < display_total,
            "inline {inline_total} should be shorter than display {display_total}"
        );
    }

    /// Live preview re-renders on every keystroke, so partial input arrives
    /// constantly. It must produce an error, never a panic.
    #[test]
    fn malformed_input_errors_without_panicking() {
        for source in [
            r"\frac{a}{",
            r"\begin{pmatrix} a",
            r"\nosuchcommand{x}",
            "",
            "^",
        ] {
            let result = render_to_svg(source, MathStyle::Inline, &MathTheme::default());
            // Either outcome is fine; not unwinding is the point.
            drop(result);
        }
    }

    /// Formulas whose ink reaches furthest past their box, and the usual ones.
    const REACH_SOURCES: &[&str] = &[
        r"M_{max} = \frac{qL^2}{8}",
        r"\frac{1}{8}",
        r"\frac{0}{S}",
        r"\frac{a}{g}",
        r"\frac{x}{y}",
        r"\frac{8}{0}",
        r"\int_0^\infty e^{-x^2}\,dx",
        r"\int_{a}^{b} f(x)\,dx",
        r"\int_{0}^{1} g",
        r"\oint_S",
        r"\iint_D",
        r"\sum_{i=1}^{n} i",
        r"\prod_{k=0}^{8} k",
        r"\lim_{x \to 0} f(x)",
        r"\max_{S} g",
        r"x_i^2",
        r"a_{8}",
        r"x^{0}",
        r"y_g",
        r"e^{S}",
        r"\sqrt{8}",
        r"\sqrt{x^2+y^2}",
        r"\sqrt[3]{S}",
        r"\vec{v}",
        r"\hat{x}",
        r"\hat{y}",
        r"\bar{g}",
        r"\dot{f}",
        r"\tilde{S}",
        r"\widehat{ABC}",
        r"\left( \frac{a}{b} \right)",
        r"\left[ \sum_i x_i \right]",
        r"\left\{ \frac{S}{8} \right\}",
        r"\left| x \right|",
        r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}",
        r"\begin{bmatrix} 8 & 0 \\ S & g \end{bmatrix}",
        r"\begin{aligned} a &= b \\ &= \frac{c}{8} \end{aligned}",
        r"\begin{cases} x & 8 \\ y & 0 \end{cases}",
        r"\underbrace{a+b+c}_{S}",
        r"\overbrace{a+b}^{8}",
        r"\overline{AB}",
        r"\underline{g}",
        r"f",
        r"j",
        r"W",
        r"f(x) = j W",
        r"\mathcal{F}",
        r"\mathbb{R}",
        r"\mathbf{W}",
        r"\mathrm{d}f",
        r"\alpha \beta \gamma \delta",
        r"\xi \zeta \psi \phi",
        r"\Gamma \Psi \Omega",
        r"\nabla \partial \hbar",
        r"\infty",
        r"\to \Rightarrow \mapsto",
        r"\xrightarrow{8}",
        r"\binom{n}{k}",
        r"\boxed{S}",
        r"\text{Sg} 8",
        r"E = mc^2",
        r"\sin\theta \cos\phi",
        r"\ell \wp \Re",
    ];

    /// Whether the outermost pixels of the picture, rasterised at 200 pixels
    /// to the em, are empty on each side: [left, top, right, bottom].
    fn edges_are_empty(rendered: &RenderedMath) -> [bool; 4] {
        let tree = usvg::Tree::from_str(&rendered.svg, &usvg::Options::default())
            .expect("usvg should parse the SVG");
        // The size is in points, which usvg takes as 4/3 pixels.
        let scale = 200.0 / (MathTheme::default().font_size * 4.0 / 3.0);
        let (width, height) = (
            (tree.size().width() * scale).round() as u32,
            (tree.size().height() * scale).round() as u32,
        );
        let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height).expect("non-empty pixmap");
        resvg::render(
            &tree,
            resvg::tiny_skia::Transform::from_scale(
                width as f32 / tree.size().width(),
                height as f32 / tree.size().height(),
            ),
            &mut pixmap.as_mut(),
        );
        let alpha = |x: u32, y: u32| pixmap.pixel(x, y).expect("inside").alpha();
        [
            (0..height).all(|y| alpha(0, y) == 0),
            (0..width).all(|x| alpha(x, 0) == 0),
            (0..height).all(|y| alpha(width - 1, y) == 0),
            (0..width).all(|x| alpha(x, height - 1) == 0),
        ]
    }

    /// Curves and the thickened outlines reach past the typesetter's box, and
    /// the picture used to end exactly there, so the last row of pixels was
    /// cut (the foot of the 8 in `\frac{qL^2}{8}`).
    #[test]
    fn nothing_is_drawn_past_the_edge_of_the_picture() {
        let theme = MathTheme::default();
        for style in [MathStyle::Inline, MathStyle::Display] {
            for source in REACH_SOURCES {
                let rendered = render_to_svg(source, style, &theme).expect("formula should render");
                assert_eq!(
                    edges_are_empty(&rendered),
                    [true; 4],
                    "{source:?} ({style:?}) is cut at [left, top, right, bottom]"
                );
            }
        }
    }

    /// The margin is part of the picture, so the baseline is placed by the
    /// engine's depth plus the margin, and the engine's depth is unchanged.
    #[test]
    fn the_baseline_stays_where_the_engine_puts_it() {
        let edge = EDGE_EM as f32;
        for (source, depth) in [
            (r"E = mc^2", 0.0),
            (r"\sum_{i=1}^{n} i = \frac{n(n+1)}{2}", 1.357669),
            (r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}", 0.95003),
        ] {
            let rendered = render_to_svg(source, MathStyle::Display, &MathTheme::default())
                .expect("formula should render");
            let total = rendered.height_em + rendered.depth_em;
            let below = rendered.baseline_fraction() * total - edge;
            assert!(
                (below - depth).abs() < 1e-4,
                "{source}: {below} was {depth}"
            );
        }
    }
}
