//! Whether a rename goes ahead: what is refused, what the reader is asked first, and what is
//! written afterwards. Nothing here reads or writes.

use std::path::{Path, PathBuf};

use crate::{ListFate, Refusal, Renaming, edited, is_markdown};

/// A note that may link to what gets another name.
pub struct Held {
    pub path: PathBuf,
    /// The words of the file.
    pub saved: String,
    /// The words of its page, if it is open and has others.
    pub unsaved: Option<String>,
    /// The file was changed somewhere else too.
    pub is_in_conflict: bool,
}

/// A study list, and the note that reads it.
pub struct HeldList {
    pub path: PathBuf,
    pub note: PathBuf,
    pub text: String,
}

/// One file to write once the move is made.
#[derive(Debug, PartialEq)]
pub struct Write {
    /// Where the file is after the move.
    pub path: PathBuf,
    /// Nothing is written over other words than these.
    pub before: String,
    pub after: String,
}

#[derive(Debug, Default, PartialEq)]
pub struct Decision {
    /// The notes that have to be saved first, if the reader agrees.
    pub unsaved: Vec<PathBuf>,
    /// What may be lost, each as a sentence that the reader agrees to or not.
    pub warnings: Vec<String>,
    /// The note that gets the new name comes last.
    pub writes: Vec<Write>,
}

/// Where the Line finds the entries of a study list in a note.
pub type Places<'a> = dyn Fn(&str, &str) -> Vec<(usize, Option<usize>)> + 'a;

/// The name a reader knows a file by.
pub fn known_as(path: &Path) -> String {
    let name = path.file_stem().or_else(|| path.file_name());
    name.unwrap_or_default().to_string_lossy().into_owned()
}

/// What the Line reads of a note: the words of its page, saved or not.
pub fn shown_words(note: &Held) -> &str {
    note.unsaved.as_ref().unwrap_or(&note.saved)
}

/// Why the new name cannot be taken, apart from what links say about it. Signs that no link
/// carries hold up only a note that takes such a name. What else a name would lose shows when the
/// new text is read again.
fn refused_name(renaming: &Renaming) -> Option<String> {
    let signs = ['[', ']', '|', '#', '^'];
    renaming.moves().iter().find_map(|moved| {
        let name = moved.to.file_name()?;
        if moved.from.file_name() == Some(name) || !is_markdown(&moved.to) {
            return None;
        }
        let name = name.to_string_lossy();
        let sign = name.chars().find(|character| signs.contains(character))?;
        Some(format!(
            "A link cannot name a note with “{sign}” in its name."
        ))
    })
}

