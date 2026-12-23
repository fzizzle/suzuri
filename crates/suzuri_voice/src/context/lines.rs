use std::{borrow::Cow, fmt, iter, mem, ops::Range, str::FromStr};

use anyhow::Context as _;
use collections::HashMap;

use super::Rows;

/// More lines than this are not listed one by one: the note is sent again.
const MAX_LISTED_CHANGES: usize = 40;

/// The name of a line of the open note: `42`, or `177a` for one that was added
/// after line 177 while the talk went on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LineLabel {
    number: u32,
    /// 0 for a line that was there at the start, 1 for `a`, 26 for `z`, 27 for `aa`.
    added: u32,
}

impl fmt::Display for LineLabel {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.number)?;
        let mut letters = Vec::new();
        let mut rest = self.added;
        while let Some(last) = rest.checked_sub(1) {
            letters.push(char::from(b'a' + (last % 26) as u8));
            rest = last / 26;
        }
        letters
            .iter()
            .rev()
            .try_for_each(|letter| write!(formatter, "{letter}"))
    }
}

impl FromStr for LineLabel {
    type Err = anyhow::Error;

    fn from_str(label: &str) -> Result<Self, Self::Err> {
        let (digits, letters) = label.split_at(
            label
                .find(|character: char| !character.is_ascii_digit())
                .unwrap_or(label.len()),
        );
        let number = digits
            .parse()
            .with_context(|| format!("{label:?} is not the name of a line"))?;
        let added = letters.bytes().try_fold(0u32, |added, letter| {
            anyhow::ensure!(
                letter.is_ascii_alphabetic(),
                "{label:?} is not the name of a line"
            );
            added
                .checked_mul(26)
                .and_then(|added| {
                    added.checked_add(u32::from(letter.to_ascii_lowercase() - b'a') + 1)
                })
                .with_context(|| format!("{label:?} has too many letters"))
        })?;
        Ok(Self { number, added })
    }
}

/// The open note as Claude knows it. Every line keeps the name it was sent
/// with, however much is written above it.
#[derive(Clone, Debug)]
pub struct NoteLines {
    lines: Vec<Line>,
    /// How many lines were ever added after each number, so that the name of a
    /// line that is gone is not given to another.
    added: HashMap<u32, u32>,
}

#[derive(Clone, Debug)]
struct Line {
    text: String,
    label: LineLabel,
    sent: bool,
}

impl Line {
    fn new(text: &str, label: LineLabel, sent: bool) -> Self {
        Self {
            text: text.to_string(),
            label,
            sent,
        }
    }

    fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
    }

    /// A blank line that was added has a label of which Claude was not told.
    fn is_unannounced(&self) -> bool {
        self.label.added > 0 && !self.sent
    }
}

impl NoteLines {
    pub fn new(text: &str) -> Self {
        let lines = (1..)
            .zip(text.split('\n'))
            .map(|(number, text)| Line::new(text, LineLabel { number, added: 0 }, false))
            .collect();
        Self {
            lines,
            added: HashMap::default(),
        }
    }

    /// These rows the way Claude reads them, `91| text`, without the blank ones.
    /// They count as sent from here on.
    pub fn show(&mut self, rows: Rows) -> String {
        let range = self.range(&rows);
        let mut shown = Vec::new();
        for line in self.lines.get_mut(range).unwrap_or_default() {
            if line.is_blank() && line.is_unannounced() {
                continue;
            }
            line.sent = true;
            if !line.is_blank() {
                shown.push(numbered(line));
            }
        }
        shown.join("\n")
    }

