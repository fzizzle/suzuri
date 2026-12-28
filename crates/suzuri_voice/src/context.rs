//! Every word Claude is sent is made here, but for `instructions`.

pub mod lines;
pub mod picture;
pub mod scan;

use std::{
    ops::{Range, RangeInclusive},
    path::PathBuf,
    sync::Arc,
};

use crate::{
    context::lines::{LineLabel, NoteLines},
    instructions::instructions,
    partner::{FULL_TEXT_LIMIT, Message, MessagePart, Opening, Picture, Question},
};

pub type Rows = RangeInclusive<u32>;

/// How many figures are sent at most, the nearest to the screen first.
pub const MAX_PICTURES: usize = 20;
/// The API takes 32 MB with one question, and base64 makes a picture a third larger.
const MAX_PICTURE_BYTES: usize = 15 * 1024 * 1024;
/// About 90,000 tokens, which leaves room for the talk.
const MAX_NOTE_BYTES: usize = 150 * 1024;
/// For what comes with one question: lines not sent before, and what was said.
const MAX_ADDED_BYTES: usize = 40 * 1024;
const MAX_SELECTED_BYTES: usize = 300;
const MAX_HEARD_CHARACTERS: usize = 200;

/// The open note and what it leads to, as the talk begins.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NoteSource {
    pub title: String,
    pub text: String,
    pub on_screen: Option<Rows>,
    pub figures: Vec<Figure>,
    /// The nearest to the screen first.
    pub linked: Vec<OtherNote>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Figure {
    /// Every row it stands on.
    pub rows: Vec<u32>,
    pub name: String,
    /// `None` if it could not be read.
    pub picture: Option<Arc<Picture>>,
}

impl Figure {
    /// How far away it stands. Of these, at most the first `MAX_PICTURES` are sent.
    pub fn distance(&self, on_screen: Option<&Rows>) -> u32 {
        let Some(on_screen) = on_screen else {
            return 0;
        };
        self.rows
            .iter()
            .map(|row| {
                let above = on_screen.start().saturating_sub(*row);
                let below = row.saturating_sub(*on_screen.end());
                above.max(below)
            })
            .min()
            .unwrap_or(u32::MAX)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OtherNote {
    pub path: PathBuf,
    pub text: Arc<str>,
}

impl OtherNote {
    fn title(&self) -> String {
        self.path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }
}

/// What was really sent as the talk began.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    pub title: String,
    pub pictures: usize,
    /// The titles of the linked notes that were sent in full.
    pub notes: Vec<String>,
}

/// What the student has in front of them as they ask.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Situation {
    pub on_screen: Option<Rows>,
    /// Where the line lies.
    pub beside: Option<Rows>,
    pub selected: Option<Selected>,
    /// From this row to the end of the note.
    pub covered_from: Option<u32>,
    /// Other rows that are kept from the student, in the order of the note.
    pub kept_from_view: Vec<Rows>,
    /// Rows in boxes that are closed on the page, in the order of the note.
    pub folded: Vec<Rows>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selected {
    pub rows: Rows,
    /// `None` if whole lines are selected.
    pub text: Option<String>,
}

/// What Claude knows about the open note.
#[derive(Clone, Debug)]
pub struct TalkContext {
    summary: Summary,
    /// As of the last message that is known to have arrived.
    arrived: NoteLines,
    /// As of the last message.
    sent: NoteLines,
}

impl TalkContext {
    pub fn open(source: NoteSource, earlier_talk: Option<&str>) -> (Self, Opening) {
        let NoteSource {
            title,
            text,
            on_screen,
            mut figures,
            linked,
        } = source;
        let on_screen = on_screen.as_ref();
        let mut lines = NoteLines::new(&text);
        let note = show_note(&mut lines, on_screen);
        let note = if note.is_empty() {
            "The open note is empty.".to_string()
        } else {
            format!("Open note:\n\n{note}")
        };
        let mut note_bytes = note.len();
        let mut parts = vec![MessagePart::Text(note)];

        figures.sort_by_key(|figure| figure.distance(on_screen));
        let mut left_out = figures.split_off(figures.len().min(MAX_PICTURES));
        let mut picture_bytes = 0;
        left_out.extend(figures.extract_if(.., |figure| {
            let size = figure
                .picture
                .as_ref()
                .map_or(0, |picture| picture.png.len());
            let fits = picture_bytes + size <= MAX_PICTURE_BYTES;
            if fits {
                picture_bytes += size;
            }
            !fits
        }));
        figures.sort_by(|one, other| one.rows.cmp(&other.rows));
        let mut pictures = 0;
        for figure in figures {
            let lines = lines_of(figure.rows);
            if let Some(picture) = figure.picture {
                parts.push(MessagePart::Text(format!("The figure on {lines}:")));
                parts.push(MessagePart::Picture(picture));
                pictures += 1;
            } else {
                parts.push(MessagePart::Text(format!(
                    "The figure on {lines} could not be read."
                )));
            }
        }
        if !left_out.is_empty() {
            let lines = lines_of(
                left_out
                    .into_iter()
                    .flat_map(|figure| figure.rows)
                    .collect(),
            );
            parts.push(MessagePart::Text(format!(
                "(Left out: the figures on {lines}.)"
            )));
        }

        let mut notes = Vec::new();
        let mut not_sent = 0;
        for note in linked {
            let title = note.title();
            let text = format!("Linked note:\n{}", unnumbered(&note.text));
            if note_bytes + text.len() <= FULL_TEXT_LIMIT {
                note_bytes += text.len();
                parts.push(MessagePart::Text(text));
                notes.push(title);
            } else {
                not_sent += 1;
            }
        }
        if not_sent > 0 {
            parts.push(MessagePart::Text(format!(
                "(Linked but not sent: {not_sent}.)"
            )));
        }

        if let Some(earlier_talk) = earlier_talk {
            parts.push(MessagePart::Text(format!(
                "What was said earlier in this talk:\n\
                 (After \"Student:\" the student speaks, after \"You:\" you do. After \
                 \"You, interrupted:\" stands only what the student heard of your answer.)\n{}",
                cut_in_the_middle(earlier_talk, MAX_ADDED_BYTES)
            )));
        }
        parts.push(MessagePart::Text(
            "The student has not said anything yet. Just say: ok".into(),
        ));

        let context = Self {
            summary: Summary {
                title,
                pictures,
                notes,
            },
            arrived: lines.clone(),
            sent: lines,
        };
        let opening = Opening {
            instructions: instructions(),
            message: Message { parts },
            note_bytes,
        };
        (context, opening)
    }

