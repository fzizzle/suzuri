//! The pictures that a formula book keeps its formulas as, for what a step needs from it.

use std::{collections::HashMap, ops::Range, path::PathBuf};

use editor::Editor;
use gpui::{App, Entity, Task};
use markdown_live_preview::{LinkedFile, find_linked_file, find_picture_of, only_picture};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

use crate::needs::book_links;

/// For each link of the second file into a book, the picture that stands there for the formula.
pub(crate) fn find_pictures(
    note: &Entity<Editor>,
    file: &str,
    cx: &mut App,
) -> Task<HashMap<String, PathBuf>> {
    let links = book_links(file);
    let project = note.read(cx).project().cloned();
    let Some(fs) = project.map(|project| project.read(cx).fs().clone()) else {
        return Task::ready(HashMap::new());
    };
    let note = note.clone();
    cx.spawn(async move |cx| {
        let mut pictures = HashMap::new();
        for link in links {
            let Some((name, heading)) = link.split_once('#') else {
                continue;
            };
            let name = LinkedFile::Note(name.to_string());
            let Some(book) = cx.update(|cx| find_linked_file(&note, name, cx)).await else {
                continue;
            };
            let Ok(text) = fs.load(&book).await else {
                continue;
            };
            // In "Book#Chapter#Section" the last one is meant.
            let heading = heading.rsplit('#').next().unwrap_or(heading);
            let Some(picture) =
                section(&text, heading).and_then(|section| only_picture(text.get(section)?))
            else {
                continue;
            };
            let found = cx.update(|cx| find_picture_of(&note, &book, &picture, cx));
            if let Some(file) = found.await {
                pictures.insert(link, file);
            }
        }
        pictures
    })
}

/// What stands under a heading, up to the next one that is not smaller. None if no heading is
/// called that, or two are.
fn section(book: &str, heading: &str) -> Option<Range<usize>> {
    let key = |title: &str| {
        title
            .chars()
            .filter(|character| character.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    let blanked = suzuri_note_text::blank_properties(book);
    let mut headings = Vec::new();
    let mut title = None;
    let options = Options::ENABLE_MATH;
    for (event, range) in Parser::new_ext(&blanked, options).into_offset_iter() {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                title = Some(String::new());
                headings.push((level, range, String::new()));
            }
            Event::Text(text) | Event::Code(text) | Event::InlineMath(text) => {
                if let Some(title) = &mut title {
                    title.push_str(&text);
                }
            }
            Event::End(TagEnd::Heading(_)) => {
                if let (Some(title), Some(last)) = (title.take(), headings.last_mut()) {
                    last.2 = key(&title);
                }
            }
            _ => {}
        }
    }
    let wanted = key(heading);
    let mut named = headings
        .iter()
        .enumerate()
        .filter(|(_, (_, _, title))| !wanted.is_empty() && *title == wanted);
    let (index, (level, range, _)) = named.next().filter(|_| named.next().is_none())?;
    let end = headings[index + 1..]
        .iter()
        .find(|(next, _, _)| next <= level)
        .map_or(book.len(), |(_, next, _)| next.start);
    Some(range.end..end)
}

#[cfg(test)]
mod tests {
    use suzuri_note_text::awkward::{AwkwardNote, ExpectKind, awkward_notes};

    use super::section;

    /// Known failing `(note_name, tool_name, reason)` cells for `stand_book`.
    /// Every entry must fail and every failing cell must be listed here.
    const KNOWN: &[(&str, &str, &str)] = &[(
        "14-comments-obsidian-and-html",
        "stand_book",
        "book::section does not strip Obsidian %% comments, so it matches Hidden Obsidian Heading.",
    )];

    const FAKE_HEADINGS: &[&str] = &[
        "Fake Heading",
        "Fake Heading Inside",
        "Fake Inside Quote",
        "comment in code",
        "Hidden Obsidian Heading",
        "Hidden Html Heading",
        "fake heading",
    ];

    fn check_stand_book(note: &AwkwardNote) -> Option<String> {
        let mut issues = Vec::new();
        for expect in &note.expected {
            match expect.kind {
                ExpectKind::Heading => {
                    if section(note.text, &expect.text).is_none() {
                        issues.push(format!("missing real heading {:?}", expect.text));
                    }
                }
                // `section` only resolves heading titles.
                ExpectKind::Formula
                | ExpectKind::Question
                | ExpectKind::Step
                | ExpectKind::AnswerHidden
                | ExpectKind::Link
                | ExpectKind::Words
                | ExpectKind::OutgoingAbsent
                | ExpectKind::OutgoingPresent
                | ExpectKind::LookupAbsent => {}
            }
        }
        for fake in FAKE_HEADINGS {
            if note.text.contains(fake) && section(note.text, fake).is_some() {
                issues.push(format!("returned Some for fake heading {fake:?}"));
            }
        }
        (!issues.is_empty()).then(|| issues.join("; "))
    }

    #[test]
    fn text_between_two_rules_shows_in_formula_book() {
        let book = "---\ntitle: Book\n# Ignored\n---\n\n# Intro\n\n---\n## Hooke\n\n![[hooke.png]]\n\n---\n";
        assert_eq!(section(book, "Ignored"), None);
        let range = section(book, "Hooke").expect("heading between two rules must be found");
        assert!(book[range].contains("![[hooke.png]]"));
    }

    #[test]
    fn readers_stand_book() {
        let notes = awkward_notes();
        let mut unexpected_red = Vec::new();
        let mut unexpectedly_green = Vec::new();

        for note in &notes {
            let known = KNOWN
                .iter()
                .find(|(n, t, _)| *n == note.name && *t == "stand_book");
            match (check_stand_book(note), known) {
                (None, None) | (Some(_), Some(_)) => {}
                (Some(reason), None) => {
                    unexpected_red.push(format!("({}, stand_book): {reason}", note.name));
                }
                (None, Some((_, _, why))) => unexpectedly_green.push(format!(
                    "({}, stand_book): KNOWN cell is now green — remove from KNOWN ({why})",
                    note.name
                )),
            }
        }

        assert!(
            unexpected_red.is_empty() && unexpectedly_green.is_empty(),
            "tool stand_book table mismatch:\nRED (not in KNOWN):\n{}\nGREEN (still in KNOWN):\n{}",
            unexpected_red.join("\n"),
            unexpectedly_green.join("\n")
        );
    }
}
