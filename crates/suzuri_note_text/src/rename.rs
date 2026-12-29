//! What a rename has to write so that every link that leads somewhere leads to the same file
//! afterwards. Nothing here reads or writes: the files are given as they are.

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    path::{Component, Path, PathBuf},
};

use util::paths::normalize_path;

use crate::{
    Destination, Files, Written, destinations, is_note_ending, name_key, named_by_line,
    study_file_for,
};

/// A file or folder that gets another path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Move {
    pub from: PathBuf,
    pub to: PathBuf,
}

/// The path that `path` has after `moves`.
pub fn after_moves(moves: &[Move], path: &Path) -> PathBuf {
    moves
        .iter()
        .find_map(|moved| {
            let rest = path.strip_prefix(&moved.from).ok()?;
            let parts = moved.to.components().chain(rest.components());
            Some(parts.collect())
        })
        .unwrap_or_else(|| path.to_path_buf())
}

/// The bytes to put in place of other bytes of a text, from the start of it to the end.
pub type Edits = Vec<(Range<usize>, String)>;

pub fn edited(text: &str, edits: &Edits) -> String {
    let mut new = text.to_string();
    for (range, replacement) in edits.iter().rev() {
        new.replace_range(range.clone(), replacement);
    }
    new
}

/// The files before and after the moves, and what a link can find in them.
pub struct Renaming<'a> {
    moves: Vec<Move>,
    /// The opened folders.
    roots: Vec<PathBuf>,
    /// The folder under which names are looked up.
    searched: PathBuf,
    before: World,
    after: World,
    /// Whether there is a file at a path outside the searched folder.
    outside: &'a dyn Fn(&Path) -> bool,
}

struct World {
    files: Files,
    present: HashSet<PathBuf>,
    /// The files that are links, and what each leads to.
    links: HashMap<PathBuf, PathBuf>,
}

impl World {
    fn new(files: Files, links: HashMap<PathBuf, PathBuf>) -> Self {
        let notes = files.notes.iter().map(|(_, full)| full);
        let present = notes
            .chain(files.named.values().flatten())
            .cloned()
            .collect();
        Self {
            files,
            present,
            links,
        }
    }
}

/// The notes and names of `files` once `moves` are made.
fn moved_files(files: &Files, moves: &[Move], roots: &[PathBuf], searched: &Path) -> Files {
    let mut notes = files
        .notes
        .iter()
        .filter_map(|(_, full)| {
            let full = after_moves(moves, full);
            let (root, inside) = roots
                .iter()
                .enumerate()
                .find_map(|(index, root)| Some((index, full.strip_prefix(root).ok()?)))?;
            Some((root, slashed(inside), full))
        })
        .collect::<Vec<_>>();
    // In the order in which a folder is listed: part by part.
    notes.sort_by(|(left_root, left, _), (right_root, right, _)| {
        (left_root, Path::new(left)).cmp(&(right_root, Path::new(right)))
    });
    let mut named: HashMap<String, Vec<PathBuf>> = HashMap::new();
    for full in files.named.values().flatten() {
        let full = after_moves(moves, full);
        // A search by name does not look into hidden folders.
        let is_hidden = full.strip_prefix(searched).is_ok_and(|inside| {
            let folders = inside.parent().into_iter().flat_map(Path::components);
            folders
                .into_iter()
                .any(|folder| folder.as_os_str().to_string_lossy().starts_with('.'))
        });
        if let Some(name) = full.file_name().filter(|_| !is_hidden) {
            let name = name_key(&name.to_string_lossy());
            named.entry(name).or_default().push(full);
        }
    }
    Files {
        notes: notes
            .into_iter()
            .map(|(_, inside, full)| (inside, full))
            .collect(),
        named,
    }
}

fn slashed(path: &Path) -> String {
    let parts = path.components().filter_map(|part| match part {
        Component::Normal(part) => Some(part.to_string_lossy()),
        _ => None,
    });
    parts.collect::<Vec<_>>().join("/")
}

