//! The words that a look says of a row besides its move, or instead of one: those of its step, or
//! else those that stand by the row, or else what the agent said and was kept.

use chrono::Local;
use markdown_live_preview::without_block_ids;

use super::*;
use crate::kept_on;

/// Why a row follows.
pub(super) struct Reason {
    pub(super) words: String,
    /// Where they stand in the note. They light up there.
    pub(super) said: Option<Range<usize>>,
    /// The line under what the agent said.
    pub(super) by: Option<SharedString>,
}

/// Whether the step to a row has its own reason. That has the word, also while the move cannot be
/// shown.
fn has_own(study: &Study, at: RowAt) -> bool {
    let mut steps = study.steps.iter();
    steps.any(|step| step.to == at && (step.in_row || !step.why.is_empty()))
}

/// The words right before a formula speak of its first row.
fn lead(study: &Study, at: RowAt) -> Option<&Range<usize>> {
    let formula = study.formulas.get(at.formula)?;
    let first = formula.rows.iter().position(|row| !row.range.is_empty())?;
    formula.lead.as_ref().filter(|_| first == at.row)
}

fn is_said_in_row(study: &Study, at: RowAt) -> bool {
    let formula = study.formulas.get(at.formula);
    let row = formula.and_then(|formula| formula.rows.get(at.row));
    row.is_some_and(|row| row.reason.is_some())
}

/// Whether there are words for a row that no move goes with.
pub(crate) fn has_words(study: &Study, at: RowAt) -> bool {
    !has_own(study, at)
        && (is_said_in_row(study, at)
            || lead(study, at).is_some()
            || study.kept.iter().any(|kept| kept.row == at))
}

/// The reason for a look at a line. `note` is its text.
pub(super) fn reason_of(
    study: &Study,
    line: Line,
    step: Option<&crate::Step>,
    note: impl FnOnce(&Range<usize>) -> String,
) -> Option<Reason> {
    if let Some(step) = step.filter(|step| step.in_row || !step.why.is_empty()) {
        // A reason that stands in the row is not said twice.
        return (!step.in_row).then(|| Reason {
            words: step.why.clone(),
            said: step.said.clone(),
            by: None,
        });
    }
    let at = line.row()?;
    if has_own(study, at) || is_said_in_row(study, at) {
        return None;
    }
    if let Some(lead) = lead(study, at) {
        return Some(Reason {
            words: plain(&note(lead)),
            said: Some(lead.clone()),
            by: None,
        });
    }
    let kept = study.kept.iter().find(|kept| kept.row == at)?;
    let line = kept_on(&kept.on, Local::now().date_naive());
    Some(Reason {
        words: kept.says.clone(),
        said: None,
        by: Some(line.into()),
    })
}

/// Words of the note as they are read, on one line and without the marks around them.
fn plain(words: &str) -> String {
    let words = without_block_ids(words)
        .lines()
        .map(|line| line.trim_start_matches([' ', '\t', '>']))
        .collect::<Vec<_>>()
        .join(" ");
    let pieces = words.split('$').enumerate();
    let pieces = pieces.map(|(index, piece)| match index % 2 {
        0 => piece.replace("**", "").replace("==", ""),
        _ => piece.to_string(),
    });
    crate::one_line(&pieces.collect::<Vec<_>>().join("$"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_the_mark_of_a_block_is_no_reason() {
        assert_eq!(plain("> The load is **even**: ^even"), "The load is even:");
        assert_eq!(plain("With $a ^2$ in\nit ^b1"), "With $a ^2$ in it");
    }
}