/// The error is the one sentence that says why nothing is renamed.
pub fn decide(
    renaming: &Renaming,
    notes: &[Held],
    lists: &[HeldList],
    boards: &[(PathBuf, String)],
    list_fate: &ListFate,
    places: &Places,
) -> Result<Decision, String> {
    if let Some(refusal) = refused_name(renaming) {
        return Err(refusal);
    }
    let require_opened = |path: &Path| {
        if renaming.is_opened(path) {
            Ok(())
        } else {
            Err(format!(
                "“{}” is outside the opened folder.",
                known_as(path)
            ))
        }
    };
    for moved in renaming.moves() {
        require_opened(&moved.from)?;
        require_opened(&moved.to)?;
    }
    let mut decision = Decision::default();
    match list_fate {
        ListFate::Taken(list) => {
            let name = list.file_name().unwrap_or_default().to_string_lossy();
            return Err(format!("“{name}” already exists."));
        }
        ListFate::Adopts(list) => {
            let name = list.file_name().unwrap_or_default().to_string_lossy();
            decision
                .warnings
                .push(format!("The note would read the study list “{name}”."));
        }
        ListFate::Moves { from, to } => {
            require_opened(from)?;
            require_opened(to)?;
        }
        ListFate::Nothing | ListFate::Stays { .. } => {}
    }

    let no_way = |refusal: Refusal, path: &Path| match refusal {
        Refusal::Link(link) => format!(
            "No way of writing the link “{link}” in “{}” would keep it.",
            known_as(path)
        ),
        Refusal::OtherBook(book, other) => format!(
            "“{}” would look up its formulas in “{}” instead of “{}”.",
            known_as(path),
            known_as(&other),
            known_as(&book)
        ),
    };
    let mut moved_writes = Vec::new();
    let mut edits_by_note = Vec::new();
    for note in notes {
        renaming
            .near_book(shown_words(note), &note.path)
            .map_err(|refusal| no_way(refusal, &note.path))?;
        let edits = renaming
            .note(&note.saved, &note.path)
            .map_err(|refusal| no_way(refusal, &note.path))?;
        let unsaved_edits = note
            .unsaved
            .as_ref()
            .map(|text| renaming.note(text, &note.path))
            .transpose()
            .map_err(|refusal| no_way(refusal, &note.path))?;
        let has_to_change =
            !edits.is_empty() || unsaved_edits.is_some_and(|edits| !edits.is_empty());
        if has_to_change && note.unsaved.is_some() {
            if note.is_in_conflict {
                return Err(format!(
                    "Settle “{}” first, then rename.",
                    known_as(&note.path)
                ));
            }
            decision.unsaved.push(note.path.clone());
        }
        if !edits.is_empty() {
            let path = renaming.after(&note.path);
            let write = Write {
                after: edited(&note.saved, &edits),
                before: note.saved.clone(),
                path,
            };
            if write.path == note.path {
                decision.writes.push(write);
            } else {
                moved_writes.push(write);
            }
        }
        edits_by_note.push((note, edits));
    }

    for list in lists {
        let Some((note, edits)) = edits_by_note
            .iter()
            .find(|(note, _)| note.path == list.note)
        else {
            continue;
        };
        let path = match list_fate {
            ListFate::Moves { from, to } if *from == list.path => to.clone(),
            ListFate::Stays { .. } => list.path.clone(),
            _ => renaming.after(&list.path),
        };
        // Two notes can read one list. It is written once, with what both ask for.
        let earlier = decision.writes.iter().position(|write| write.path == path);
        let text = earlier.map_or(&list.text, |index| &decision.writes[index].after);
        let changes = renaming
            .study_list(text, &note.path, &note.saved, edits)
            .map_err(|refusal| no_way(refusal, &list.path))?;
        let new_list = edited(text, &changes);
        let new_note = edited(&note.saved, edits);
        if places(&note.saved, text) != places(&new_note, &new_list) {
            return Err(format!(
                "An entry of the study list of “{}” would move to another line.",
                known_as(&note.path)
            ));
        }
        if let Some(index) = earlier {
            decision.writes[index].after = new_list;
        } else if !changes.is_empty() {
            decision.writes.push(Write {
                path,
                before: list.text.clone(),
                after: new_list,
            });
        }
    }

    for (path, text) in boards {
        let (changes, breaks_words) = renaming
            .board(text, path)
            .map_err(|refusal| no_way(refusal, path))?;
        if breaks_words {
            decision.warnings.push(format!(
                "A link in a card of the board “{}” may stop working.",
                known_as(path)
            ));
        }
        if !changes.is_empty() {
            decision.writes.push(Write {
                path: renaming.after(path),
                before: text.clone(),
                after: edited(text, &changes),
            });
        }
    }

    for ((book, other), notes) in renaming.book_changes() {
        let (who, its) = match &notes[..] {
            [note] => (format!("“{}”", known_as(note)), "its"),
            notes => (format!("{} notes", notes.len()), "their"),
        };
        let book = known_as(&book);
        let sentence = match other {
            Some(other) => format!(
                "{who} would look up {its} formulas in “{}” instead of “{book}”.",
                known_as(&other)
            ),
            None => format!("{who} would no longer find {its} formulas in “{book}”."),
        };
        decision.warnings.push(sentence);
    }

    // As long as anything is left to write, the moved note is the file it was.
    decision.writes.extend(moved_writes);

    let writes = decision.writes.iter().map(|write| &write.path);
    for path in writes.chain(&decision.unsaved) {
        if !renaming.is_opened(path) {
            return Err(format!(
                "“{}”, outside the opened folder, links to it.",
                known_as(path)
            ));
        }
    }
    Ok(decision)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rename::tests::renaming;

    const PATHS: &[&str] = &["Old.md", "Reader.md"];

    fn held(path: &str, saved: &str, unsaved: Option<&str>) -> Held {
        Held {
            path: Path::new("/v").join(path),
            saved: saved.to_string(),
            unsaved: unsaved.map(str::to_string),
            is_in_conflict: false,
        }
    }

    fn decided(notes: &[Held], to: &str, fate: &ListFate) -> Result<Decision, String> {
        let renaming = renaming(PATHS, &["/v"], "Old.md", to);
        decide(&renaming, notes, &[], &[], fate, &|_, _| Vec::new())
    }

    #[test]
    fn unsaved_words_are_asked_about_only_when_a_link_is_in_them_or_under_them() {
        let reader = PathBuf::from("/v/Reader.md");
        for (saved, unsaved, is_asked) in [
            ("[[Old]]", None, false),
            ("[[Old]]", Some("[[Old]] and more"), true),
            // The unsaved words add the only link, or take it away.
            ("none", Some("[[Old]]"), true),
            ("[[Old]]", Some("none"), true),
            ("none", Some("other words"), false),
        ] {
            let mut note = held("Reader.md", saved, unsaved);
            let decision = decided(std::slice::from_ref(&note), "New.md", &ListFate::Nothing);
            let asked = decision.map(|decision| decision.unsaved);
            let wanted = is_asked.then(|| reader.clone()).into_iter().collect();
            assert_eq!(asked, Ok(wanted), "{saved:?} {unsaved:?}");

            note.is_in_conflict = unsaved.is_some();
            let settle = decided(&[note], "New.md", &ListFate::Nothing).err();
            let wanted = (is_asked).then(|| "Settle “Reader” first, then rename.".to_string());
            assert_eq!(settle, wanted, "in conflict: {saved:?} {unsaved:?}");
        }
    }

    #[test]
    fn a_direct_picture_path_requires_permission_to_change_the_reader() {
        let paths = &["R.md", "in/old/Flow/pic.png"];
        let reader = held(
            "R.md",
            "![[Flow/pic.png]]",
            Some("Draft\n![[Flow/pic.png]]"),
        );
        let plan = |root: &str, to: &str| {
            let moved = renaming(paths, &[root], "in/old", to);
            decide(
                &moved,
                std::slice::from_ref(&reader),
                &[],
                &[],
                &ListFate::Nothing,
                &|_, _| Vec::new(),
            )
        };
        let asked = plan("/v", "in/new").unwrap();
        assert_eq!(asked.unsaved, std::slice::from_ref(&reader.path));
        assert_eq!(asked.writes[0].after, "![[in/new/Flow/pic.png]]");
        assert_eq!(
            plan("/v/in", "in/new"),
            Err("“R”, outside the opened folder, links to it.".into())
        );
        for root in ["/v", "/v/in"] {
            assert_eq!(plan(root, "in/C#"), Ok(Decision::default()));
        }
    }

    #[test]
    fn the_moved_note_is_written_last() {
        let notes = [
            held("Old.md", "I am [[Old]].", None),
            held("Reader.md", "[[Old]]", None),
        ];
        let written = decided(&notes, "New.md", &ListFate::Nothing)
            .map(|decision| decision.writes)
            .unwrap_or_default();
        let paths = written.iter().map(|write| &write.path).collect::<Vec<_>>();
        assert_eq!(paths, [Path::new("/v/Reader.md"), Path::new("/v/New.md")]);
        assert_eq!(written[1].after, "I am [[New]].");
    }

    #[test]
    fn what_cannot_be_kept_is_refused_and_what_may_be_lost_is_asked() {
        let notes = [held("Reader.md", "[[Old]]", None)];
        let sign = decided(&notes, "New#1.md", &ListFate::Nothing);
        assert_eq!(
            sign,
            Err("A link cannot name a note with “#” in its name.".into())
        );
        let taken = decided(&notes, "New.md", &ListFate::Taken("/v/New.study".into()));
        assert_eq!(taken, Err("“New.study” already exists.".into()));
        let adopts = decided(&notes, "New.md", &ListFate::Adopts("/v/New.study".into()));
        assert_eq!(
            adopts.map(|decision| decision.warnings),
            Ok(vec![
                "The note would read the study list “New.study”.".into()
            ])
        );

        let outside = renaming(&["in/Old.md", "R.md"], &["/v/in"], "in/Old.md", "in/New.md");
        let notes = [held("R.md", "[[Old]]", None)];
        let refused = decide(&outside, &notes, &[], &[], &ListFate::Nothing, &|_, _| {
            Vec::new()
        });
        assert_eq!(
            refused,
            Err("“R”, outside the opened folder, links to it.".into())
        );
    }

    #[test]
    fn a_rename_that_would_lose_a_formula_book_is_asked_about() {
        let paths = &["Formula book.md", "R.md"];
        let books = renaming(paths, &["/v"], "Formula book.md", "Heat.md");
        for text in ["[[Formula book#Heat]]", "$a = b$"] {
            let notes = [held("R.md", text, None)];
            let decided = decide(&books, &notes, &[], &[], &ListFate::Nothing, &|_, _| {
                Vec::new()
            });
            let sentence = "“R” would no longer find its formulas in “Formula book”.";
            let asked = decided.map(|decision| decision.warnings);
            assert_eq!(asked, Ok(vec![sentence.to_string()]), "{text}");
        }
    }

    /// Only a note's own new name has to be one that links can carry. What a link would lose by
    /// another name shows when the new text is read again.
    #[test]
    fn signs_that_no_link_carries_hold_up_only_a_note_that_takes_them() {
        let paths = &[
            "slug.tsx",
            "[id].tsx",
            "app",
            "C# basics.md",
            "pic [1].png",
            "A.md",
        ];
        for (from, to, is_refused) in [
            ("slug.tsx", "[slug].tsx", false),
            ("[id].tsx", "sub/[id].tsx", false),
            ("app", "[app]", false),
            ("C# basics.md", "sub/C# basics.md", false),
            ("pic [1].png", "sub/pic [1].png", false),
            ("A.md", "A#b.md", true),
        ] {
            let renaming = renaming(paths, &["/v"], from, to);
            let decision = decide(&renaming, &[], &[], &[], &ListFate::Nothing, &|_, _| {
                Vec::new()
            });
            assert_eq!(
                decision.is_err(),
                is_refused,
                "{from} to {to}: {decision:?}"
            );
        }
    }

    #[test]
    fn only_a_list_that_needs_new_words_can_hold_up_a_rename() {
        let paths = ["in/Old.md", "R.md", "R.study"];
        let reader = held("R.md", "Read this.", None);
        let plan = |root: &str, text: &str| {
            let moved = renaming(&paths, &[root], "in/Old.md", "in/New.md");
            let list = HeldList {
                path: "/v/R.study".into(),
                note: reader.path.clone(),
                text: text.into(),
            };
            decide(
                &moved,
                std::slice::from_ref(&reader),
                &[list],
                &[],
                &ListFate::Nothing,
                &|_, _| Vec::new(),
            )
        };
        let text = r#"{"book":"[[Old]]"}"#;
        let inside = plan("/v", text).unwrap();
        assert_eq!(inside.writes[0].after, r#"{"book":"[[New]]"}"#);
        assert!(plan("/v/in", text).is_err());
        assert_eq!(plan("/v/in", "{}"), Ok(Decision::default()));
    }

    #[test]
    fn moves_and_list_sidecars_stay_inside_the_opened_folders() {
        let plan = |roots: &[&str], to: &str, fate: &ListFate| {
            let moved = renaming(&["one/Old.md"], roots, "one/Old.md", to);
            decide(&moved, &[], &[], &[], fate, &|_, _| Vec::new())
        };
        assert_eq!(
            plan(&["/v/one", "/v/two"], "two/New.md", &ListFate::Nothing),
            Ok(Decision::default())
        );
        assert!(plan(&["/v/one"], "two/New.md", &ListFate::Nothing).is_err());
        assert!(plan(&["/v/two"], "two/New.md", &ListFate::Nothing).is_err());

        let between_roots = ListFate::Moves {
            from: "/v/one/Old.study".into(),
            to: "/v/two/New.study".into(),
        };
        assert_eq!(
            plan(&["/v/one", "/v/two"], "two/New.md", &between_roots),
            Ok(Decision::default())
        );
        for (from, to) in [
            ("/v/outside/Old.study", "/v/one/New.study"),
            ("/v/one/Old.study", "/v/outside/New.study"),
        ] {
            let fate = ListFate::Moves {
                from: from.into(),
                to: to.into(),
            };
            assert!(
                plan(&["/v/one"], "one/New.md", &fate).is_err(),
                "{from} to {to}"
            );
        }
    }

    /// `at` finds the first line that holds its words.
    #[test]
    fn a_study_entry_that_would_move_to_another_line_is_refused() {
        let renaming = renaming(PATHS, &["/v"], "Old.md", "Oldark.md");
        let places = |note: &str, list: &str| {
            let words = list.split('"').nth(3).unwrap_or_default();
            let line = note.lines().position(|line| line.contains(words));
            line.map(|line| (line, None)).into_iter().collect()
        };
        let notes = [held("Reader.md", "Use [[Old]]\nUse [[Oldark]]", None)];
        let lists = [HeldList {
            path: "/v/Reader.study".into(),
            note: "/v/Reader.md".into(),
            text: r#"{"at": "Use [[Oldark"}"#.into(),
        }];
        let refused = decide(&renaming, &notes, &lists, &[], &ListFate::Nothing, &places);
        assert_eq!(
            refused,
            Err("An entry of the study list of “Reader” would move to another line.".into())
        );
    }
}