    /// Moves on to the note as it is now, and says what became different since
    /// the last time. `None` if there is nothing Claude has to know.
    pub fn follow(&mut self, note_now: &str) -> Option<String> {
        if self.is_text(note_now) {
            return None;
        }
        let texts = note_now.split('\n').collect::<Vec<_>>();
        let origins = origins(&self.lines, &texts);
        let old_lines = mem::take(&mut self.lines);
        let first_that_stays = origins
            .iter()
            .flatten()
            .filter_map(|old_row| old_lines.get(*old_row))
            .find(|line| !line.is_unannounced())
            .map_or(
                LineLabel {
                    number: 1,
                    added: 0,
                },
                |line| line.label,
            );

        let mut reports = Vec::new();
        let mut reported_bytes = 0;
        let mut next_old_row = 0;
        let mut announced_above = None;
        for (text, origin) in texts.into_iter().zip(origins) {
            let old = origin.and_then(|old_row| {
                let gone = old_lines.get(next_old_row..old_row).unwrap_or_default();
                reports.extend(report_gone(gone));
                next_old_row = old_row + 1;
                old_lines.get(old_row)
            });
            let mut line = match old {
                Some(old) => Line::new(text, old.label, old.sent),
                None => Line::new(text, self.next_label(), false),
            };
            if line.is_unannounced() {
                if !line.is_blank() {
                    line.sent = true;
                    let shown = without_picture_data(text);
                    reported_bytes += shown.len();
                    let place = match announced_above {
                        Some(above) => format!("after {above}"),
                        None => format!("before {first_that_stays}"),
                    };
                    reports.push(format!(
                        "[New line {place}, call it {}: {shown}]",
                        line.label
                    ));
                }
            } else if let Some(old) = old
                && old.sent
                && old.text != line.text
            {
                if !line.is_blank() {
                    let shown = without_picture_data(text);
                    reported_bytes += shown.len();
                    reports.push(format!("[Changed: line {} now reads: {shown}]", line.label));
                } else if !old.is_blank() {
                    reports.push(format!("[Line {} is now empty.]", line.label));
                }
            }
            if !line.is_unannounced() {
                announced_above = Some(line.label);
            }
            self.lines.push(line);
        }
        reports.extend(report_gone(
            old_lines.get(next_old_row..).unwrap_or_default(),
        ));

        if reports.is_empty() {
            return None;
        }
        let note_bytes = self
            .lines
            .iter()
            .map(|line| without_picture_data(&line.text).len())
            .sum::<usize>();
        if reported_bytes * 2 > note_bytes || reports.len() > MAX_LISTED_CHANGES {
            // Of a note that was too long to send whole, the rest stays unsent.
            // Without a word about it, those lines would seem to be deleted.
            let is_partly_unsent = self.lines.iter().any(|line| !line.sent && !line.is_blank());
            let known = self
                .lines
                .iter()
                .filter(|line| line.sent && !line.is_blank())
                .map(numbered);
            return Some(
                iter::once("[The note changed a lot. It now reads:]".to_string())
                    .chain(known)
                    .chain(
                        is_partly_unsent
                            .then(|| "(Lines you were not sent before are left out.)".to_string()),
                    )
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
        }
        Some(reports.join("\n"))
    }

    /// `line 98` or `lines 91 to 102`, from the first to the last row that is
    /// not blank. `None` if all of them are.
    pub fn describe(&self, rows: &Rows) -> Option<String> {
        let lines = self.lines.get(self.range(rows)).unwrap_or_default();
        let with_text = lines.iter().filter(|line| !line.is_blank());
        Some(match first_and_last(with_text)? {
            (first, None) => format!("line {first}"),
            (first, Some(last)) => format!("lines {first} to {last}"),
        })
    }

    /// From the first to the last of these rows that has text Claude was not
    /// sent.
    pub fn unsent(&self, rows: &Rows) -> Option<Rows> {
        let mut unsent = (*rows.start()..)
            .zip(self.lines.get(self.range(rows)).unwrap_or_default())
            .filter(|(_, line)| !line.sent && !line.is_blank())
            .map(|(row, _)| row);
        let first = unsent.next()?;
        Some(first..=unsent.last().unwrap_or(first))
    }

    /// Where a line stands in the note as it is now, which may have changed
    /// since the last question. `None` if it is gone.
    pub fn row_now(&self, label: LineLabel, note_now: &str) -> Option<u32> {
        let known_row = self.lines.iter().position(|line| line.label == label)?;
        let row = if self.is_text(note_now) {
            known_row
        } else {
            let texts = note_now.split('\n').collect::<Vec<_>>();
            origins(&self.lines, &texts)
                .iter()
                .position(|origin| *origin == Some(known_row))?
        };
        u32::try_from(row).ok()
    }

    pub fn last_row(&self) -> u32 {
        u32::try_from(self.lines.len().saturating_sub(1)).unwrap_or(u32::MAX)
    }

    fn range(&self, rows: &Rows) -> Range<usize> {
        let end = (*rows.end() as usize)
            .saturating_add(1)
            .min(self.lines.len());
        (*rows.start() as usize).min(end)..end
    }

    fn is_text(&self, text: &str) -> bool {
        text.split('\n')
            .eq(self.lines.iter().map(|line| line.text.as_str()))
    }

    /// The name of a new line below the lines there are.
    fn next_label(&mut self) -> LineLabel {
        let number = self.lines.last().map_or(0, |line| line.label.number);
        let added = self.added.entry(number).or_default();
        *added += 1;
        LineLabel {
            number,
            added: *added,
        }
    }
}

/// For every line of `new` the row it had in `old`, or `None` if it was added.
/// Where lines gave way to others, they are paired in order: the first of the
/// new ones is the first of the old ones rewritten.
fn origins(old: &[Line], new: &[&str]) -> Vec<Option<usize>> {
    let old = old
        .iter()
        .map(|line| line.text.as_str())
        .collect::<Vec<_>>();
    let mut origins = Vec::with_capacity(new.len());
    for operation in similar::capture_diff_slices(similar::Algorithm::Myers, &old, new) {
        let old_rows = operation.old_range();
        let added = operation.new_range().len().saturating_sub(old_rows.len());
        origins.extend(
            old_rows
                .take(operation.new_range().len())
                .map(Some)
                .chain(iter::repeat_n(None, added)),
        );
    }
    origins
}

fn numbered(line: &Line) -> String {
    format!("{}| {}", line.label, without_picture_data(&line.text))
}

fn report_gone(lines: &[Line]) -> Option<String> {
    let known = lines.iter().filter(|line| line.sent && !line.is_blank());
    Some(match first_and_last(known)? {
        (first, None) => format!("[Line {first} is gone.]"),
        (first, Some(last)) => format!("[Lines {first} to {last} are gone.]"),
    })
}

fn first_and_last<'a>(
    mut lines: impl Iterator<Item = &'a Line>,
) -> Option<(LineLabel, Option<LineLabel>)> {
    let first = lines.next()?.label;
    Some((first, lines.last().map(|line| line.label)))
}