/// The way from `folder` to `file`, as a link spells it.
fn way_from(folder: &Path, file: &Path) -> String {
    let shared = folder
        .components()
        .zip(file.components())
        .take_while(|(left, right)| left == right)
        .count();
    let up = folder.components().skip(shared).map(|_| "..".to_string());
    let down = file
        .components()
        .skip(shared)
        .map(|part| part.as_os_str().to_string_lossy().into_owned());
    up.chain(down).collect::<Vec<_>>().join("/")
}

/// Where a link led, by the click and by the Line.
#[derive(PartialEq)]
struct Answers {
    click: Option<PathBuf>,
    line: Option<PathBuf>,
}

/// One link and where it stands, before or after.
struct Link<'a> {
    written: Written,
    /// The Line follows it: it names a place in a note, or is the `book:` of the properties.
    for_line: bool,
    /// Only the Line follows it.
    only_line: bool,
    target: &'a str,
}

impl World {
    fn answers(
        &self,
        link: &Link,
        note: &Path,
        outside: &dyn Fn(&Path) -> bool,
        searched: &Path,
    ) -> Answers {
        let folder = note.parent();
        let there = |path: &Path| {
            let path = normalize_path(path);
            if path.starts_with(searched) {
                let real = self.links.get(&path).unwrap_or(&path);
                self.present.contains(&path).then(|| real.clone())
            } else {
                outside(&path).then_some(path)
            }
        };
        let click = (!link.only_line)
            .then(|| self.files.follow(link.target, link.written, folder, &there))
            .flatten();
        let line = link
            .for_line
            .then(|| {
                let notes = self.files.notes.iter().map(|(_, full)| full);
                named_by_line(link.target, note, notes, |full| full.as_path()).cloned()
            })
            .flatten();
        Answers { click, line }
    }
}

impl<'a> Renaming<'a> {
    /// `files` are those that links can find now, with `searched` the folder they are looked up in
    /// and `roots` the opened folders.
    pub fn new(
        files: Files,
        links: HashMap<PathBuf, PathBuf>,
        moves: Vec<Move>,
        roots: Vec<PathBuf>,
        searched: PathBuf,
        outside: &'a dyn Fn(&Path) -> bool,
    ) -> Self {
        let after = moved_files(&files, &moves, &roots, &searched);
        // A link that stays while its file goes leads nowhere.
        let links_after = links
            .iter()
            .filter(|(link, real)| {
                after_moves(&moves, real) == **real || after_moves(&moves, link) != **link
            })
            .map(|(link, real)| (after_moves(&moves, link), after_moves(&moves, real)))
            .collect();
        let dangling = links
            .iter()
            .filter(|(link, real)| {
                after_moves(&moves, real) != **real && after_moves(&moves, link) == **link
            })
            .map(|(link, _)| link.clone())
            .collect::<Vec<_>>();
        let mut after = World::new(after, links_after);
        for link in dangling {
            after.present.remove(&link);
            after.files.notes.retain(|(_, full)| *full != link);
        }
        Self {
            before: World::new(files, links),
            after,
            moves,
            roots,
            searched,
            outside,
        }
    }

    pub fn moves(&self) -> &[Move] {
        &self.moves
    }

    /// Where the file at `path` is after the moves.
    pub fn after(&self, path: &Path) -> PathBuf {
        after_moves(&self.moves, path)
    }

    /// Whether the file is in one of the opened folders.
    pub fn is_opened(&self, path: &Path) -> bool {
        self.roots.iter().any(|root| path.starts_with(root))
    }

