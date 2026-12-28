//! What of a note the student keeps covered, which a talk leaves out, and when there is no help at
//! all.

use std::ops::Range;

use editor::Editor;
use gpui::{App, Entity};
use markdown_live_preview::{CoveredBy, covered_in_any_view, note_is_dark};
use multi_buffer::{MultiBufferOffset, MultiBufferRow, ToPoint as _};
use suzuri_study::outgoing::{self, Change};
use suzuri_voice::context::Rows;
use text::Point;

/// What stands in place of a covered line, so that its number still has a meaning.
const COVERED: &str = "[Covered]";

/// Why nothing of a note is sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoHelp {
    Exam,
    GoodNight,
    /// Another window has the file with other words in it, and nobody can say which lines of this
    /// one its covers mean.
    CoveredElsewhere,
}

pub(crate) fn no_help(note: &Entity<Editor>, cx: &App) -> Option<NoHelp> {
    if suzuri_study::exam_in_progress(cx) {
        return Some(NoHelp::Exam);
    }
    let note = note.read(cx);
    if note_is_dark(note, cx) {
        return Some(NoHelp::GoodNight);
    }
    let covered = covered_in_any_view(note, cx);
    let is_elsewhere = covered.iter().any(|part| part.by == CoveredBy::OtherWords);
    is_elsewhere.then_some(NoHelp::CoveredElsewhere)
}

/// Where the covers lie on a note, in all its views.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Covers {
    /// From this row to the end of the note lies the sheet.
    pub from: Option<u32>,
    /// Other rows, in the order of the note.
    pub rows: Vec<Rows>,
    /// Where the cover begins in a row of which the start shows, as the name of a step does.
    starts: Vec<Point>,
}

impl Covers {
    pub(crate) fn of(editor: &Editor, cx: &App) -> Self {
        let kept = ranges_kept(editor, cx);
        let shows_before = |start: &Point| {
            start.column > 0
                && kept
                    .iter()
                    .all(|kept| kept.start >= *start || kept.end.row < start.row)
        };
        let mut starts: Vec<Point> = kept.iter().map(|kept| kept.start).collect();
        starts.retain(shows_before);
        starts.dedup();
        let text = editor.buffer().read(cx).snapshot(cx);
        let covered = covered_in_any_view(editor, cx);
        let sheets = covered.iter().filter(|part| part.by == CoveredBy::Sheet);
        let from = sheets.map(|part| MultiBufferOffset(part.range.start).to_point(&text).row);
        Self {
            // A sheet in another column can stand higher than this one.
            from: from.min(),
            rows: kept.into_iter().map(rows_of).collect(),
            starts,
        }
    }

    pub(crate) fn touch(&self, rows: &Rows) -> bool {
        let overlap = |kept: &Rows| kept.start() <= rows.end() && rows.start() <= kept.end();
        self.from.is_some_and(|from| from <= *rows.end()) || self.rows.iter().any(overlap)
    }

    /// The changes of the filter. What it puts in place of something longer, as a caption of two
    /// lines, must not lift covered words onto a line that shows.
    pub(crate) fn changes(&self, text: &str) -> Vec<Change> {
        let mut changes = outgoing::talk_changes(text);
        if *self == Self::default() {
            return changes;
        }
        let ends: Vec<usize> = text.match_indices('\n').map(|(end, _)| end).collect();
        let row = |at: usize| ends.partition_point(|end| *end < at) as u32;
        let is_before_cover = |range: &Range<usize>| {
            self.starts.iter().any(|start| {
                let above = start.row.checked_sub(1);
                let line = above.map_or(Some(0), |above| Some(ends.get(above as usize)? + 1));
                line.is_some_and(|line| {
                    line <= range.start && range.end <= line + start.column as usize
                })
            })
        };
        for (range, instead) in &mut changes {
            if self.touch(&(row(range.start)..=row(range.end))) && !is_before_cover(range) {
                instead.clear();
            }
        }
        changes
    }

    /// What is left of the note with these changes. Every line keeps its number.
    pub(crate) fn with_changes(&self, text: &str, changes: &[Change]) -> String {
        let sent = self.leave_out(outgoing::keeping_lines(text, changes), text);
        if self.starts.is_empty() {
            return sent;
        }
        let mut lines: Vec<String> = sent.split('\n').map(String::from).collect();
        for start in &self.starts {
            // Under the sheet nothing shows.
            if self.from.is_some_and(|from| from <= start.row) {
                break;
            }
            let row = start.row as usize;
            let before = text.split_inclusive('\n').take(row).map(str::len);
            let line: usize = before.sum();
            let end = line + start.column as usize;
            let mut in_line = Vec::new();
            for (range, instead) in changes {
                if range.end > line && range.start < end {
                    in_line.push((range.clone(), instead.clone()));
                }
            }
            // One that goes on under the cover could say something of what lies there.
            if in_line
                .iter()
                .any(|(range, _)| range.start < line || range.end > end)
            {
                continue;
            }
            for (range, _) in &mut in_line {
                *range = range.start - line..range.end - line;
            }
            if let (Some(shown), Some(line)) = (text.get(line..end), lines.get_mut(row))
                && line == COVERED
            {
                let shown = outgoing::keeping_lines(shown, &in_line);
                *line = format!("{} {COVERED}", shown.trim_end());
            }
        }
        lines.join("\n")
    }

