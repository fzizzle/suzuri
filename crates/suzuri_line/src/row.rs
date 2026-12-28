//! What the line has found, ready to be drawn: each thing as it stands on its own page, and where
//! it comes from.

use std::{path::Path, sync::Arc, time::Duration};

use gpui::{EntityId, SharedString};
use markdown_live_preview::{FoundPiece, Lights};

use crate::{
    course::{Answer, Asked, Found, FoundPlace, Said},
    files::{FoundFile, Named, TypedPlace},
    help,
    reader::Visited,
};

pub struct Row {
    pub key: RowKey,
    pub target: Target,
    pub piece: FoundPiece,
    pub whence: Whence,
    /// A name or a heading, and not a piece of a page.
    pub is_way: bool,
    /// Of a row that is the name of a file.
    pub file: Option<FileName>,
}

/// It has one line, so it is known how much room there is beside it.
pub struct FileName {
    pub name: SharedString,
    /// The line that was asked for, or how many files are of its kind.
    pub beside: Option<SharedString>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum RowKey {
    Found(Arc<Path>, FoundPlace, usize),
    File(Arc<Path>),
    Visited(Arc<Path>),
    Heading(usize),
    Unsaved(EntityId),
    Help(usize),
    NewNote,
}

#[derive(Clone, Debug)]
pub enum Target {
    /// What stands at `start` in the file.
    Place {
        path: Arc<Path>,
        start: usize,
        source: String,
        /// How far before it the heading stands by which the page is placed.
        under: Option<usize>,
    },
    File {
        path: Arc<Path>,
        place: Option<TypedPlace>,
    },
    Heading {
        start: usize,
        source: String,
    },
    Unsaved(EntityId),
    Help(help::Item),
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
    let course = last_folder(&note.folder);
    let (path, place, start) = found.key();
    let name = SharedString::from(note.name.clone());
    let mut file = None;
    let (piece, places, target) = match found.place {
        FoundPlace::Note => {
            let name = shortened(&note.name);
            let piece = FoundPiece::plain(&name, &lights);
            file = Some(FileName {
                name: name.into(),
                beside: None,
            });
            let target = Target::File {
                path: path.clone(),
                place: None,
            };
            (piece, Vec::new(), target)
        }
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
                    under: None,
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
                    under: found.under.map(|heading| start.saturating_sub(heading)),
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
        file,
    }
}

fn last_folder(way: &str) -> Option<SharedString> {
    let folder = way.rsplit('/').find(|folder| !folder.is_empty());
    folder.map(|folder| SharedString::from(folder.to_string()))
}

/// The name of a file. Where many are of one kind, it is the one that Enter opens.
pub fn file_row(found: &FoundFile, named: &Named) -> Row {
    let word = |text: &str| {
        let words = crate::words::words_of(text);
        words.iter().any(|(_, word)| named.lights_word(word))
    };
    let lights = Lights {
        word: &word,
        ..Lights::NONE
    };
    let line = named.place.map(|place| format!("line {}", place.line));
    let others = (found.more > 0).then(|| format!("and {} more", found.more));
    let beside = line.or(others).map(SharedString::from);
    let name = shortened(&found.name);
    Row {
        key: RowKey::File(found.path.clone()),
        target: Target::File {
            path: found.path.clone(),
            place: named.place,
        },
        piece: FoundPiece::plain(&name, &lights),
        whence: Whence {
            course: last_folder(&found.folder),
            place: Vec::new(),
        },
        is_way: true,
        file: Some(FileName {
            name: name.into(),
            beside,
        }),
    }
}

/// On one line. The beginning says what it is, and the end which one.
fn shortened(name: &str) -> String {
    const LONGEST: usize = 44;
    const END: usize = 16;
    let count = name.chars().count();
    if count <= LONGEST {
        return name.to_string();
    }
    let start = name.chars().take(LONGEST - END - 1);
    let end = name.chars().skip(count - END);
    start.chain(['…']).chain(end).collect()
}

/// Without the marks of bold and of formulas.
fn heading_text(heading: &str) -> String {
    heading.replace(['*', '$', '`'], "")
}

pub fn heading_row(start: usize, title: &str, source: &str) -> Row {
    Row {
        key: RowKey::Heading(start),
        target: Target::Heading {
            start,
            source: source.to_string(),
        },
        piece: FoundPiece::new(title, &Lights::NONE),
        whence: Whence::default(),
        is_way: true,
        file: None,
    }
}

pub fn unsaved_row(editor: EntityId, name: &str) -> Row {
    let name = shortened(name);
    Row {
        key: RowKey::Unsaved(editor),
        target: Target::Unsaved(editor),
        piece: FoundPiece::plain(&name, &Lights::NONE),
        whence: Whence {
            course: None,
            place: vec!["not saved yet".into()],
        },
        is_way: true,
        file: Some(FileName {
            name: name.into(),
            beside: None,
        }),
    }
}

pub fn new_note_row(name: &str) -> Row {
    Row {
        key: RowKey::NewNote,
        target: Target::NewNote(name.to_string()),
        piece: FoundPiece::plain(&format!("Begin a note called “{name}”"), &Lights::NONE),
        whence: Whence::default(),
        is_way: true,
        file: None,
    }
}

pub fn help_row(item: help::Item) -> Row {
    let key = RowKey::Help(item.id());
    let group = SharedString::from(item.group.name());
    let word = item.word;
    Row {
        key,
        target: Target::Help(item),
        piece: FoundPiece::plain(word, &Lights::NONE),
        whence: Whence {
            course: Some(group),
            place: Vec::new(),
        },
        is_way: true,
        file: None,
    }
}

pub fn visited_row(visited: &Visited, name: &str, now: u64) -> Row {
    let ago = Duration::from_secs(now.saturating_sub(visited.seconds));
    let name = shortened(name);
    Row {
        key: RowKey::Visited(visited.path.clone()),
        target: Target::File {
            path: visited.path.clone(),
            place: None,
        },
        piece: FoundPiece::plain(&name, &Lights::NONE),
        whence: Whence {
            course: None,
            place: vec![when(ago).into()],
        },
        is_way: true,
        file: Some(FileName {
            name: name.into(),
            beside: None,
        }),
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

/// What a click on a hint does: the same as the key it names.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Press {
    Enter,
    Escape,
    Down,
    Help,
}

/// The hints of `foot`, each a key with what is said of it, and the words around them.
pub fn hints(foot: Foot) -> Vec<(Foot, Option<Press>)> {
    let mut pieces: Vec<(Foot, Option<Press>)> = Vec::new();
    for (part, is_key) in foot {
        // A key that is held, or pressed on a row of the page, is not one of these.
        let is_told_how = pieces
            .last()
            .and_then(|(piece, _)| piece.last())
            .is_some_and(|(words, _)| words.ends_with("Hold ") || words.ends_with("Press "));
        let press = match part.as_ref() {
            "Enter" => Some(Press::Enter),
            "Esc" => Some(Press::Escape),
            "↓" => Some(Press::Down),
            "?" => Some(Press::Help),
            _ => None,
        };
        let press = press.filter(|_| is_key && !is_told_how);
        match pieces.last_mut() {
            Some((piece, _)) if press.is_none() => piece.push((part, is_key)),
            _ => {
                // What stands between two hints belongs to neither.
                let between = pieces.last_mut().and_then(|(piece, press)| {
                    press.is_some().then(|| end_of_hint(piece)).flatten()
                });
                pieces.extend(between.map(|between| (words(between), None)));
                pieces.push((vec![(part, is_key)], press));
            }
        }
    }
    pieces
}

/// Takes the blank or the comma after a hint away from it.
fn end_of_hint(hint: &mut Foot) -> Option<String> {
    let mut between = String::new();
    while let Some((part, false)) = hint.pop_if(|(_, is_key)| !*is_key) {
        let kept = part.trim_end_matches([' ', ',']);
        between.insert_str(0, &part[kept.len()..]);
        if !kept.is_empty() {
            hint.push((kept.to_string().into(), false));
            break;
        }
    }
    (!between.is_empty()).then_some(between)
}

pub fn said(said: &Said, has_rows: bool) -> Foot {
    match said {
        Said::ReadAs(word) => words(format!("Read as “{word}”.")),
        Said::Missing(missing) => {
            let mut quoted = missing.iter().map(|word| format!("“{word}”"));
            let last = quoted.next_back().unwrap_or_default();
            let before = quoted.collect::<Vec<_>>().join(", ");
            let missing = if before.is_empty() {
                format!("{last} is not in what your notes show.")
            } else {
                format!("{before} and {last} are not in what your notes show.")
            };
            words(if has_rows {
                format!("{missing} This has the rest.")
            } else {
                missing
            })
        }
        Said::NotTogether if has_rows => {
            words("No place that shows has all of it. This has the formula.")
        }
        Said::NotTogether => words("No place that shows has all of these words."),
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
            "“stif” is not in what your notes show."
        );
        assert_eq!(
            plain(said(&missing(&["entropy", "gas"]), true)),
            "“entropy” and “gas” are not in what your notes show. This has the rest."
        );
        let long = format!("{} 2025 b.pdf", "report ".repeat(12));
        assert_eq!(shortened(&long).chars().count(), 44);
        assert!(shortened(&long).ends_with("2025 b.pdf"));
        let keys = with_keys("**Enter** keeps it.");
        assert_eq!(keys[0], ("Enter".into(), true));
        assert_eq!(when(Duration::from_secs(200)), "3 minutes ago");
        assert_eq!(when(Duration::from_secs(90_000)), "1 day ago");
    }
}