    /// The edits that keep every link of the note at `path` (as it is now) leading where it led.
    /// The error is the link for which no spelling does that.
    pub fn note(&self, text: &str, path: &Path) -> Result<Edits, String> {
        let path_after = after_moves(&self.moves, path);
        let found = destinations(text);
        let mut edits = Edits::new();
        let mut expected = Vec::new();
        for destination in &found {
            let target = destination.target(text);
            let new = self.respelled(text, destination, &target, path, &path_after)?;
            expected.push(new.as_ref().map_or(target, |(target, _)| target.clone()));
            if let Some((_, written)) = new {
                edits.push((destination.range.clone(), written));
            }
        }
        // Read the new text again: it has to say what was meant.
        let new = edited(text, &edits);
        let read = destinations(&new)
            .iter()
            .map(|destination| destination.target(&new))
            .collect::<Vec<_>>();
        if read != expected {
            return Err(expected.join(", "));
        }
        Ok(edits)
    }

    /// The new name that a link needs, and how to write it. None if it can stay.
    fn respelled(
        &self,
        text: &str,
        destination: &Destination,
        target: &str,
        path: &Path,
        path_after: &Path,
    ) -> Result<Option<(String, String)>, String> {
        let before_it = text[..destination.range.start].trim_end_matches([' ', '"', '\'', '[']);
        let is_book = destination.written == Written::Property
            && before_it
                .rsplit(['\n', '\r'])
                .next()
                .is_some_and(|line| line.trim_start().to_lowercase().starts_with("book"));
        let has_part = text[destination.range.end..].trim_start().starts_with('#');
        let answers = |world: &World, note: &Path, target: &str| {
            let link = Link {
                written: destination.written,
                for_line: has_part || is_book,
                only_line: is_book,
                target,
            };
            world.answers(&link, note, self.outside, &self.searched)
        };
        let before = answers(&self.before, path, target);
        let moved =
            |file: &Option<PathBuf>| file.as_deref().map(|file| after_moves(&self.moves, file));
        let wanted = Answers {
            click: moved(&before.click),
            line: moved(&before.line),
        };
        // What led nowhere may lead anywhere.
        let keeps = |target: &str| {
            let after = answers(&self.after, path_after, target);
            (wanted.click.is_none() || after.click == wanted.click)
                && (wanted.line.is_none() || after.line == wanted.line)
        };
        if keeps(target) {
            return Ok(None);
        }
        let file = wanted.click.as_deref().or(wanted.line.as_deref());
        let file = file.ok_or_else(|| target.to_string())?;
        let angled = text[..destination.range.start].ends_with('<');
        self.spellings(target, destination.written, file, path_after)
            .into_iter()
            .find(|spelling| keeps(spelling))
            .map(|spelling| {
                let written = match destination.written {
                    Written::Address if !angled => encoded(&spelling),
                    _ => spelling.clone(),
                };
                Some((spelling, written))
            })
            .ok_or_else(|| target.to_string())
    }

    /// The ways to name `file`, the one most like the old one first.
    fn spellings(&self, old: &str, written: Written, file: &Path, note: &Path) -> Vec<String> {
        let ending = file.extension().map(|ending| ending.to_string_lossy());
        let spells_ending = ending.as_ref().is_some_and(|ending| {
            let dotted = format!(".{}", ending.to_lowercase());
            old.to_lowercase().ends_with(&dotted)
        }) || Path::new(old)
            .extension()
            .and_then(|ending| ending.to_str())
            .is_some_and(is_note_ending);
        let drop_ending = |mut path: String| {
            if !spells_ending
                && let Some(ending) = &ending
                && is_note_ending(ending)
            {
                path.truncate(path.len() - ending.len() - 1);
            }
            path
        };
        let name = file
            .file_name()
            .map(|name| drop_ending(name.to_string_lossy().into_owned()));
        let inside = |folder: &Path| Some(drop_ending(slashed(file.strip_prefix(folder).ok()?)));
        let in_root = self.roots.iter().find_map(|root| inside(root));
        let in_searched = inside(&self.searched);
        let from_note = note.parent().map(|folder| {
            let way = drop_ending(way_from(folder, file));
            if old.starts_with("./") && !way.starts_with("../") {
                format!("./{way}")
            } else {
                way
            }
        });
        let has_folder = old.contains('/');
        let spellings = match written {
            _ if Path::new(old).is_absolute() => vec![Some(file.to_string_lossy().into_owned())],
            Written::Address if old.starts_with('.') => vec![from_note, name, in_root],
            Written::Address if has_folder => vec![from_note, in_root, in_searched, name],
            Written::Address => vec![name, from_note, in_root, in_searched],
            _ if has_folder => vec![in_root, in_searched, name],
            _ => vec![name, in_root, in_searched],
        };
        spellings.into_iter().flatten().collect()
    }

