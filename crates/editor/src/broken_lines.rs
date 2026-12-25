//! SUZURI: Lines that go on in a new row after a mark, as after `<br>` in a note.
//!
//! The mark is a placeholder that sets [`FoldPlaceholder::breaks_line`](crate::FoldPlaceholder).
//! Its line is wrapped part by part, and each later part begins indented as the line does.

use gpui::{IndentAdjustment, LineFragment, LineWrapper, Pixels};

const SPACES: &str = match std::str::from_utf8(&[b' '; LineWrapper::MAX_INDENT as usize]) {
    Ok(spaces) => spaces,
    Err(_) => "",
};

/// The places in `line` where a new row begins, each with the indentation of that row.
///
/// `breaks` holds for each mark that ends a row the offset behind it in `line`, and the number of
/// `fragments` that stand before it. The mark itself is not among the fragments. They are used up
/// when there are breaks.
pub(crate) fn wrap_line<'a>(
    wrapper: &mut LineWrapper,
    line: &str,
    fragments: &mut Vec<LineFragment<'a>>,
    breaks: &[(usize, usize)],
    wrap_width: Pixels,
    adjustment: IndentAdjustment,
    space: impl FnOnce() -> Pixels,
) -> Vec<(usize, u32)> {
    if breaks.is_empty() {
        return wrapper
            .wrap_line(fragments, wrap_width, adjustment)
            .map(|boundary| (boundary.ix, boundary.next_indent))
            .collect();
    }

    let indent = indent(line, adjustment, wrap_width, space());
    let spaces = &SPACES[..indent as usize];
    let later_adjustment = match adjustment {
        IndentAdjustment::NoIndent => IndentAdjustment::NoIndent,
        _ => IndentAdjustment::SameIndent,
    };

    let mut rows = Vec::new();
    let mut fragments = fragments.drain(..);
    let mut taken = 0;
    let first_count = breaks.first().map_or(0, |&(_, count)| count);
    let first: Vec<_> = fragments.by_ref().take(first_count).collect();
    taken += first.len();
    rows.extend(
        wrapper
            .wrap_line(&first, wrap_width, adjustment)
            .map(|boundary| (boundary.ix, boundary.next_indent)),
    );
    for (ix, &(start, _)) in breaks.iter().enumerate() {
        rows.push((start, indent));
        let count = breaks
            .get(ix + 1)
            .map_or(usize::MAX, |&(_, count)| count - taken);
        let mut part = vec![LineFragment::text(spaces)];
        part.extend(fragments.by_ref().take(count));
        taken += part.len() - 1;
        rows.extend(
            wrapper
                .wrap_line(&part, wrap_width, later_adjustment)
                // An element too wide for what the indent leaves stays beside it.
                .filter(|boundary| boundary.ix > spaces.len())
                .map(|boundary| (start + boundary.ix - spaces.len(), boundary.next_indent)),
        );
    }
    rows
}

/// The indentation of the rows that follow a break in `line`.
pub(crate) fn indent(
    line: &str,
    adjustment: IndentAdjustment,
    wrap_width: Pixels,
    space: Pixels,
) -> u32 {
    let leading_spaces = (line.len() - line.trim_start_matches(' ').len()) as u32;
    let indent = match adjustment {
        IndentAdjustment::NoIndent => 0,
        IndentAdjustment::SameIndent => leading_spaces,
        IndentAdjustment::ExtraColumns(extra) => leading_spaces.saturating_add(extra),
    }
    .min(LineWrapper::MAX_INDENT);
    if space * (indent + 2) as f32 > wrap_width {
        0
    } else {
        indent
    }
}
