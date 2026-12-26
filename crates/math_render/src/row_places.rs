//! Where the rows of a derivation are drawn, so that a caller can point at one
//! of them.

use ratex_layout::{LayoutBox, layout_box::BoxContent};
use ratex_parser::{ParseNode, parse_node::Measurement};
use ratex_types::display_item::{DisplayItem, DisplayList};

use crate::{cover_rows::blank_rows_of_only_environment, sign_places::extent};

/// Where a row of a formula is drawn, in em from the top left of the picture
/// (margin included). `row_places` itself measures from the typesetter's box;
/// `render_to_svg` adds the margin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowPlace {
    pub top_em: f32,
    pub bottom_em: f32,
    /// Where its first sign starts.
    pub left_em: f32,
    pub baseline_em: f32,
    /// Where its first `&` is: the end of the first column.
    pub axis_em: f32,
    /// Where the columns end. An equation number stands behind that.
    pub right_em: f32,
    /// From the top to the bottom of what is drawn in it.
    pub ink_top_em: f32,
    pub ink_bottom_em: f32,
}

impl RowPlace {
    /// The same row, measured from a point that is `by` further up and to the left.
    pub(crate) fn moved(self, by: f32) -> Self {
        Self {
            top_em: self.top_em + by,
            bottom_em: self.bottom_em + by,
            left_em: self.left_em + by,
            baseline_em: self.baseline_em + by,
            axis_em: self.axis_em + by,
            right_em: self.right_em + by,
            ink_top_em: self.ink_top_em + by,
            ink_bottom_em: self.ink_bottom_em + by,
        }
    }
}

/// Make room before the final layout, so that a brace or a box grows with its rows.
pub(crate) fn space_rows(node: &mut ParseNode) {
    for child in crate::font_spacing::children(node) {
        space_rows(child);
    }
    // The parser switches off both outside gaps for a matrix. Keep its
    // column spacing, but leave a little room inside each delimiter.
    if let ParseNode::LeftRight {
        body, left, right, ..
    } = node
        && left != "."
        && right != "."
        && let [
            ParseNode::Array {
                cols: Some(columns),
                hskip_before_and_after: padding @ Some(false),
                col_separation_type: None,
                ..
            },
        ] = body.as_mut_slice()
        && let Some(first) = columns.first_mut()
    {
        *padding = Some(true);
        first.pregap = Some(0.23);
        if let Some(last) = columns.last_mut() {
            last.postgap = Some(0.23);
        }
    }
    if !matches!(node, ParseNode::Array { body, .. } if body.len() > 1) {
        return;
    }
    let options = ratex_layout::LayoutOptions::default();
    let measured = ratex_layout::layout(std::slice::from_ref(node), &options);
    let mut grid = &measured;
    while let BoxContent::HBox(children) = &grid.content {
        let [only] = children.as_slice() else { return };
        grid = only;
    }
    let BoxContent::Array {
        cells, row_depths, ..
    } = &grid.content
    else {
        return;
    };
    let ParseNode::Array {
        row_gaps,
        arraystretch,
        ..
    } = node
    else {
        return;
    };
    // RaTeX measures a row gap from the depth of its normal 12pt strut.
    let strut = 12. * *arraystretch / options.metrics().pt_per_em;
    // A row being edited is drawn alone with a blank row after it. Its
    // depth must not depend on what the next row happens to contain.
    for (index, row) in cells.iter().take(cells.len().saturating_sub(1)).enumerate() {
        let below = row.iter().map(|cell| cell.depth).fold(0., f64::max);
        let needed = below + 0.5;
        if below > 0.3 * strut && needed > row_depths[index] {
            if index >= row_gaps.len() {
                row_gaps.resize(index + 1, None);
            }
            row_gaps[index] = Some(Measurement {
                number: needed - 0.3 * strut,
                unit: "em".into(),
            });
        }
    }
}

struct Array<'a> {
    left: f64,
    /// Without the equation numbers.
    inner_width: f64,
    first_column: f64,
    row_heights: &'a [f64],
    row_depths: &'a [f64],
    /// From its top down to the formula's baseline.
    offset: f64,
}

/// The places of the rows of `source` that are not empty, or nothing when the
/// drawing does not have the same rows.
pub(crate) fn row_places(
    source: &str,
    root: &LayoutBox,
    display_list: &DisplayList,
) -> Vec<RowPlace> {
    places(source, root, display_list).unwrap_or_default()
}