    /// Leaves whole lines out of a copy of `text` that has the same lines.
    pub(crate) fn leave_out(&self, copy: String, text: &str) -> String {
        if *self == Self::default() {
            return copy;
        }
        let mut lines = Vec::new();
        for (row, (line, original)) in (0..).zip(copy.split('\n').zip(text.split('\n'))) {
            if self.from.is_some_and(|from| from <= row) {
                lines.push(COVERED);
                break;
            }
            lines.push(if !self.touch(&(row..=row)) {
                line
            } else if original.trim().is_empty() {
                ""
            } else {
                COVERED
            });
        }
        lines.join("\n")
    }

    /// The note as a talk has it.
    pub(crate) fn for_talk(&self, text: &str) -> String {
        self.with_changes(text, &self.changes(text))
    }
}

/// The rows of this note that an exam or the covers of a sheet keep from the student, here or in
/// another view of the note, in the order of the note.
pub(crate) fn rows_kept_from_view(editor: &Editor, cx: &App) -> Vec<Rows> {
    ranges_kept(editor, cx).into_iter().map(rows_of).collect()
}

fn rows_of(range: Range<Point>) -> Rows {
    range.start.row..=range.end.row
}

/// What something else than a sheet covers. Each ends in the last row of which something is kept.
fn ranges_kept(editor: &Editor, cx: &App) -> Vec<Range<Point>> {
    let covered = covered_in_any_view(editor, cx).into_iter();
    let covered = covered.filter(|part| part.by != CoveredBy::Sheet);
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let ranges = covered.filter_map(|part| {
        let mut start = MultiBufferOffset(part.range.start).to_point(&snapshot);
        let mut end = MultiBufferOffset(part.range.end).to_point(&snapshot);
        // A line of which only the line break or nothing is kept shows.
        if start.column > 0 && start.column == snapshot.line_len(MultiBufferRow(start.row)) {
            start = Point::new(start.row + 1, 0);
        }
        if end.column == 0 {
            end.row = end.row.saturating_sub(1);
        }
        (start.row <= end.row).then_some(start..end)
    });
    ranges.collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn sent(text: &str, rows: &[Rows], starts: &[(u32, u32)]) -> String {
        let covers = Covers {
            from: None,
            rows: rows.to_vec(),
            starts: starts
                .iter()
                .map(|(row, column)| Point::new(*row, *column))
                .collect(),
        };
        let sent = covers.for_talk(text);
        assert_eq!(sent.matches('\n').count(), text.matches('\n').count());
        let looked_up = covers.leave_out(outgoing::for_local_lookup(text), text);
        assert!(!looked_up.contains("hidden"), "{looked_up}");
        sent
    }

    #[test]
    fn a_covered_line_leaves_only_its_mark() {
        assert_eq!(
            sent("a\nhidden\n\nhidden\nb", &[1..=3], &[]),
            "a\n[Covered]\n\n[Covered]\nb"
        );
        let rows = "$$\na &= b \\\\\n&= hidden \\\\\n&= c\n$$";
        assert_eq!(
            sent(rows, &[2..=2], &[]),
            "$$\na &= b \\\\\n[Covered]\n&= c\n$$"
        );
    }

    #[test]
    fn a_caption_lifts_nothing_from_under_a_cover() {
        let text = "a [see\nhidden](x.md) b\nc";
        assert_eq!(sent(text, &[1..=1], &[]), "a \n[Covered]\nc");
        let text = "a [hidden\nsee](x.md) b\nc";
        assert!(!sent(text, &[0..=0], &[]).contains("hidden"));
    }

    #[test]
    fn the_start_of_a_line_goes_as_far_as_it_shows() {
        let start = |text: &str, before: &str| {
            assert!(text.starts_with(before));
            sent(text, &[0..=0], &[(0, before.len() as u32)])
        };
        assert_eq!(
            start("**Step 1.** hidden", "**Step 1.**"),
            "**Step 1.** [Covered]"
        );
        assert_eq!(
            start(
                "%%no%% Step 1, [here](no.md). hidden",
                "%%no%% Step 1, [here](no.md)."
            ),
            " Step 1, here. [Covered]"
        );
        // The sheet lies over all of its line.
        let under_sheet = Covers {
            from: Some(1),
            rows: vec![1..=1],
            starts: vec![Point::new(1, 5)],
        };
        assert_eq!(under_sheet.for_talk("a\nStep. hidden\nb"), "a\n[Covered]");
        // Neither the words of a link nor those of a comment begin on the page there.
        assert_eq!(start("go [hidden](x.md)", "go ["), "[Covered]");
        let comment = "%% no\nno %% Step. hidden";
        assert_eq!(sent(comment, &[1..=1], &[(1, 11)]), "\n[Covered]");
    }
}
