//! What the line has found, ready to be drawn: each thing as it stands on its own page, and where
//! it comes from.

use std::{path::Path, sync::Arc, time::Duration};

use gpui::SharedString;
use markdown_live_preview::{FoundPiece, Lights};

use crate::{
    course::{Answer, Asked, Found, FoundPlace, Said},
    reader::Visited,
};

pub struct Row {
    pub key: RowKey,
    pub target: Target,
    pub piece: FoundPiece,
    pub whence: Whence,
    /// A name or a heading, and not a piece of a page.
    pub is_way: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum RowKey {
    Found(Arc<Path>, FoundPlace, usize),
    Visited(Arc<Path>),
    NewNote,
}

#[derive(Clone, Debug)]
pub enum Target {
    /// What stands at `start` in the file.
    Place {
        path: Arc<Path>,
        start: usize,
        source: String,
    },
    Note(Arc<Path>),
    NewNote(String),
}

/// From the folder to the heading. What says nothing is left out.
#[derive(Clone, Default)]
pub struct Whence {
    pub course: Option<SharedString>,
    pub place: Vec<SharedString>,
}

pub fn found_rows(answer: &Answer) -> Vec<Row> {
    let asked = &answer.asked;
    answer
        .found
        .iter()
        .map(|found| found_row(found, asked))
        .collect()
}

fn found_row(found: &Found, asked: &Asked) -> Row {
    let word = |text: &str| {
        let words = crate::words::words_of(text);
        words.iter().any(|(_, word)| asked.lights_word(word))
    };
    let formula = |latex: &str| asked.lights_formula(latex);
    let lights = Lights {
        word: &word,
        formula: &formula,
    };
    let note = &found.note;
    let course = note
        .folder
        .rsplit('/')
        .find(|folder| !folder.is_empty())
        .map(|folder| SharedString::from(folder.to_string()));
    let (path, place, start) = found.key();
    let name = SharedString::from(note.name.clone());
    let (piece, places, target) = match found.place {
        FoundPlace::Note => (
            FoundPiece::plain(&note.name, &lights),
            Vec::new(),
            Target::Note(path.clone()),
        ),
        FoundPlace::Heading(heading) => {
            let range = note
                .headings
                .get(heading as usize)
                .map(|heading| heading.range.clone())
                .unwrap_or_default();
            (
                FoundPiece::new(note.title(heading), &lights),
                vec![name],
                Target::Place {
                    path: path.clone(),
                    start,
                    source: note.text.get(range).unwrap_or_default().to_string(),
                },
            )
        }
        FoundPlace::Piece(piece) => {
            let source = note.source(piece);
            let mut places = vec![name];
            places.extend(
                found
                    .heading()
                    .map(|heading| SharedString::from(heading_text(heading))),
            );
            (
                FoundPiece::new(source, &lights),
                places,
                Target::Place {
                    path: path.clone(),
                    start,
                    source: source.to_string(),
                },
            )
        }
    };
    Row {
        key: RowKey::Found(path, place, start),
        target,
        piece,
        whence: Whence {
            course,
            place: places,
        },
        is_way: !matches!(found.place, FoundPlace::Piece(_)),
    }
}

/// Without the marks of bold and of formulas.
fn heading_text(heading: &str) -> String {
    heading.replace(['*', '$', '`'], "")
}

pub fn new_note_row(name: &str) -> Row {
    Row {
        key: RowKey::NewNote,
        target: Target::NewNote(name.to_string()),
        piece: FoundPiece::plain(&format!("Begin a note called “{name}”"), &Lights::NONE),
        whence: Whence::default(),
        is_way: true,
    }
}

pub fn visited_row(visited: &Visited, name: &str, now: u64) -> Row {
    let ago = Duration::from_secs(now.saturating_sub(visited.seconds));
    Row {
        key: RowKey::Visited(visited.path.clone()),
        target: Target::Note(visited.path.clone()),
        piece: FoundPiece::plain(name, &Lights::NONE),
        whence: Whence {
            course: None,
            place: vec![when(ago).into()],
        },
        is_way: true,
    }
}

fn when(ago: Duration) -> String {
    const HOUR: u64 = 60 * 60;
    const DAY: u64 = 24 * HOUR;
    let several = |number: u64, thing: &str| match number {
        1 => format!("1 {thing} ago"),
        number => format!("{number} {thing}s ago"),
    };
    match ago.as_secs() {
        0..=59 => "just now".into(),
        seconds @ 60..HOUR => several(seconds / 60, "minute"),
        seconds @ HOUR..DAY => several(seconds / HOUR, "hour"),
        seconds => several(seconds / DAY, "day"),
    }
}

/// A line of words, some of which are keys.
pub type Foot = Vec<(SharedString, bool)>;

pub fn words(text: impl Into<SharedString>) -> Foot {
    vec![(text.into(), false)]
}

/// `**Enter** keeps it so.`
pub fn with_keys(text: &str) -> Foot {
    text.split("**")
        .enumerate()
        .filter(|(_, part)| !part.is_empty())
        .map(|(place, part)| (part.to_string().into(), place % 2 == 1))
        .collect()
}

pub fn said(said: &Said, has_rows: bool) -> Foot {
    match said {
        Said::ReadAs(word) => words(format!("Read as “{word}”.")),
        Said::Missing(missing) => {
            let mut quoted = missing.iter().map(|word| format!("“{word}”"));
            let last = quoted.next_back().unwrap_or_default();
            let before = quoted.collect::<Vec<_>>().join(", ");
            let missing = if before.is_empty() {
                format!("{last} is not in your notes.")
            } else {
                format!("{before} and {last} are not in your notes.")
            };
            words(if has_rows {
                format!("{missing} This has the rest.")
            } else {
                missing
            })
        }
        Said::NotTogether if has_rows => words("No place has all of it. This has the formula."),
        Said::NotTogether => words("No place in your notes has all of these words."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(foot: Foot) -> String {
        foot.iter().map(|(text, _)| text.as_ref()).collect()
    }

    #[test]
    fn test_what_is_told_is_a_sentence() {
        let missing = |words: &[&str]| Said::Missing(words.iter().map(|w| w.to_string()).collect());
        assert_eq!(
            plain(said(&missing(&["stif"]), false)),
            "“stif” is not in your notes."
        );
        assert_eq!(
            plain(said(&missing(&["entropy", "gas"]), true)),
            "“entropy” and “gas” are not in your notes. This has the rest."
        );
        let keys = with_keys("**Enter** keeps it.");
        assert_eq!(keys[0], ("Enter".into(), true));
        assert_eq!(when(Duration::from_secs(200)), "3 minutes ago");
        assert_eq!(when(Duration::from_secs(90_000)), "1 day ago");
    }
}