fn places(source: &str, root: &LayoutBox, display_list: &DisplayList) -> Option<Vec<RowPlace>> {
    let mut blank = blank_rows_of_only_environment(source)?;
    let mut arrays = Vec::new();
    find_arrays(root, 0., &mut arrays);
    // Of several, the source does not tell which one has the rows.
    let [array] = arrays.as_slice() else {
        return None;
    };
    // The engine leaves out an empty last row.
    if blank.len() == array.row_heights.len() + 1 && blank.last() == Some(&true) {
        blank.pop();
    }
    if blank.len() != array.row_heights.len() {
        return None;
    }

    // The height is the drawing's and not the root's, because the engine moves
    // a drawing down that reaches above its box.
    let mut top = display_list.height - array.offset;
    let mut places = Vec::new();
    for ((height, depth), blank) in array.row_heights.iter().zip(array.row_depths).zip(blank) {
        let bottom = top + height + depth;
        if !blank {
            let items = display_list.items.iter().filter(|item| {
                let (x, y) = origin(item);
                // Not as far as the box, which has the column of the numbers in it.
                (array.left..array.left + array.inner_width).contains(&x)
                    && (top..bottom).contains(&y)
            });
            let left = items
                .clone()
                .map(|item| origin(item).0)
                .reduce(f64::min)
                // A row can be there without any ink.
                .unwrap_or(array.left);
            let baseline = top + height;
            let (ink_top, ink_bottom) = items.filter_map(|item| extent(item, false)).fold(
                (baseline, baseline),
                |(top, bottom), (_, _, upper, lower)| (top.min(upper), bottom.max(lower)),
            );
            places.push(RowPlace {
                top_em: top as f32,
                bottom_em: bottom as f32,
                left_em: left as f32,
                baseline_em: baseline as f32,
                axis_em: (array.left + array.first_column) as f32,
                right_em: (array.left + array.inner_width) as f32,
                ink_top_em: ink_top as f32,
                ink_bottom_em: ink_bottom as f32,
            });
        }
        top = bottom;
    }
    Some(places)
}

/// From the top of the drawing down to the baseline of the first row, if the formula is one array.
pub(crate) fn first_row_baseline(root: &LayoutBox, display_list: &DisplayList) -> Option<f64> {
    let mut arrays = Vec::new();
    find_arrays(root, 0., &mut arrays);
    let [array] = arrays.as_slice() else {
        return None;
    };
    Some(display_list.height - array.offset + array.row_heights.first()?)
}

/// The arrays that stand on the formula's own baseline at its own size.
fn find_arrays<'a>(layout_box: &'a LayoutBox, left: f64, arrays: &mut Vec<Array<'a>>) {
    match &layout_box.content {
        BoxContent::HBox(children) => {
            let mut left = left;
            for child in children {
                find_arrays(child, left, arrays);
                left += child.width;
            }
        }
        BoxContent::LeftRight {
            left: delimiter,
            inner,
            ..
        } => find_arrays(inner, left + delimiter.width, arrays),
        BoxContent::Array {
            row_heights,
            row_depths,
            offset,
            col_widths,
            content_x_offset,
            array_inner_width,
            ..
        } => arrays.push(Array {
            left,
            inner_width: *array_inner_width,
            first_column: content_x_offset + col_widths.first().copied().unwrap_or(0.),
            row_heights,
            row_depths,
            offset: *offset,
        }),
        _ => {}
    }
}