    pub fn summary(&self) -> &Summary {
        &self.summary
    }

    /// The question, and before it what Claude has to know to understand it. Until
    /// `arrived` is called, all that is new in the note is told again each time.
    pub fn question(
        &mut self,
        note_now: &str,
        situation: &Situation,
        question: &Question,
    ) -> Message {
        let mut lines = self.arrived.clone();
        let mut text = Vec::new();
        if let Some(changes) = lines.follow(note_now) {
            if changes.len() <= MAX_NOTE_BYTES {
                text.push(changes);
            } else {
                lines = NoteLines::new(note_now);
                text.push(format!(
                    "[The note changed a lot. It is sent again, with new line numbers:]\n{}",
                    show_note(&mut lines, situation.on_screen.as_ref())
                ));
            }
        }

        let selected = situation.selected.as_ref();
        let in_question = [
            situation.on_screen.as_ref(),
            situation.beside.as_ref(),
            selected.map(|selected| &selected.rows),
        ];
        for rows in in_question.into_iter().flatten() {
            if let Some(unsent) = lines.unsent(rows) {
                let mut window = Window::new(&lines, *unsent.start());
                window.grow_down(*unsent.end(), MAX_ADDED_BYTES);
                let shown = window.show(&mut lines, &unsent, MAX_ADDED_BYTES);
                text.push(format!("[Not sent before:]\n{shown}"));
            }
        }

        let place = |rows: &Rows| lines.describe(rows);
        let kept = &situation.kept_from_view;
        let under_sheet = situation.covered_from.map(|row| row..=u32::MAX);
        let covered_rows = together(kept.iter().cloned().chain(under_sheet));
        let covered = covered_rows.iter().filter_map(place).collect::<Vec<_>>();
        let folded_rows = together(situation.folded.iter().cloned());
        let folded = folded_rows
            .iter()
            .flat_map(|rows| without(rows, &covered_rows))
            .filter_map(|rows| place(&rows))
            .collect::<Vec<_>>();
        // What is folded is named only as folded, never as on screen or beside.
        let unfolded = |rows: &Rows| {
            without(rows, &folded_rows)
                .iter()
                .filter_map(place)
                .collect::<Vec<_>>()
        };
        let selected = selected.filter(|selected| {
            // What is selected would be said, also where the student cannot see it.
            let rows = &selected.rows;
            !kept
                .iter()
                .any(|kept| kept.start() <= rows.end() && rows.start() <= kept.end())
        });
        let selected = selected.and_then(|selected| {
            let place = place(&selected.rows)?;
            Some(match &selected.text {
                Some(text) => format!(
                    "Selected on {place}: \"{}\".",
                    cut_in_the_middle(text, MAX_SELECTED_BYTES)
                ),
                None => format!("Selected: {place}."),
            })
        });
        let on_screen = situation.on_screen.as_ref().map(|rows| without(rows, kept));
        let on_screen = on_screen.unwrap_or_default();
        let on_screen = on_screen.iter().flat_map(&unfolded).collect::<Vec<_>>();
        let beside = situation.beside.as_ref().map(&unfolded).unwrap_or_default();
        let screen = [
            (!on_screen.is_empty()).then(|| format!("On screen: {}.", on_screen.join(", "))),
            (!beside.is_empty()).then(|| format!("Beside: {}.", beside.join(", "))),
            selected,
            (!covered.is_empty()).then(|| format!("Covered: {}.", covered.join(", "))),
            (!folded.is_empty()).then(|| format!("Folded: {}.", folded.join(", "))),
        ];
        let screen = screen.into_iter().flatten().collect::<Vec<_>>();
        if !screen.is_empty() {
            text.push(format!("[{}]", screen.join(" ")));
        }

        if let Some(heard) = &question.heard {
            text.push(format!(
                "[You were interrupted after: \"{}\".]",
                last_words(heard, MAX_HEARD_CHARACTERS)
            ));
        }
        if question.replaces {
            text.push(
                "[This replaces the last question. Nothing of your answer to it was heard.]".into(),
            );
        }
        if question.typed {
            text.push("[Typed.]".into());
        }
        text.push(cut_in_the_middle(&question.text, MAX_ADDED_BYTES));

        self.sent = lines;
        Message {
            parts: vec![MessagePart::Text(text.join("\n"))],
        }
    }