    /// The edits of a Canvas board: the files of its cards, which are named from the board's
    /// folder. The second value says that a link in the words of a card would stop leading there.
    pub fn board(&self, json: &str, path: &Path) -> Result<(Edits, bool), String> {
        let folder = |board: &Path| {
            let root = self.roots.iter().find(|root| board.starts_with(root));
            root.map(PathBuf::as_path)
                .or_else(|| board.parent())
                .map(Path::to_path_buf)
        };
        let path_after = after_moves(&self.moves, path);
        let (Some(folder), Some(folder_after)) = (folder(path), folder(&path_after)) else {
            return Ok((Edits::new(), false));
        };
        let mut edits = Edits::new();
        let mut breaks_words = false;
        for value in json_strings(json) {
            if value.key == "file" {
                let file = normalize_path(&folder.join(&value.says));
                if !self.before.present.contains(&file) {
                    continue;
                }
                let wanted = after_moves(&self.moves, &file);
                if normalize_path(&folder_after.join(&value.says)) == wanted {
                    continue;
                }
                let new = wanted
                    .strip_prefix(&folder_after)
                    .map_err(|_| value.says.clone())?;
                edits.push((value.range, json_string(&slashed(new))));
            } else if value.key == "text" {
                let card = self.note(&value.says, path);
                breaks_words |= !card.is_ok_and(|edits| edits.is_empty());
            }
        }
        Ok((edits, breaks_words))
    }

    /// The edits of a note's study list: its links, and the words of the note that it finds its
    /// lines by, where the note's `edits` change them.
    pub fn study_list(
        &self,
        list: &str,
        note_path: &Path,
        note: &str,
        edits: &Edits,
    ) -> Result<Edits, String> {
        let mut changes = Edits::new();
        for value in json_strings(list) {
            let new = match value.key.as_str() {
                key @ ("book" | "sheet") => {
                    // The same rules as for the property of that name.
                    let text = format!("---\n{key}: {}\n---\n", value.says);
                    let edited_text = edited(&text, &self.note(&text, note_path)?);
                    let start = "---\n: ".len() + key.len();
                    edited_text[start..edited_text.len() - "\n---\n".len()].to_string()
                }
                "at" | "question" => {
                    let mut words = value.says.clone();
                    for (range, new) in edits {
                        for opening in ["[[", "](", "](<"] {
                            let old = format!("{opening}{}", &note[range.clone()]);
                            words = renamed_in(&words, &old, &format!("{opening}{new}"));
                        }
                    }
                    words
                }
                _ => continue,
            };
            if new != value.says {
                changes.push((value.range, json_string(&new)));
            }
        }
        Ok(changes)
    }
}

/// `words` with `new` wherever they name `old` in full, or break off right after it. `[[Older]]`
/// does not name `[[Old`.
fn renamed_in(words: &str, old: &str, new: &str) -> String {
    let mut pieces = words.split(old);
    let mut renamed = pieces.next().unwrap_or_default().to_string();
    for piece in pieces {
        let next = piece.chars().next();
        let is_whole = next.is_none_or(|next| {
            "]|#)>\\".contains(next) || (old.starts_with(']') && next.is_whitespace())
        });
        renamed.push_str(if is_whole { new } else { old });
        renamed.push_str(piece);
    }
    renamed
}