/// A picture pasted as text is thousands of letters that say nothing.
fn without_picture_data(text: &str) -> Cow<'_, str> {
    const PICTURE: &str = "data:";
    const DATA: &str = ";base64,";
    let mut output = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once(PICTURE)
        && let Some((kind, data)) = after.split_once(DATA)
    {
        output.push_str(before);
        output.push_str(PICTURE);
        rest = after;
        if !kind.contains([' ', '\t', ')', ',']) {
            output.push_str(kind);
            output.push_str(DATA);
            rest = data.trim_start_matches(|character: char| {
                character.is_ascii_alphanumeric() || matches!(character, '+' | '/' | '=')
            });
            if rest.len() < data.len() {
                output.push_str("...");
            }
        }
    }
    if output.is_empty() {
        return Cow::Borrowed(text);
    }
    output.push_str(rest);
    Cow::Owned(output)
}

#[cfg(test)]
mod tests {
    use rand::{Rng as _, SeedableRng as _, rngs::StdRng};

    use super::*;

    #[test]
    fn labels_are_written_and_read_back() {
        for (text, number, added) in [
            ("42", 42, 0),
            ("177a", 177, 1),
            ("177z", 177, 26),
            ("177aa", 177, 27),
            ("177az", 177, 52),
            ("177ba", 177, 53),
            ("0a", 0, 1),
        ] {
            let label = LineLabel { number, added };
            assert_eq!(label.to_string(), text);
            assert_eq!(text.parse::<LineLabel>().expect(text), label);
        }
        assert_eq!(
            LineLabel {
                number: u32::MAX,
                added: u32::MAX
            }
            .to_string()
            .parse::<LineLabel>()
            .expect("the last label"),
            LineLabel {
                number: u32::MAX,
                added: u32::MAX
            }
        );
        assert_eq!(
            "177A".parse::<LineLabel>().expect("a capital letter"),
            "177a".parse::<LineLabel>().expect("a small letter")
        );
        for text in [
            "",
            "a",
            "12-3",
            "1.5",
            "+4",
            " 42",
            "4a2",
            "4é",
            "4294967296",
            "1zzzzzzzz",
        ] {
            assert!(text.parse::<LineLabel>().is_err(), "{text:?} is no label");
        }
    }

    const NOTE: &str = "The beam is held at both ends\n\
                        A load stands in the middle\n\
                        The supports carry half each\n\
                        The moment is largest in the middle\n\
                        The slope there is zero\n\
                        The deflection follows from it\n\
                        The stress is highest at the edge\n\
                        The material holds";

    /// A note of which everything was sent.
    fn sent(text: &str) -> NoteLines {
        let mut lines = NoteLines::new(text);
        lines.show(0..=lines.last_row());
        lines
    }