    /// Call it when the first word of an answer comes, or its end.
    pub fn arrived(&mut self) {
        self.arrived = self.sent.clone();
    }

    /// Compares the whole note, so not for every frame.
    pub fn row_of(&self, label: LineLabel, note_now: &str) -> Option<u32> {
        self.sent.row_now(label, note_now)
    }
}

/// These rows in the order of the note, with what touches joined.
fn together(rows: impl Iterator<Item = Rows>) -> Vec<Rows> {
    let mut rows = rows.collect::<Vec<_>>();
    rows.sort_by_key(|rows| *rows.start());
    let mut joined: Vec<Rows> = Vec::new();
    for next in rows {
        match joined.last_mut() {
            Some(last) if *next.start() <= last.end().saturating_add(1) => {
                *last = *last.start()..=(*last.end()).max(*next.end());
            }
            _ => joined.push(next),
        }
    }
    joined
}

/// What is left of `rows` without `taken`, which is in the order of the note.
fn without(rows: &Rows, taken: &[Rows]) -> Vec<Rows> {
    let mut left = Vec::new();
    let mut start = *rows.start();
    for taken in taken {
        if taken.end() < &start || taken.start() > rows.end() {
            continue;
        }
        if *taken.start() > start {
            left.push(start..=taken.start() - 1);
        }
        start = taken.end().saturating_add(1);
    }
    if start <= *rows.end() {
        left.push(start..=*rows.end());
    }
    left
}

/// The whole note, or of a very long one the part around the screen.
fn show_note(lines: &mut NoteLines, on_screen: Option<&Rows>) -> String {
    let all = 0..=lines.last_row();
    let mut shown_whole = lines.clone();
    let whole = shown_whole.show(all.clone());
    if whole.len() <= MAX_NOTE_BYTES {
        *lines = shown_whole;
        return whole;
    }
    let (first, last) = on_screen.map_or((0, 0), |rows| (*rows.start(), *rows.end()));
    let mut window = Window::new(lines, first.min(*all.end()));
    window.grow_down(last, MAX_NOTE_BYTES);
    window.grow_up(MAX_NOTE_BYTES / 3);
    window.grow_down(*all.end(), MAX_NOTE_BYTES);
    window.grow_up(MAX_NOTE_BYTES);
    window.show(lines, &all, MAX_NOTE_BYTES)
}

/// The rows of a note that are to be shown, as many as there is room for.
struct Window {
    /// Of every row as it is shown.
    sizes: Vec<usize>,
    rows: Range<u32>,
    used: usize,
}

impl Window {
    fn new(lines: &NoteLines, start: u32) -> Self {
        let mut lines = lines.clone();
        Self {
            sizes: (0..=lines.last_row())
                .map(|row| lines.show(row..=row).len() + 1)
                .collect(),
            rows: start..start,
            used: 0,
        }
    }

    /// Takes the first row even if it alone is too long.
    fn grow_down(&mut self, last: u32, limit: usize) {
        while self.rows.end <= last
            && let Some(size) = self.sizes.get(self.rows.end as usize)
            && (self.rows.is_empty() || self.used + size <= limit)
        {
            self.used += size;
            self.rows.end += 1;
        }
    }

    fn grow_up(&mut self, limit: usize) {
        while let Some(row) = self.rows.start.checked_sub(1)
            && let Some(size) = self.sizes.get(row as usize)
            && self.used + size <= limit
        {
            self.used += size;
            self.rows.start = row;
        }
    }