/// An address as Markdown can hold it.
fn encoded(path: &str) -> String {
    let mut encoded = String::with_capacity(path.len());
    for character in path.chars() {
        match character {
            ' ' | '%' | '(' | ')' | '<' | '>' | '#' | '\\' => {
                encoded.push_str(&format!("%{:02X}", u32::from(character)));
            }
            _ => encoded.push(character),
        }
    }
    encoded
}

/// A string value of JSON, with its key.
struct JsonString {
    key: String,
    /// Where it stands, with its quotes.
    range: Range<usize>,
    says: String,
}

fn json_string(says: &str) -> String {
    serde_json::Value::from(says).to_string()
}

/// The strings that stand behind a key, in a text of JSON. Only they are written over, so that the
/// rest of the file stays as it is.
fn json_strings(json: &str) -> Vec<JsonString> {
    let mut found = Vec::new();
    let mut key = None;
    let mut from = 0;
    while let Some(open) = json[from..].find('"') {
        let start = from + open;
        let mut characters = json[start + 1..].char_indices();
        let mut end = None;
        while let Some((index, character)) = characters.next() {
            match character {
                '\\' => {
                    characters.next();
                }
                '"' => {
                    end = Some(start + 1 + index + 1);
                    break;
                }
                _ => {}
            }
        }
        let Some(end) = end else {
            break;
        };
        from = end;
        let Ok(says) = serde_json::from_str::<String>(&json[start..end]) else {
            continue;
        };
        if json[end..].trim_start().starts_with(':') {
            key = Some(says);
        } else if let Some(key) = key.take()
            && json[..start].trim_end().ends_with(':')
        {
            found.push(JsonString {
                key,
                range: start..end,
                says,
            });
        }
    }
    found
}

/// What becomes of the study list when a note gets another name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListFate {
    /// There is none to move and none in the way.
    Nothing,
    Moves {
        from: PathBuf,
        to: PathBuf,
    },
    /// Another note of the same name reads it too, so it stays.
    Stays {
        list: PathBuf,
        with: PathBuf,
    },
    /// The note brings a list and another one has the new name.
    Taken(PathBuf),
    /// The note brings none and would read the one that is there.
    Adopts(PathBuf),
}

