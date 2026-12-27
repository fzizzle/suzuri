//! The faint line under a rendered formula whose two sides are numbers that
//! disagree. `math_render` works out whether they do.

use crate::note_style::MarkdownLivePreviewSettings;
use gpui::{App, ElementId, SharedString};
use settings::Settings as _;
use ui::prelude::*;

const LINE_OPACITY: f32 = 0.6;
const LINE_GAP: Pixels = px(1.);

/// The line, for a formula whose drawing ends at `formula_bottom` in the
/// element this goes into. It is laid over the formula, so that nothing moves
/// and all of the formula answers to hovering.
pub(super) fn mismatch_line(
    id: impl Into<ElementId>,
    mismatch: Option<&SharedString>,
    formula_bottom: Pixels,
    cx: &App,
) -> Option<gpui::AnyElement> {
    let mismatch = mismatch.filter(|_| MarkdownLivePreviewSettings::get_global(cx).number_check)?;
    let line_width = px(1.);
    Some(
        div()
            .id(id)
            .debug_selector(|| "mdlp-number-mismatch".into())
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h(formula_bottom + LINE_GAP + line_width)
            .border_b_1()
            .border_color(cx.theme().status().warning.opacity(LINE_OPACITY))
            .tooltip(ui::Tooltip::text(mismatch.clone()))
            .into_any_element(),
    )
}

/// The word for a formula with a command that is not known here, on hovering all of it. Nothing is
/// drawn for it: the command stands in the formula in code letters.
pub(super) fn unknown_word(
    id: impl Into<ElementId>,
    unknown: Option<&SharedString>,
    formula_bottom: Pixels,
) -> Option<gpui::AnyElement> {
    let unknown = unknown?;
    Some(
        div()
            // The line of a mismatch has the plain one, and may be there as well.
            .id((id.into(), "unknown"))
            .debug_selector(|| "mdlp-unknown-command".into())
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h(formula_bottom)
            .tooltip(ui::Tooltip::text(unknown.clone()))
            .into_any_element(),
    )
}