    fn with_rows(text: &str, rows: std::ops::Range<usize>, put_in: &[&str]) -> String {
        let mut lines: Vec<&str> = text.split('\n').collect();
        lines.splice(rows, put_in.iter().copied());
        lines.join("\n")
    }

    fn label(text: &str) -> LineLabel {
        text.parse().expect("the name of a line")
    }

    #[test]
    fn lines_are_numbered_and_blank_ones_left_out() {
        let mut lines = NoteLines::new("a\n\nb");
        assert_eq!(lines.last_row(), 2);
        assert_eq!(lines.show(0..=2), "1| a\n3| b");
        assert_eq!(lines.show(1..=1), "");

        let mut lines = NoteLines::new("---\ntitle: Beam\n---\n \t\nText\n");
        assert_eq!(lines.last_row(), 5);
        assert_eq!(lines.show(0..=5), "1| ---\n2| title: Beam\n3| ---\n5| Text");
    }

    #[test]
    fn rows_outside_the_note_are_left_out() {
        let mut lines = NoteLines::new("a\nb");
        assert_eq!(lines.show(1..=u32::MAX), "2| b");
        assert_eq!(lines.show(7..=9), "");
        #[expect(clippy::reversed_empty_ranges)]
        let backwards = 1..=0;
        assert_eq!(lines.show(backwards.clone()), "");
        assert_eq!(lines.describe(&backwards), None);
        assert_eq!(lines.describe(&(1..=9)), Some("line 2".into()));
        assert_eq!(lines.describe(&(7..=9)), None);
        assert_eq!(lines.unsent(&(7..=9)), None);
        assert_eq!(NoteLines::new("").last_row(), 0);
    }

    #[test]
    fn a_changed_line_keeps_its_number() {
        let mut lines = sent("a\n\nb");
        assert_eq!(
            lines.follow("a\n\nx"),
            Some("[Changed: line 3 now reads: x]".into())
        );
        assert_eq!(lines.describe(&(2..=2)), Some("line 3".into()));
    }

    #[test]
    fn rows_are_described_by_the_text_between_the_blank_ones() {
        let lines = NoteLines::new("\na\nb\n\nc\n\n");
        assert_eq!(lines.describe(&(0..=6)), Some("lines 2 to 5".into()));
        assert_eq!(lines.describe(&(3..=5)), Some("line 5".into()));
        assert_eq!(lines.describe(&(5..=6)), None);
    }

    #[test]
    fn new_lines_get_letters() {
        let mut lines = sent(NOTE);
        assert_eq!(
            lines.follow(&with_rows(NOTE, 3..3, &["First", "Second"])),
            Some(
                "[New line after 3, call it 3a: First]\n[New line after 3a, call it 3b: Second]"
                    .into()
            )
        );
        assert_eq!(lines.describe(&(5..=5)), Some("line 4".into()));
        assert_eq!(lines.describe(&(2..=4)), Some("lines 3 to 3b".into()));
    }

    #[test]
    fn a_letter_is_never_used_twice() {
        let with_line = with_rows(NOTE, 3..3, &["Added"]);
        let mut lines = sent(NOTE);
        assert_eq!(
            lines.follow(&with_line),
            Some("[New line after 3, call it 3a: Added]".into())
        );
        assert_eq!(lines.follow(NOTE), Some("[Line 3a is gone.]".into()));
        assert_eq!(
            lines.follow(&with_line),
            Some("[New line after 3, call it 3b: Added]".into())
        );
    }

    #[test]
    fn a_line_before_the_first_is_0a() {
        let mut lines = sent(NOTE);
        let note = with_rows(NOTE, 0..0, &["Title"]);
        assert_eq!(
            lines.follow(&note),
            Some("[New line before 1, call it 0a: Title]".into())
        );
        assert_eq!(
            lines.follow(&with_rows(&note, 0..0, &["Date"])),
            Some("[New line before 0a, call it 0b: Date]".into())
        );
    }

    #[test]
    fn a_new_blank_line_is_not_named_until_it_has_text() {
        let mut lines = sent(NOTE);
        let blank = with_rows(NOTE, 3..3, &[""]);
        assert_eq!(lines.follow(&blank), None);
        lines.show(0..=lines.last_row());
        let text = with_rows(NOTE, 3..3, &["", "Below the blank"]);
        assert_eq!(
            lines.follow(&text),
            Some("[New line after 3, call it 3b: Below the blank]".into())
        );
        assert_eq!(
            lines.follow(&with_rows(&text, 3..4, &["No longer blank"])),
            Some("[New line after 3, call it 3a: No longer blank]".into())
        );
        assert_eq!(
            lines.follow(&with_rows(&text, 3..4, &["Again"])),
            Some("[Changed: line 3a now reads: Again]".into())
        );
    }