    /// The rows it holds, and which of the wanted ones it does not.
    fn show(self, lines: &mut NoteLines, wanted: &Rows, limit: usize) -> String {
        let Range { start, end } = self.rows;
        let above = start
            .checked_sub(1)
            .and_then(|last| lines.describe(&(*wanted.start()..=last)));
        let below = lines.describe(&(end..=*wanted.end()));
        let mut shown = end
            .checked_sub(1)
            .map(|last| lines.show(start..=last))
            .unwrap_or_default();
        if shown.len() > limit {
            shown.truncate(shown.floor_char_boundary(limit));
            shown.push_str("\n(Left out: the rest of this line.)");
        }
        let left_out = above.into_iter().chain(below).collect::<Vec<_>>();
        if !left_out.is_empty() {
            shown.push_str(&format!("\n(Left out: {}.)", left_out.join(" and ")));
        }
        shown
    }
}

/// A linked note as it is, but for pictures pasted as text. It gets no numbers,
/// since a mark can only name a line of the open note.
fn unnumbered(text: &str) -> String {
    let mut lines = NoteLines::new(text);
    (0..=lines.last_row())
        .map(|row| {
            let line = lines.show(row..=row);
            line.split_once("| ")
                .map_or_else(String::new, |(_, text)| text.to_string())
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `line 12` or `lines 4, 12 and 40`, in a note that has just been numbered.
fn lines_of(mut rows: Vec<u32>) -> String {
    rows.sort_unstable();
    rows.dedup();
    let mut numbers = rows
        .iter()
        .map(|row| (row + 1).to_string())
        .collect::<Vec<_>>();
    match numbers.pop() {
        Some(last) if !numbers.is_empty() => format!("lines {} and {last}", numbers.join(", ")),
        last => format!("line {}", last.unwrap_or_default()),
    }
}

fn cut_in_the_middle(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_string();
    }
    let start = text.floor_char_boundary(limit / 2);
    let end = text.ceil_char_boundary(text.len() - limit / 2);
    format!("{} ... {}", &text[..start], &text[end..])
}

/// Whole words from the end of a text.
fn last_words(text: &str, characters: usize) -> &str {
    let text = text.trim();
    let Some((start, _)) = text.char_indices().rev().nth(characters.saturating_sub(1)) else {
        return text;
    };
    let (before, end) = text.split_at(start);
    if before.is_empty() || before.ends_with(char::is_whitespace) {
        return end.trim_start();
    }
    end.split_once(char::is_whitespace)
        .map_or(end, |(_, words)| words.trim_start())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::partner::ModelChoice;

    const LAST_PART: &str = "The student has not said anything yet. Just say: ok";

    fn numbered_lines(count: usize, length: usize) -> String {
        (1..=count)
            .map(|number| format!("{number:<length$}"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn picture(mark: u8) -> Arc<Picture> {
        Arc::new(Picture {
            png: vec![mark],
            width: 1,
            height: 1,
        })
    }

    fn figure(rows: &[u32], name: &str) -> Figure {
        Figure {
            rows: rows.to_vec(),
            name: name.into(),
            picture: Some(picture(rows.first().copied().unwrap_or_default() as u8)),
        }
    }

    fn other(name: &str, text: &str) -> OtherNote {
        OtherNote {
            path: format!("/notes/{name}.md").into(),
            text: text.into(),
        }
    }

    fn note(text: &str) -> NoteSource {
        NoteSource {
            title: "Beam".into(),
            text: text.into(),
            ..NoteSource::default()
        }
    }

    /// The texts of a message. A picture is `#` and its first byte.
    fn parts(message: &Message) -> Vec<String> {
        message
            .parts
            .iter()
            .map(|part| match part {
                MessagePart::Text(text) => text.clone(),
                MessagePart::Picture(picture) => {
                    format!("#{}", picture.png.first().expect("a mark"))
                }
            })
            .collect()
    }

    fn opened(source: NoteSource) -> (TalkContext, Vec<String>) {
        let (context, opening) = TalkContext::open(source, None);
        (context, parts(&opening.message))
    }

    fn spoken(text: &str) -> Question {
        Question {
            text: text.into(),
            typed: false,
            replaces: false,
            heard: None,
        }
    }

    fn ask(context: &mut TalkContext, note_now: &str, situation: &Situation) -> String {
        parts(&context.question(note_now, situation, &spoken("Why?"))).concat()
    }

    #[test]
    fn the_first_message_holds_the_note_its_figure_and_ends_with_ok() {
        let (context, opening) = TalkContext::open(
            NoteSource {
                title: "Beam deflection".into(),
                text: "---\nlang: en\n---\n\n![[beam.png]]\nIt bends.".into(),
                on_screen: Some(0..=5),
                figures: vec![figure(&[4], "beam.png")],
                linked: vec![
                    other("Method", "First cut.\n\nThen sum."),
                    other("Lab", "Steel."),
                ],
            },
            None,
        );
        assert_eq!(
            parts(&opening.message),
            [
                "Open note:\n\n\
                 1| ---\n2| lang: en\n3| ---\n5| ![[beam.png]]\n6| It bends.",
                "The figure on line 5:",
                "#4",
                "Linked note:\nFirst cut.\n\nThen sum.",
                "Linked note:\nSteel.",
                LAST_PART,
            ]
        );
        assert_eq!(opening.instructions, instructions());
        assert_eq!(
            context.summary(),
            &Summary {
                title: "Beam deflection".into(),
                pictures: 1,
                notes: vec!["Method".into(), "Lab".into()],
            }
        );
    }

    #[test]
    fn a_figure_used_twice_is_sent_once() {
        let (context, parts) = opened(NoteSource {
            figures: vec![figure(&[11, 39, 39], "a.png"), figure(&[3, 5, 7], "b.png")],
            ..note(&numbered_lines(50, 2))
        });
        assert_eq!(
            parts[1..5],
            [
                "The figure on lines 4, 6 and 8:",
                "#3",
                "The figure on lines 12 and 40:",
                "#11"
            ]
        );
        assert_eq!(context.summary().pictures, 2);
    }

    #[test]
    fn a_figure_that_cannot_be_read_is_located_by_line() {
        let (context, parts) = opened(NoteSource {
            figures: vec![Figure {
                picture: None,
                ..figure(&[11], "plot.png")
            }],
            ..note(&numbered_lines(20, 2))
        });
        assert_eq!(parts[1], "The figure on line 12 could not be read.");
        assert_eq!(parts.len(), 3);
        assert_eq!(context.summary().pictures, 0);
    }

    #[test]
    fn only_so_many_figures_are_sent() {
        let (context, parts) = opened(NoteSource {
            on_screen: Some(100..=110),
            figures: (0..25)
                .map(|number| figure(&[number * 10], "a.png"))
                .collect(),
            ..note(&numbered_lines(250, 2))
        });
        assert_eq!(context.summary().pictures, MAX_PICTURES);
        assert_eq!(parts[1], "The figure on line 11:");
        assert_eq!(parts[39], "The figure on line 201:");
        assert_eq!(
            parts[41],
            "(Left out: the figures on lines 1, 211, 221, 231 and 241.)"
        );
        assert_eq!(parts.len(), 43);
    }

    #[test]
    fn large_figures_are_sent_while_they_fit() {
        let sized = |row: u32, size: usize| Figure {
            picture: Some(Arc::new(Picture {
                png: vec![row as u8; size],
                width: 1200,
                height: 900,
            })),
            ..figure(&[row], "photo.png")
        };
        let mut figures = (0..8)
            .map(|number| sized(number * 10, 3_000_000))
            .collect::<Vec<_>>();
        figures.push(sized(90, 1000));
        let (context, parts) = opened(NoteSource {
            on_screen: Some(20..=25),
            figures,
            ..note(&numbered_lines(100, 2))
        });
        let sent = parts
            .iter()
            .filter(|part| part.starts_with('#'))
            .collect::<Vec<_>>();
        assert_eq!(sent, ["#0", "#10", "#20", "#30", "#40", "#90"]);
        assert_eq!(context.summary().pictures, 6);
        assert_eq!(parts[13], "(Left out: the figures on lines 51, 61 and 71.)");
        assert_eq!(parts.len(), 15);
    }

    #[test]
    fn linked_notes_are_sent_in_full_while_they_fit() {
        let kilobytes = |count: usize| "abcdefg\n".repeat(count * 128);
        let (context, opening) = TalkContext::open(
            NoteSource {
                linked: vec![
                    other("Near", &kilobytes(15)),
                    other("Method", &kilobytes(20)),
                    other("Far", &kilobytes(5)),
                    other("Lab", &kilobytes(20)),
                ],
                ..note(&kilobytes(10))
            },
            None,
        );
        let parts = parts(&opening.message);
        assert_eq!(context.summary().notes, ["Near", "Far"]);
        assert!(parts[1].starts_with("Linked note:\nabcdefg\n"));
        assert!(parts[2].starts_with("Linked note:\nabcdefg\n"));
        assert_eq!(parts[3], "(Linked but not sent: 2.)");
        assert_eq!(parts.len(), 5);
        assert_eq!(
            opening.note_bytes,
            parts[..3].iter().map(String::len).sum::<usize>()
        );
        assert!(opening.note_bytes > 30 * 1024 && opening.note_bytes <= FULL_TEXT_LIMIT);
        assert_eq!(
            ModelChoice::ClaudeByLength.claude_model(opening.note_bytes),
            Some("opus")
        );
    }

    #[test]
    fn a_linked_note_that_does_not_fit_is_counted() {
        let (context, parts) = opened(NoteSource {
            linked: vec![other("Method", "First cut."), other("Lab", "Steel.")],
            ..note(&numbered_lines(500, 100))
        });
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[1], "(Linked but not sent: 2.)");
        assert!(!parts.concat().contains("Steel"));
        assert_eq!(context.summary().notes, Vec::<String>::new());
    }

    #[test]
    fn a_note_over_the_limit_goes_alone_to_the_larger_model() {
        let (_, opening) = TalkContext::open(note(&numbered_lines(500, 100)), None);
        assert_eq!(
            ModelChoice::ClaudeByLength.claude_model(opening.note_bytes),
            Some("sonnet")
        );
        let (_, shorter) = TalkContext::open(note(&numbered_lines(300, 100)), None);
        assert_eq!(
            ModelChoice::ClaudeByLength.claude_model(shorter.note_bytes),
            Some("opus")
        );
    }

    #[test]
    fn linked_notes_have_no_line_numbers() {
        let picture = "QUJD".repeat(20_000);
        let text = format!("| a | b |\n\n![](data:image/png;base64,{picture})\n12| x");
        let (_, parts) = opened(NoteSource {
            linked: vec![other("Method", &text)],
            ..note("Text")
        });
        assert_eq!(
            parts[1],
            "Linked note:\n| a | b |\n\n![](data:image/png;base64,...)\n12| x"
        );
    }

    #[test]
    fn a_note_with_nothing_beside_it_is_enough() {
        let (_, parts) = opened(note("It bends."));
        assert_eq!(parts, ["Open note:\n\n1| It bends.", LAST_PART]);
    }

    #[test]
    fn an_empty_note_can_be_talked_about() {
        for text in ["", "\n \n"] {
            let (mut context, parts) = opened(NoteSource {
                title: "Untitled".into(),
                ..note(text)
            });
            assert_eq!(parts, ["The open note is empty.", LAST_PART]);
            assert_eq!(ask(&mut context, text, &Situation::default()), "Why?");
            let question = ask(&mut context, "It bends.", &Situation::default());
            assert!(question.contains("1| It bends."), "{question}");
        }
    }

    #[test]
    fn an_earlier_talk_is_passed_on() {
        let earlier = "Student: Why four?\nYou, interrupted: All four sides";
        let (_, opening) = TalkContext::open(note("It bends."), Some(earlier));
        let parts = parts(&opening.message);
        assert_eq!(parts.len(), 3);
        assert!(parts[1].starts_with("What was said earlier in this talk:\n"));
        assert!(parts[1].ends_with(&format!("\n{earlier}")));
        for name in ["\"Student:\"", "\"You:\"", "\"You, interrupted:\""] {
            assert!(parts[1].contains(name), "{name} is not explained");
        }
        assert_eq!(parts[2], LAST_PART);
    }

    #[test]
    fn a_question_has_one_line_about_the_screen() {
        let text = numbered_lines(240, 2);
        let (mut context, _) = opened(note(&text));
        let question = context.question(
            &text,
            &Situation {
                on_screen: Some(90..=101),
                beside: Some(97..=97),
                selected: Some(Selected {
                    rows: 97..=97,
                    text: Some("C_1 = 0".into()),
                }),
                covered_from: Some(140),
                kept_from_view: Vec::new(),
                folded: Vec::new(),
            },
            &spoken("Why is that zero?"),
        );
        assert_eq!(
            parts(&question),
            ["[On screen: lines 91 to 102. Beside: line 98. \
              Selected on line 98: \"C_1 = 0\". Covered: lines 141 to 240.]\n\
              Why is that zero?"]
        );
    }

    /// What an exam or the covers of a sheet keep from the student is said as what lies under
    /// the sheet is.
    #[test]
    fn what_is_kept_from_view_is_said_to_be_covered() {
        let text = numbered_lines(20, 2);
        let (mut context, _) = opened(note(&text));
        let situation = Situation {
            on_screen: Some(0..=11),
            selected: Some(Selected {
                rows: 5..=5,
                text: Some("C".into()),
            }),
            kept_from_view: vec![4..=6, 9..=19],
            covered_from: Some(15),
            ..Situation::default()
        };
        assert_eq!(
            ask(&mut context, &text, &situation),
            "[On screen: lines 1 to 4, lines 8 to 9. Covered: lines 5 to 7, lines 10 to 20.]\nWhy?"
        );
    }

    #[test]
    fn folded_lines_are_named_after_covered() {
        let text = numbered_lines(20, 2);
        let (mut context, _) = opened(note(&text));
        let situation = Situation {
            on_screen: Some(0..=4),
            kept_from_view: vec![2..=3],
            folded: vec![4..=5],
            ..Situation::default()
        };
        assert_eq!(
            ask(&mut context, &text, &situation),
            "[On screen: lines 1 to 2. Covered: lines 3 to 4. Folded: lines 5 to 6.]\nWhy?"
        );
        assert_eq!(ask(&mut context, &text, &Situation::default()), "Why?");
    }

    #[test]
    fn a_covered_line_is_never_also_folded() {
        let text = numbered_lines(20, 2);
        let (mut context, _) = opened(note(&text));
        let cases = [
            (
                Situation {
                    kept_from_view: vec![4..=6],
                    folded: vec![4..=6],
                    ..Situation::default()
                },
                "[Covered: lines 5 to 7.]\nWhy?",
            ),
            (
                Situation {
                    kept_from_view: vec![5..=6],
                    folded: vec![4..=6],
                    ..Situation::default()
                },
                "[Covered: lines 6 to 7. Folded: line 5.]\nWhy?",
            ),
            (
                Situation {
                    covered_from: Some(5),
                    folded: vec![4..=6],
                    ..Situation::default()
                },
                "[Covered: lines 6 to 20. Folded: line 5.]\nWhy?",
            ),
        ];
        for (situation, sent) in cases {
            assert_eq!(ask(&mut context, &text, &situation), sent);
        }
    }

    #[test]
    fn folded_ranges_that_touch_are_named_as_one() {
        let text = numbered_lines(20, 2);
        let (mut context, _) = opened(note(&text));
        let situation = Situation {
            folded: vec![3..=4, 5..=6, 9..=10],
            ..Situation::default()
        };
        assert_eq!(
            ask(&mut context, &text, &situation),
            "[Folded: lines 4 to 7, lines 10 to 11.]\nWhy?"
        );
    }

    #[test]
    fn a_folded_line_is_not_named_beside() {
        let text = numbered_lines(20, 2);
        let (mut context, _) = opened(note(&text));
        let cases = [
            (
                Situation {
                    beside: Some(2..=3),
                    folded: vec![3..=3],
                    ..Situation::default()
                },
                "[Beside: line 3. Folded: line 4.]\nWhy?",
            ),
            (
                Situation {
                    beside: Some(2..=4),
                    folded: vec![4..=4],
                    ..Situation::default()
                },
                "[Beside: lines 3 to 4. Folded: line 5.]\nWhy?",
            ),
        ];
        for (situation, sent) in cases {
            assert_eq!(ask(&mut context, &text, &situation), sent);
        }
    }

    #[test]
    fn whole_lines_that_are_selected_are_only_named() {
        let (mut context, _) = opened(note("a\nb\nc"));
        let selected = |rows, text: Option<String>| Situation {
            selected: Some(Selected { rows, text }),
            ..Situation::default()
        };
        assert_eq!(
            ask(&mut context, "a\nb\nc", &selected(1..=2, None)),
            "[Selected: lines 2 to 3.]\nWhy?"
        );
        let long = format!("start{}end", "é".repeat(1000));
        let question = ask(&mut context, "a\nb\nc", &selected(0..=2, Some(long)));
        assert!(question.starts_with("[Selected on lines 1 to 3: \"start"));
        assert!(question.ends_with("end\".]\nWhy?"));
        assert!(question.contains("é ... é"));
        assert!(question.chars().count() < 350);
    }

    #[test]
    fn what_does_not_apply_is_left_out() {
        let (mut context, _) = opened(note("a\n\nb"));
        assert_eq!(ask(&mut context, "a\n\nb", &Situation::default()), "Why?");
        let blank = Situation {
            on_screen: Some(0..=2),
            beside: Some(1..=1),
            selected: Some(Selected {
                rows: 1..=1,
                text: None,
            }),
            covered_from: Some(3),
            kept_from_view: Vec::new(),
            folded: Vec::new(),
        };
        assert_eq!(
            ask(&mut context, "a\n\nb\n", &blank),
            "[On screen: lines 1 to 3.]\nWhy?"
        );
    }

    #[test]
    fn blank_lines_at_the_ends_are_not_named() {
        let text = "\na\n\nb\n\nc\n\n";
        let (mut context, _) = opened(note(text));
        let situation = Situation {
            on_screen: Some(0..=4),
            covered_from: Some(4),
            ..Situation::default()
        };
        assert_eq!(
            ask(&mut context, text, &situation),
            "[On screen: lines 2 to 4. Covered: line 6.]\nWhy?"
        );
    }

    #[test]
    fn changes_come_before_the_line_about_the_screen() {
        let text = numbered_lines(20, 10);
        let (mut context, _) = opened(note(&text));
        let now = text.replacen("5         ", "It bends.\nTwice.", 1);
        let situation = Situation {
            on_screen: Some(5..=5),
            ..Situation::default()
        };
        assert_eq!(
            ask(&mut context, &now, &situation),
            "[Changed: line 5 now reads: It bends.]\n\
             [New line after 5, call it 5a: Twice.]\n\
             [On screen: line 5a.]\nWhy?"
        );
        context.arrived();
        assert_eq!(
            ask(&mut context, &now, &situation),
            "[On screen: line 5a.]\nWhy?"
        );
        let label = "5a".parse().expect("a label");
        assert_eq!(context.row_of(label, &now), Some(5));
        assert_eq!(context.row_of(label, &format!("Above\n{now}")), Some(6));
        assert_eq!(context.row_of(label, &text), None);
    }

    #[test]
    fn a_change_is_repeated_until_it_arrived() {
        let text = numbered_lines(20, 10);
        let (mut context, _) = opened(note(&text));
        let now = text.replacen("5         ", "It bends.", 1);
        let changed = "[Changed: line 5 now reads: It bends.]\nWhy?";
        assert_eq!(ask(&mut context, &now, &Situation::default()), changed);
        assert_eq!(ask(&mut context, &now, &Situation::default()), changed);
        context.arrived();
        assert_eq!(ask(&mut context, &now, &Situation::default()), "Why?");
    }

    #[test]
    fn an_interruption_is_told() {
        let (mut context, _) = opened(note("a"));
        let mut asked = |question: Question| {
            let situation = Situation {
                on_screen: Some(0..=0),
                ..Situation::default()
            };
            parts(&context.question("a", &situation, &question)).concat()
        };
        let screen = "[On screen: line 1.]\n";
        assert_eq!(asked(spoken("Why?")), format!("{screen}Why?"));
        assert_eq!(
            asked(Question {
                heard: Some("so the slope is zero".into()),
                ..spoken("Why?")
            }),
            format!("{screen}[You were interrupted after: \"so the slope is zero\".]\nWhy?")
        );
        assert_eq!(
            asked(Question {
                replaces: true,
                ..spoken("Why?")
            }),
            format!(
                "{screen}[This replaces the last question. Nothing of your answer to it was \
                 heard.]\nWhy?"
            )
        );
        assert_eq!(
            asked(Question {
                replaces: true,
                heard: Some("The slope".into()),
                ..spoken("Why?")
            }),
            format!(
                "{screen}[You were interrupted after: \"The slope\".]\n\
                 [This replaces the last question. Nothing of your answer to it was heard.]\nWhy?"
            )
        );
        assert_eq!(
            asked(Question {
                typed: true,
                ..spoken("Why?")
            }),
            format!("{screen}[Typed.]\nWhy?")
        );

        let long = format!("Not this. {}the end", "One more word ".repeat(40));
        let question = asked(Question {
            heard: Some(long),
            ..spoken("Why?")
        });
        assert!(!question.contains("Not this"));
        assert!(question.contains("the end\".]"));
        let (_, heard) = question.split_once("after: \"").expect("what was heard");
        let (heard, _) = heard.split_once('"').expect("the end of it");
        assert!((190..=200).contains(&heard.chars().count()), "{heard}");
    }

    #[test]
    fn a_very_long_note_is_sent_around_the_screen() {
        let text = numbered_lines(10_000, 60);
        let (mut context, opening) = TalkContext::open(
            NoteSource {
                on_screen: Some(5000..=5030),
                ..note(&text)
            },
            None,
        );
        let opened = parts(&opening.message);
        assert!(opened[0].len() > MAX_NOTE_BYTES - 1024);
        assert!(opened[0].len() < MAX_NOTE_BYTES + 1024);
        assert!(opened[0].contains("\n5001| 5001 ") && opened[0].contains("\n5031| 5031 "));
        let left_out = opened[0].lines().last().expect("a last line");
        assert!(
            left_out.starts_with("(Left out: lines 1 to 4") && left_out.contains(" and lines 6"),
            "{left_out}"
        );
        assert!(left_out.ends_with(" to 10000.)"), "{left_out}");

        let elsewhere = Situation {
            on_screen: Some(100..=102),
            ..Situation::default()
        };
        let lines = |rows: Range<u32>| {
            rows.map(|number| format!("{number}| {number:<60}\n"))
                .collect::<String>()
        };
        assert_eq!(
            ask(&mut context, &text, &elsewhere),
            format!(
                "[Not sent before:]\n{}[On screen: lines 101 to 103.]\nWhy?",
                lines(101..104)
            )
        );
        context.arrived();
        assert_eq!(
            ask(&mut context, &text, &elsewhere),
            "[On screen: lines 101 to 103.]\nWhy?"
        );
    }

    #[test]
    fn a_very_long_note_is_sent_from_its_start_without_a_screen() {
        let (_, parts) = opened(note(&numbered_lines(10_000, 60)));
        assert!(parts[0].starts_with("Open note:\n\n1| 1 "));
        assert!(parts[0].len() > MAX_NOTE_BYTES - 1024);
        let (_, parts) = opened(NoteSource {
            on_screen: Some(9990..=9999),
            ..note(&numbered_lines(10_000, 60))
        });
        assert!(parts[0].len() > MAX_NOTE_BYTES - 1024);
        assert!(parts[0].contains("\n10000| 10000 "));
    }

    #[test]
    fn no_message_grows_without_end() {
        let line = "x".repeat(1_000_000);
        let (mut context, opened) = opened(note(&line));
        assert!(opened[0].len() < MAX_NOTE_BYTES + 1024);
        assert!(opened[0].contains("(Left out: the rest of this line.)"));
        let question = context.question("a", &Situation::default(), &spoken(&line));
        assert!(parts(&question).concat().len() < MAX_NOTE_BYTES);

        // Everything selected in a note of which only a part was sent.
        let text = numbered_lines(10_000, 60);
        let (mut context, _) = self::opened(note(&text));
        let everything = Situation {
            selected: Some(Selected {
                rows: 0..=9999,
                text: None,
            }),
            ..Situation::default()
        };
        let question = ask(&mut context, &text, &everything);
        assert!(question.len() < MAX_ADDED_BYTES + 1024);
        assert!(question.contains("\n(Left out: lines "), "{question}");
        assert!(question.ends_with("[Selected: lines 1 to 10000.]\nWhy?"));
    }

    #[test]
    fn a_note_too_much_of_which_is_new_is_sent_again() {
        let (mut context, _) = opened(note("It bends."));
        let text = numbered_lines(10_000, 60);
        let situation = Situation {
            on_screen: Some(5000..=5030),
            ..Situation::default()
        };
        let question = ask(&mut context, &text, &situation);
        assert!(question.starts_with("[The note changed a lot. It is sent again"));
        assert!(question.contains("\n5001| 5001 "));
        assert!(question.contains("\n(Left out: lines 1 to 4"));
        assert!(question.len() < MAX_NOTE_BYTES + 1024);
        let label = "5001".parse().expect("a label");
        assert_eq!(context.row_of(label, &text), Some(5000));
    }
}