/// `is_file` says whether there is a file of exactly this spelling.
pub fn list_fate(from: &Path, to: &Path, is_file: &dyn Fn(&Path) -> bool) -> ListFate {
    let (Some(old), Some(new)) = (study_file_for(from), study_file_for(to)) else {
        return ListFate::Nothing;
    };
    if old == new {
        return ListFate::Nothing;
    }
    let brings_one = is_file(&old);
    let shares = ["md", "qmd", "markdown"]
        .iter()
        .map(|ending| from.with_extension(ending))
        .find(|other| other != from && is_file(other));
    if brings_one && let Some(with) = shares {
        return ListFate::Stays { list: old, with };
    }
    match (brings_one, is_file(&new)) {
        (true, false) => ListFate::Moves { from: old, to: new },
        (true, true) => ListFate::Taken(new),
        (false, true) => ListFate::Adopts(new),
        (false, false) => ListFate::Nothing,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const NOTHING_ELSEWHERE: &dyn Fn(&Path) -> bool = &|_| false;

    /// The files of `/v` as a click would find them, with `roots` opened.
    fn files(paths: &[&str], roots: &[&str]) -> Files {
        let mut files = Files::default();
        for root in roots {
            let mut inside = paths
                .iter()
                .filter_map(|path| {
                    Path::new("/v")
                        .join(path)
                        .strip_prefix(root)
                        .ok()
                        .map(PathBuf::from)
                })
                .filter(|path| crate::is_markdown(path))
                .collect::<Vec<_>>();
            inside.sort();
            let notes = inside
                .iter()
                .map(|path| (slashed(path), Path::new(root).join(path)));
            files.notes.extend(notes);
        }
        for path in paths {
            let path = Path::new("/v").join(path);
            let name = path
                .file_name()
                .map(|name| name_key(&name.to_string_lossy()));
            files
                .named
                .entry(name.unwrap_or_default())
                .or_default()
                .push(path);
        }
        files
    }

    pub(crate) fn renaming(
        paths: &[&str],
        roots: &[&str],
        from: &str,
        to: &str,
    ) -> Renaming<'static> {
        let moves = vec![Move {
            from: Path::new("/v").join(from),
            to: Path::new("/v").join(to),
        }];
        Renaming::new(
            files(paths, roots),
            HashMap::new(),
            moves,
            roots.iter().map(PathBuf::from).collect(),
            "/v".into(),
            NOTHING_ELSEWHERE,
        )
    }

    fn after(renaming: &Renaming, note: &str, text: &str) -> Result<String, String> {
        let edits = renaming.note(text, &Path::new("/v").join(note))?;
        Ok(edited(text, &edits))
    }

    #[test]
    fn a_link_leads_to_the_same_file_after_a_rename() {
        for (files, from, to, note, text, wanted) in [
            // A link that was not touched would lead to another note.
            (
                &["Old.md", "topic/New.md", "topic/Reader.md"][..],
                "Old.md",
                "New.md",
                "topic/Reader.md",
                "[[New]] [[Old]]",
                "[[topic/New]] [[New]]",
            ),
            (
                &["Old.md", "Reader.md"],
                "Old.md",
                "New name.md",
                "Reader.md",
                "[[Old]] [[old|as]] [[Old#Part]] [a](Old.md) [b](<Old.md>) | [[Old\\|x]] |",
                "[[New name]] [[New name|as]] [[New name#Part]] [a](New%20name.md) [b](<New name.md>) | [[New name\\|x]] |",
            ),
            (
                &["Old.md", "Reader.md"],
                "Old.md",
                "New.md",
                "Reader.md",
                "[[Gone]] `[[Old]]` [w](https://x.org/Old.md)",
                "[[Gone]] `[[Old]]` [w](https://x.org/Old.md)",
            ),
            // The links of a note that moves begin somewhere else.
            (
                &["Lab/A.md", "Home.md", "Work/Home.md"],
                "Lab",
                "Work/Lab",
                "Lab/A.md",
                "[t](../Home.md)",
                "[t](../../Home.md)",
            ),
            // A click takes the root's `Notes`, the Line the one beside: a folder says which.
            (
                &["Heat/Book.md", "Heat/R.md", "Notes.md"],
                "Heat/Book.md",
                "Heat/Notes.md",
                "Heat/R.md",
                "[[Book#Heat]]\n",
                "[[Heat/Notes#Heat]]\n",
            ),
            (
                &["Heat/Book.md", "Heat/R.md", "Notes.md"],
                "Heat/Book.md",
                "Heat/Notes.md",
                "Heat/R.md",
                "---\nbook: Book\n---\n",
                "---\nbook: Notes\n---\n",
            ),
            // The PDF of the same name is not the note.
            (
                &["Ex.md", "Ex.pdf", "R.md"],
                "Ex.md",
                "Done.md",
                "R.md",
                "[[Ex]] ![[Ex.pdf]] [[Ex.pdf#page=2]]",
                "[[Done]] ![[Ex.pdf]] [[Ex.pdf#page=2]]",
            ),
            (
                &["pics/a.png", "R.md"],
                "pics/a.png",
                "pics/b.png",
                "R.md",
                "![[a.png|300]] ![x](pics/a.png)",
                "![[b.png|300]] ![x](pics/b.png)",
            ),
        ] {
            let renaming = renaming(files, &["/v"], from, to);
            assert_eq!(
                after(&renaming, note, text),
                Ok(wanted.to_string()),
                "{from} to {to}: {text}"
            );
        }
    }

    #[test]
    fn a_rename_that_no_spelling_can_keep_is_told() {
        // Of two opened folders, a path cannot say which `New` of the two it means.
        let two = renaming(
            &["a/R.md", "a/New.md", "b/Old.md"],
            &["/v/a", "/v/b"],
            "b/Old.md",
            "b/New.md",
        );
        assert_eq!(after(&two, "a/R.md", "[[Old]]"), Err("Old".into()));
    }

    /// `L.md` is a link to `Old.md`.
    #[test]
    fn a_link_in_the_file_system_is_not_left_to_dangle_under_a_note() {
        let links = HashMap::from([(PathBuf::from("/v/L.md"), PathBuf::from("/v/Old.md"))]);
        let paths = ["L.md", "Old.md", "R.md"];
        let renaming = |from: &str, to: &str| {
            let moves = vec![Move {
                from: Path::new("/v").join(from),
                to: Path::new("/v").join(to),
            }];
            let files = files(&paths, &["/v"]);
            let roots = vec!["/v".into()];
            Renaming::new(
                files,
                links.clone(),
                moves,
                roots,
                "/v".into(),
                NOTHING_ELSEWHERE,
            )
        };
        // Its target goes: what is written `[[L]]` would open nothing.
        let target_moves = renaming("Old.md", "New.md");
        assert_eq!(after(&target_moves, "R.md", "[[L]]"), Err("L".into()));
        // The link itself goes, and its target stays.
        let link_moves = renaming("L.md", "M.md");
        assert_eq!(
            after(&link_moves, "R.md", "[[L]] [[Old]]"),
            Ok("[[M]] [[Old]]".into())
        );
    }

    #[test]
    fn a_board_and_a_study_list_follow() {
        let renaming = renaming(
            &["a/Old.md", "Old.pdf", "a/R.md", "B.canvas"],
            &["/v"],
            "a/Old.md",
            "a/New.md",
        );
        let board =
            r#"{"nodes":[{"type":"file","file":"a/Old.md"},{"type":"text","text":"[[Old]]"}]}"#;
        let (edits, breaks_words) = renaming.board(board, Path::new("/v/B.canvas")).unwrap();
        assert_eq!(
            edited(board, &edits),
            board.replace("\"a/Old.md\"", "\"a/New.md\"")
        );
        assert!(breaks_words);

        let note = "Use [[Old]] here.\n";
        let path = Path::new("/v/a/R.md");
        let edits = renaming.note(note, path).unwrap();
        let list = r#"{"version": 1, "beside": [
  {"at": "Use [[Old]] he", "question": "[[Old]]?", "book": "[[Old#Heat]]", "sheet": "Old.pdf#page=2"}]}"#;
        let changes = renaming.study_list(list, path, note, &edits).unwrap();
        assert_eq!(edited(list, &changes), list.replace("[[Old", "[[New"),);

        // Another link that only begins alike stays.
        let list = r#"{"at": "[[Older]] and [[Old]]"}"#;
        let changes = renaming.study_list(list, path, note, &edits).unwrap();
        assert_eq!(edited(list, &changes), r#"{"at": "[[Older]] and [[New]]"}"#);
    }

    #[test]
    fn a_study_list_that_two_notes_read_stays() {
        let fate = |files: &[&str]| {
            let is_file = |path: &Path| files.iter().any(|file| path == Path::new(file));
            list_fate(Path::new("Old.md"), Path::new("New.md"), &is_file)
        };
        let moves = ListFate::Moves {
            from: "Old.study".into(),
            to: "New.study".into(),
        };
        let stays = ListFate::Stays {
            list: "Old.study".into(),
            with: "Old.qmd".into(),
        };
        assert_eq!(fate(&["Old.md"]), ListFate::Nothing);
        assert_eq!(fate(&["Old.md", "Old.study"]), moves);
        assert_eq!(fate(&["Old.md", "Old.study", "Old.qmd"]), stays);
        assert_eq!(
            fate(&["Old.study", "New.study", "New.qmd"]),
            ListFate::Taken("New.study".into())
        );
        assert_eq!(fate(&["New.study"]), ListFate::Adopts("New.study".into()));
    }
}