    #[test]
    fn removed_lines_are_named_once() {
        let mut lines = sent(NOTE);
        assert_eq!(
            lines.follow(&with_rows(NOTE, 4..7, &[])),
            Some("[Lines 5 to 7 are gone.]".into())
        );
        let mut lines = sent(NOTE);
        assert_eq!(
            lines.follow(&with_rows(NOTE, 4..5, &[])),
            Some("[Line 5 is gone.]".into())
        );
        let mut lines = sent(NOTE);
        assert_eq!(
            lines.follow(&with_rows(NOTE, 5..8, &[])),
            Some("[Lines 6 to 8 are gone.]".into())
        );
        let mut lines = sent(&with_rows(NOTE, 3..3, &["", " "]));
        assert_eq!(lines.follow(NOTE), None);
        assert_eq!(lines.describe(&(3..=3)), Some("line 6".into()));
    }

    #[test]
    fn an_emptied_line_is_said_to_be_empty() {
        let mut lines = sent(NOTE);
        let emptied = with_rows(NOTE, 4..5, &[""]);
        assert_eq!(
            lines.follow(&emptied),
            Some("[Line 5 is now empty.]".into())
        );
        assert_eq!(lines.follow(&with_rows(NOTE, 4..5, &["  "])), None);
        assert_eq!(
            lines.follow(&with_rows(NOTE, 4..5, &["Back"])),
            Some("[Changed: line 5 now reads: Back]".into())
        );
    }

    #[test]
    fn nothing_changed_says_nothing() {
        let mut lines = sent(NOTE);
        assert_eq!(lines.follow(NOTE), None);
        assert_eq!(lines.show(7..=7), "8| The material holds");
    }

    #[test]
    fn changes_between_two_questions_are_reported_once() {
        let mut lines = sent(NOTE);
        let note = with_rows(NOTE, 6..6, &["Between"]);
        let note = with_rows(&note, 1..2, &["Two loads"]);
        assert_eq!(
            lines.follow(&note),
            Some(
                "[Changed: line 2 now reads: Two loads]\n[New line after 6, call it 6a: Between]"
                    .into()
            )
        );
        assert_eq!(lines.follow(&note), None);
    }

    #[test]
    fn a_rewritten_note_is_sent_whole_with_its_labels() {
        let mut lines = sent("One\n\nTwo\nThree\nThe last line stays");
        assert_eq!(
            lines
                .follow("Another one\n\nAnother two\nAnother three\nAnd more\nThe last line stays"),
            Some(
                "[The note changed a lot. It now reads:]\n\
                 1| Another one\n3| Another two\n4| Another three\n4a| And more\n\
                 5| The last line stays"
                    .into()
            )
        );
    }

    #[test]
    fn many_changes_send_the_note_whole() {
        let long_line = "This line is long enough to outweigh all the others. ".repeat(100);
        let old = format!("{long_line}\n{}", vec!["old"; 41].join("\n"));
        let changed = |count: usize| with_rows(&old, 1..count + 1, &vec!["new"; count]);
        let mut lines = sent(&old);
        let few = lines.follow(&changed(40)).expect("40 changes");
        assert_eq!(few.lines().count(), 40);
        let mut lines = sent(&old);
        let many = lines.follow(&changed(41)).expect("41 changes");
        assert!(many.starts_with("[The note changed a lot. It now reads:]\n1| This line"));
        assert!(many.ends_with("\n42| new"));
    }

    #[test]
    fn what_was_never_sent_is_not_reported() {
        let mut lines = NoteLines::new(NOTE);
        lines.show(0..=3);
        let note = with_rows(NOTE, 5..8, &["Changed out of sight"]);
        assert_eq!(lines.follow(&note), None);
        assert_eq!(lines.unsent(&(0..=5)), Some(4..=5));
        assert_eq!(
            lines.follow(&with_rows(&note, 5..5, &["Written just now"])),
            Some("[New line after 5, call it 5a: Written just now]".into())
        );
        assert_eq!(lines.unsent(&(5..=5)), None);

        let rewritten = lines
            .follow("Everything\nis\nnew\nin\nthis\nnote\nnow")
            .expect("a rewritten note");
        assert_eq!(
            rewritten,
            "[The note changed a lot. It now reads:]\n\
             1| Everything\n2| is\n3| new\n4| in\n5a| note\n\
             (Lines you were not sent before are left out.)"
        );
        assert_eq!(lines.unsent(&(0..=6)), Some(4..=6));
    }