pub(crate) fn origin(item: &DisplayItem) -> (f64, f64) {
    match item {
        DisplayItem::GlyphPath { x, y, .. }
        | DisplayItem::Line { x, y, .. }
        | DisplayItem::Rect { x, y, .. }
        | DisplayItem::Path { x, y, .. } => (*x, *y),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MathStyle, MathTheme, RenderedMath, render_to_svg, row_count, row_starts};

    fn typeset(source: &str) -> RenderedMath {
        render_to_svg(source, MathStyle::Display, &MathTheme::default())
            .unwrap_or_else(|error| panic!("{source} should render: {error:#}"))
    }

    fn assert_in_order(source: &str, rendered: &RenderedMath) {
        let height = rendered.height_em + rendered.depth_em;
        let mut last_bottom = 0.;
        for row in &rendered.rows {
            assert!(row.top_em >= last_bottom - 0.01, "{source}: {rendered:?}");
            assert!(row.bottom_em > row.top_em, "{source}: {rendered:?}");
            assert!((0.0..rendered.width_em).contains(&row.left_em), "{source}");
            last_bottom = row.bottom_em;
        }
        assert!(last_bottom <= height + 0.01, "{source}: {rendered:?}");
    }

    #[test]
    fn rows_of_an_aligned_derivation_are_in_order() {
        let source = r"\begin{aligned} a &= b \\ &= c \\ &= d \end{aligned}";
        let rendered = typeset(source);
        assert_eq!(rendered.rows.len(), 3);
        assert_in_order(source, &rendered);
    }

    #[test]
    fn a_row_starts_at_its_first_sign() {
        let rows = typeset(r"\begin{aligned} a &= x \\ &= x \end{aligned}").rows;
        assert_eq!(rows.len(), 2);
        assert!(rows[1].left_em > rows[0].left_em + 0.3, "{rows:?}");

        // What stands beside the rows is on the baseline of one of them.
        let source = r"y = \begin{cases} a \\ b \\ c \end{cases}";
        let rows = typeset(source).rows;
        assert_eq!(rows.len(), 3);
        assert!(rows[0].left_em > 1.5, "{rows:?}");
        for row in &rows {
            assert!((row.left_em - rows[0].left_em).abs() < 0.01, "{rows:?}");
        }
    }

    #[test]
    fn a_matrix_in_a_cell_does_not_hide_the_rows() {
        let source =
            r"\begin{aligned} a &= \begin{pmatrix} F \\ G \end{pmatrix} \\ &= c \end{aligned}";
        let rendered = typeset(source);
        assert_eq!(rendered.rows.len(), 2);
        assert_in_order(source, &rendered);
    }

    #[test]
    fn neighbouring_fractions_leave_room_between_their_ink() {
        for source in [
            r"\begin{cases} \dfrac{TW}{J} & x<0 \\ \dfrac{PQ}{K} & x>0 \end{cases}",
            r"\begin{aligned} A &= \frac{g}{p} \\ &= \frac{Q}{B} \end{aligned}",
        ] {
            let rows = typeset(source).rows;
            assert_eq!(rows.len(), 2);
            let gap = rows[1].ink_top_em - rows[0].ink_bottom_em;
            assert!(gap >= 0.39, "{source} leaves {gap} em: {rows:?}");
        }
    }

    #[test]
    fn fractions_in_an_array_leave_room_too() {
        let source = r"\begin{array}{c} \dfrac{F}{g} \\ \dfrac{Q}{h} \end{array}";
        let drawing =
            crate::sign_places::draw_signs(source, crate::MathStyle::Display).expect("array");
        let letter = |name| {
            drawing
                .signs
                .iter()
                .find(|sign| &source[sign.source.clone()] == name)
                .expect("letter")
        };
        assert!(letter("Q").top - letter("g").bottom >= 0.39);
    }

    #[test]
    fn matrix_entries_clear_both_brackets() {
        for kind in ["pmatrix", "bmatrix"] {
            let source = format!(r"\begin{{{kind}}} -8 & 3t \\ -5 & 2k \end{{{kind}}}");
            let pieces = crate::cut(&source, MathStyle::Display, &MathTheme::default(), &[])
                .expect("matrix");
            let mut ink = pieces
                .signs
                .iter()
                .map(|sign| sign.area)
                .collect::<Vec<_>>();
            ink.sort_by(|a, b| a.left_em.total_cmp(&b.left_em));
            let (left, rest) = ink.split_first().expect("left bracket");
            let (right, entries) = rest.split_last().expect("right bracket");
            // Each ink box already includes the margin of the sign on both sides.
            for entry in entries {
                assert!(
                    entry.left_em - left.right_em >= 0.1 && right.left_em - entry.right_em >= 0.1,
                    "{kind}: {left:?} {entry:?} {right:?}"
                );
            }
        }
    }

    #[test]
    fn low_rows_keep_their_spacing() {
        for source in [
            r"\begin{aligned} a &= x \\ &= y \end{aligned}",
            r"\begin{cases} a & x<0 \\ b & x>0 \end{cases}",
        ] {
            let nodes = crate::literal_text::read(source).expect("formula").nodes;
            let options = ratex_layout::LayoutOptions::default();
            let plain = ratex_layout::layout(&nodes, &options);
            let drawn = typeset(source);
            assert!(
                (drawn.height_em + drawn.depth_em
                    - (plain.height + plain.depth + 2. * crate::EDGE_EM) as f32)
                    .abs()
                    < 0.001
            );
        }
    }

    #[test]
    fn a_tall_row_gets_its_full_height() {
        let source = r"\begin{aligned} a &= b \\ &= \frac{c}{d} \\ &= e \end{aligned}";
        let rendered = typeset(source);
        assert_eq!(rendered.rows.len(), 3);
        assert_in_order(source, &rendered);
        let height = |index: usize| rendered.rows[index].bottom_em - rendered.rows[index].top_em;
        assert!(height(1) > height(0) + 0.3);
    }

    #[test]
    fn a_fraction_above_the_array_shifts_the_rows() {
        let array = r"\begin{aligned} a &= b \\ &= c \end{aligned}";
        let alone = typeset(array);
        for source in [
            format!(r"\left( {array} \right."),
            format!(r"\frac{{\frac{{1}}{{2}}}}{{\frac{{3}}{{4}}}} + {array}"),
            format!(r"x^{{x^{{x^{{x^x}}}}}} \left\{{ {array} \right\}}"),
        ] {
            let rendered = typeset(&source);
            assert_eq!(rendered.rows.len(), 2, "{source}");
            assert_in_order(&source, &rendered);
            assert!(rendered.rows[0].left_em > alone.rows[0].left_em, "{source}");
            // The baseline is what the rows are placed by.
            for (row, row_alone) in rendered.rows.iter().zip(&alone.rows) {
                let above =
                    |row: &RowPlace, rendered: &RenderedMath| rendered.height_em - row.top_em;
                assert!((above(row, &rendered) - above(row_alone, &alone)).abs() < 0.01);
            }
        }
    }

    #[test]
    fn a_formula_without_rows_has_none() {
        for source in [r"E = mc^2", r"\begin{pmatrix} a & b \end{pmatrix}"] {
            assert_eq!(typeset(source).rows, [], "{source}");
        }
    }

    #[test]
    fn rows_that_disagree_with_the_source_are_dropped() {
        for source in [
            r"\begin{pmatrix} a \\ b \end{pmatrix}",
            r"\boxed{\begin{aligned} a &= b \\ &= c \end{aligned}}",
            // Which of the two the rows in the source belong to is not known.
            r"\begin{pmatrix} a \\ b \end{pmatrix} \begin{aligned} a &= b \\ &= c \end{aligned}",
            // The only array on the baseline is not the one with those rows.
            r"\begin{bmatrix} F \\ G \end{bmatrix} = \boxed{\begin{aligned} a &= b \\ &= c \end{aligned}}",
            r"\boxed{\begin{aligned} a &= b \\ &= c \end{aligned}} = \begin{bmatrix} F \\ G \end{bmatrix}",
            r"\begin{pmatrix} \begin{cases} a \\ b \end{cases} \\ c \end{pmatrix}",
        ] {
            assert_eq!(typeset(source).rows, [], "{source}");
        }
    }

    #[test]
    fn empty_rows_have_no_place() {
        let source = r"\begin{aligned} a &= b \\ \\ &= c \\ \end{aligned}";
        let rendered = typeset(source);
        assert_eq!(row_count(source), 2);
        assert_eq!(row_starts(source).len(), 2);
        assert_eq!(rendered.rows.len(), 2);
        assert_in_order(source, &rendered);
        assert!(rendered.rows[1].top_em > rendered.rows[0].bottom_em + 0.5);
    }

    #[test]
    fn covered_rows_keep_their_places() {
        let source = r"\begin{aligned} a &= b \\ &= c \\ &= d \end{aligned}";
        let covered = crate::cover_rows(source, 1).expect("there are rows to cover");
        let (whole, covered) = (typeset(source).rows, typeset(&covered).rows);
        assert_eq!(covered.len(), 3);
        assert_eq!(whole[0], covered[0]);
        for (whole, covered) in whole.iter().zip(&covered) {
            assert!((whole.top_em - covered.top_em).abs() < 0.01);
            assert!((whole.bottom_em - covered.bottom_em).abs() < 0.01);
        }
    }

    /// What the formulas gave before their rows were looked for. An engine
    /// update may change the numbers, looking for rows may not. The sizes are
    /// the engine's own plus the margin, so they are compared without it. The
    /// lengths of the svg were 9120, 18124, 8585 and 6188 before the margin;
    /// it only adds the longer numbers it shifts.
    #[test]
    fn the_svg_is_unchanged() {
        for (source, width_em, height_em, depth_em, svg_len) in [
            (r"E = mc^2", 3.8399456, 0.864108, 0.0, 9174),
            (
                r"\sum_{i=1}^{n} i = \frac{n(n+1)}{2}",
                7.229427,
                1.731397,
                1.357669,
                18175,
            ),
            (
                r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}",
                3.5213 + 2. * 0.23,
                1.45,
                0.95003,
                8652,
            ),
            (
                r"\begin{aligned} a &= b \\ &= c \end{aligned}",
                2.2946856,
                1.6,
                1.1,
                6231,
            ),
        ] {
            let rendered = typeset(source);
            let edge = crate::EDGE_EM as f32;
            for (now, before) in [
                (rendered.width_em - 2.0 * edge, width_em),
                (rendered.height_em - edge, height_em),
                (rendered.depth_em - edge, depth_em),
            ] {
                let difference: f32 = now - before;
                assert!(difference.abs() < 1e-5, "{source}: {now} was {before}");
            }
            assert_eq!(rendered.svg.len(), svg_len, "{source}");
        }
    }
}