    #[test]
    fn a_label_is_found_in_the_note_as_it_is_now() {
        let lines = sent(NOTE);
        let now = with_rows(NOTE, 0..0, &["Typed", "above"]);
        assert_eq!(lines.row_now(label("3"), &now), Some(4));
        assert_eq!(lines.row_now(label("3"), NOTE), Some(2));
        assert_eq!(lines.row_now(label("3"), &with_rows(NOTE, 2..3, &[])), None);
        assert_eq!(
            lines.row_now(label("3"), &with_rows(&now, 4..5, &["Changed"])),
            Some(4)
        );
        assert_eq!(lines.row_now(label("0a"), &now), None);
        assert_eq!(lines.row_now(label("99"), NOTE), None);

        let mut lines = lines;
        lines.follow(&now);
        assert_eq!(lines.row_now(label("0b"), &now), Some(1));
        assert_eq!(lines.row_now(label("0b"), NOTE), None);
    }

    #[test]
    fn a_picture_pasted_as_text_is_cut() {
        let picture = "QUJD+/09".repeat(12_800);
        let note = format!("See ![](data:image/png;base64,{picture}==) here\nShort");
        let mut lines = NoteLines::new(&note);
        let shown = lines.show(0..=0);
        assert_eq!(shown, "1| See ![](data:image/png;base64,...) here");

        let changed = note.replace("See", "Look at");
        assert_eq!(
            sent(&format!("{note}\n{NOTE}")).follow(&format!("{changed}\n{NOTE}")),
            Some("[Changed: line 1 now reads: Look at ![](data:image/png;base64,...) here]".into())
        );

        for text in [
            "The data: a;base64,QUJD",
            "data:",
            "![](data:image/png,abc)",
        ] {
            assert_eq!(NoteLines::new(text).show(0..=0), format!("1| {text}"));
        }
        assert_eq!(
            NoteLines::new("é data: é data:a;base64,QUJD, data:b;base64,QUJD").show(0..=0),
            "1| é data: é data:a;base64,..., data:b;base64,..."
        );
    }

    #[test]
    fn unsent_rows_are_known() {
        let note = (1..=20)
            .map(|number| format!("Line {number}"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut lines = NoteLines::new(&note);
        lines.show(0..=9);
        assert_eq!(lines.unsent(&(8..=12)), Some(10..=12));
        lines.show(10..=12);
        assert_eq!(lines.unsent(&(8..=12)), None);

        let mut lines = NoteLines::new("a\n\nb\n\n");
        lines.show(0..=0);
        assert_eq!(lines.unsent(&(0..=4)), Some(2..=2));
    }

    #[test]
    fn labels_hold_through_any_edits() {
        let mut random = StdRng::seed_from_u64(11);
        for _ in 0..200 {
            let words = ["", "a", "b", "c", "d"];
            let mut note = vec![""; 8];
            note.fill_with(|| words[random.random_range(0..words.len())]);
            let mut lines = sent(&note.join("\n"));
            let mut names = HashMap::default();
            for _ in 0..10 {
                for _ in 0..random.random_range(1..4) {
                    let start = random.random_range(0..=note.len());
                    let end = random.random_range(start..=note.len().min(start + 3));
                    let new = random.random_range(0..3);
                    note.splice(
                        start..end,
                        words.iter().copied().cycle().skip(start).take(new),
                    );
                }
                let text = note.join("\n");
                let before = lines.clone();
                lines.follow(&text);
                assert!(lines.is_text(&text));
                assert_eq!(lines.follow(&text), None);

                let labels = lines.lines.iter().map(|line| line.label);
                let rows = labels.clone().zip(0..).collect::<HashMap<_, u32>>();
                assert_eq!(rows.len(), lines.lines.len(), "a name was used twice");
                for label in names.keys() {
                    let row_now = before.row_now(*label, &text);
                    assert_eq!(row_now, rows.get(label).copied(), "{label} in {text:?}");
                }
                names = rows;
                assert_eq!(lines.unsent(&(0..=lines.last_row())), None);
            }
        }
    }
}
