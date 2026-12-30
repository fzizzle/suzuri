//! What a rename has to write so that every link that leads somewhere leads to the same file
//! afterwards. Nothing here reads or writes: the files are given as they are.

use std::{
    cell::{OnceCell, RefCell},
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    ops::Range,
    path::{Component, Path, PathBuf},
    rc::Rc,
};

use unicode_normalization::UnicodeNormalization as _;
use util::paths::normalize_path;

use crate::{
    Destination, Files, NoteNames, Written, destinations, is_hidden_folder, is_looked_up_as_a_file,
    is_note_ending, is_picture_ending, name_key, named_by_line, study_file_for,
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

/// The rules of the Line that a rename has to ask about. Their home is the Line's own crate.
#[derive(Clone, Copy)]
pub struct LineRules<'a> {
    /// Whether the Line takes a link in the note of these words to name a formula book.
    pub names_a_book: &'a dyn Fn(&str, &str) -> bool,
    /// Whether the Line finds a formula of a note of these words in the book at a path, where the
    /// note names no book.
    pub finds_formulas: &'a dyn Fn(&str, &Path) -> bool,
    /// Whether a file is a book by its name.
    pub is_book_file: &'a dyn Fn(&Path) -> bool,
    /// Of these books, the one near a note.
    pub book_near: &'a dyn Fn(&Path, &[&Path]) -> Option<PathBuf>,
}

/// Why a note cannot be kept as it is.
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    /// No spelling keeps this link.
    Link(String),
    /// The Line would no longer look formulas up in this book.
    OtherBook(PathBuf, PathBuf),
}

/// The files before and after the moves, and what a link can find in them.
pub struct Renaming<'a> {
    moves: Vec<Move>,
    /// The opened folders.
    roots: Vec<PathBuf>,
    /// The folder under which a note looks its names up.
    searched: &'a dyn Fn(&Path) -> PathBuf,
    before: World,
    after: World,
    /// Whether the disk has a file at a path.
    on_disk: &'a dyn Fn(&Path) -> bool,
    rules: LineRules<'a>,
    /// What the reader is to be asked about books: the book a note finds its formulas in, the one
    /// it would find them in instead, and the note.
    asked: RefCell<BTreeSet<(PathBuf, Option<PathBuf>, PathBuf)>>,
}

struct World {
    files: Files,
    /// Filled once the notes are settled.
    names: NoteNames,
    /// What a search by name finds under each folder that was asked about.
    under: RefCell<HashMap<PathBuf, Rc<Files>>>,
    /// The notes that are books by their names, once one was asked for.
    books: OnceCell<Vec<PathBuf>>,
    /// The files that are listed.
    present: HashSet<PathBuf>,
    /// The files that are links, and what each leads to.
    links: HashMap<PathBuf, PathBuf>,
    /// The moves that have been made in this world.
    moves: Vec<Move>,
    /// Links that the moves left leading nowhere.
    gone: HashSet<PathBuf>,
}

impl World {
    fn new(files: Files, links: HashMap<PathBuf, PathBuf>) -> Self {
        let notes = files.notes.iter().map(|(_, full)| full);
        let present = notes
            .chain(files.named.values().flatten())
            .cloned()
            .collect();
        Self {
            names: NoteNames::new(&files.notes),
            books: OnceCell::new(),
            under: RefCell::default(),
            files,
            present,
            links,
            moves: Vec::new(),
            gone: HashSet::new(),
        }
    }

    /// The path of the file there, if there is one. The listing passes over hidden and linked
    /// folders, so the disk is asked as well, at the path the file had before the moves.
    fn there(&self, path: &Path, on_disk: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {
        let path = normalize_path(path);
        if self.present.contains(&path) {
            return Some(path);
        }
        let came = self.moves.iter().find_map(|moved| {
            let rest = path.strip_prefix(&moved.to).ok()?;
            Some(moved.from.components().chain(rest.components()).collect())
        });
        let went = self.moves.iter().any(|moved| path.starts_with(&moved.from));
        let before = came.or_else(|| (!went).then(|| path.clone()))?;
        (!self.gone.contains(&path) && on_disk(&before)).then_some(path)
    }

    /// The files, without the notes, that a search by name under `folder` finds.
    fn found_under(&self, folder: &Path) -> Rc<Files> {
        let mut under = self.under.borrow_mut();
        let files = under.entry(folder.to_path_buf()).or_insert_with(|| {
            let named = self.files.named.iter().filter_map(|(name, paths)| {
                let found = paths
                    .iter()
                    .filter(|path| path.starts_with(folder) && !is_hidden_in(path, folder))
                    .cloned()
                    .collect::<Vec<_>>();
                (!found.is_empty()).then(|| (name.clone(), found))
            });
            Rc::new(Files {
                notes: Vec::new(),
                named: named.collect(),
            })
        });
        files.clone()
    }

    /// The file itself, where `path` is a link to it.
    fn real(&self, path: PathBuf) -> PathBuf {
        self.links.get(&path).cloned().unwrap_or(path)
    }
}

/// The notes and names of `files` once `moves` are made.
fn moved_files(files: &Files, moves: &[Move], roots: &[PathBuf]) -> Files {
    let is_note = |path: &Path| {
        path.extension()
            .and_then(|ending| ending.to_str())
            .is_some_and(is_note_ending)
    };
    // A file can become a note by its new name, or stop being one. One that comes out of a
    // hidden folder is listed from then on.
    let listed = files
        .notes
        .iter()
        .map(|(_, full)| full)
        .collect::<HashSet<_>>();
    let new_notes = files.named.values().flatten().filter(|full| {
        !listed.contains(full) && (!is_note(full) || after_moves(moves, full) != **full)
    });
    let mut notes = files
        .notes
        .iter()
        .map(|(_, full)| full)
        .chain(new_notes)
        .filter_map(|full| {
            let full = after_moves(moves, full);
            let (root, inside) = roots
                .iter()
                .enumerate()
                .find_map(|(index, root)| Some((index, full.strip_prefix(root).ok()?)))?;
            let inside = slashed(inside);
            is_note(&full).then(|| (root, inside, full))
        })
        .collect::<Vec<_>>();
    // In the order in which a folder is listed: part by part.
    notes.sort_by(|(left_root, left, _), (right_root, right, _)| {
        (left_root, Path::new(left)).cmp(&(right_root, Path::new(right)))
    });
    let mut named: HashMap<String, Vec<PathBuf>> = HashMap::new();
    for full in files.named.values().flatten() {
        let full = after_moves(moves, full);
        if let Some(name) = full.file_name() {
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

/// Whether a search by name under `searched` passes over the file.
fn is_hidden_in(file: &Path, searched: &Path) -> bool {
    file.strip_prefix(searched).is_ok_and(|inside| {
        let folders = inside.parent().into_iter().flat_map(Path::components);
        folders
            .into_iter()
            .any(|folder| is_hidden_folder(&folder.as_os_str().to_string_lossy()))
    })
}

fn slashed(path: &Path) -> String {
    let parts = path.components().filter_map(|part| match part {
        Component::Normal(part) => Some(part.to_string_lossy()),
        _ => None,
    });
    parts.collect::<Vec<_>>().join("/")
}

/// How many folder parts an explicit path names before its file.
fn folder_parts(path: &str) -> usize {
    path.trim()
        .split('/')
        .filter(|part| !part.is_empty())
        .count()
        .saturating_sub(1)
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

/// How a click takes the path that a link spells out, the surest first.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Way {
    FromNote,
    FromFolder,
}

/// Where a link leads, by the click and by the Line: the paths that are found.
struct Answers {
    click: Option<PathBuf>,
    line: Option<PathBuf>,
}

/// One link and where it stands, before or after.
struct Link<'a> {
    written: Written,
    /// The Line follows it.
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
        searched: &Path,
        on_disk: &dyn Fn(&Path) -> bool,
    ) -> Answers {
        let folder = note.parent();
        let there = |path: &Path| self.there(path, on_disk);
        let named = self.names.answering(link.target);
        let notes = || {
            named
                .iter()
                .filter_map(|index| self.files.notes.get(*index))
        };
        let click = (!link.only_line)
            .then(|| {
                let (target, written) = (link.target, link.written);
                self.found_under(searched)
                    .follow_among(notes(), target, written, folder, &there)
            })
            .flatten();
        let line = link
            .for_line
            .then(|| {
                // Opened folders that lie in one another list a file twice.
                let notes = notes().map(|(_, full)| full).collect::<BTreeSet<_>>();
                named_by_line(link.target, note, notes, |full| full.as_path()).cloned()
            })
            .flatten()
            // The Line follows no link of a note to itself.
            .filter(|found| found != note);
        Answers { click, line }
    }
}

impl<'a> Renaming<'a> {
    /// `files` are the notes of the opened folders and every file that any note can find by its
    /// name, `roots` the opened folders, and `searched` says under which folder a note looks.
    pub fn new(
        files: Files,
        links: HashMap<PathBuf, PathBuf>,
        moves: Vec<Move>,
        roots: Vec<PathBuf>,
        searched: &'a dyn Fn(&Path) -> PathBuf,
        on_disk: &'a dyn Fn(&Path) -> bool,
        rules: LineRules<'a>,
    ) -> Self {
        let notes = moved_files(&files, &moves, &roots);
        // A link that stays while its file goes leads nowhere.
        let is_dangling = |link: &Path, real: &Path| {
            after_moves(&moves, real) != real && after_moves(&moves, link) == link
        };
        let links_after = links
            .iter()
            .filter(|(link, real)| !is_dangling(link, real))
            .map(|(link, real)| (after_moves(&moves, link), after_moves(&moves, real)))
            .collect();
        let mut after = World::new(notes, links_after);
        after.moves = moves.clone();
        after.gone = links
            .iter()
            .filter(|(link, real)| is_dangling(link, real))
            .map(|(link, _)| link.clone())
            .collect();
        for link in &after.gone {
            after.present.remove(link);
            after.files.notes.retain(|(_, full)| full != link);
        }
        after.names = NoteNames::new(&after.files.notes);
        Self {
            before: World::new(files, links),
            after,
            asked: RefCell::default(),
            moves,
            roots,
            searched,
            on_disk,
            rules,
        }
    }

    /// The surest way in which a click on the path of a link reaches `file` as the path stands.
    /// None where the file is found by its name alone.
    fn way(&self, target: &str, written: Written, note: &Path, file: &Path) -> Option<Way> {
        let key = |path: &Path| name_key(&path.to_string_lossy());
        let ending = file.extension().and_then(|ending| ending.to_str());
        let is_a_note = ending.is_some_and(is_note_ending);
        let shorter = is_a_note.then(|| key(&file.with_extension("")));
        let names = |folder: &Path| {
            let named = key(&normalize_path(&folder.join(target.trim())));
            named == key(file) || Some(&named) == shorter.as_ref()
        };
        // Among the notes a path counts from an opened folder only.
        let is_file = is_looked_up_as_a_file(target, written) || !is_a_note;
        if is_file && note.parent().is_some_and(names) {
            return Some(Way::FromNote);
        }
        let from_folder =
            self.roots.iter().any(|root| names(root)) || is_file && names(&(self.searched)(note));
        from_folder.then_some(Way::FromFolder)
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

    /// A formula of a note that names no book is looked up in one near it. Where the Line finds one
    /// of them there now, the same book is to answer afterwards, or the reader is asked. Another
    /// book takes over only for a note that is renamed itself, and only once the reader has said
    /// so. A book that is found only afterwards takes nothing from the note.
    pub fn near_book(&self, text: &str, path: &Path) -> Result<(), Refusal> {
        let near = |world: &World, note: &Path| {
            let books = world.books.get_or_init(|| {
                let notes = world.files.notes.iter().map(|(_, full)| full);
                let books = notes.filter(|note| (self.rules.is_book_file)(note));
                // Opened folders that lie in one another list a file twice.
                books
                    .cloned()
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect()
            });
            let books = books.iter().map(PathBuf::as_path).collect::<Vec<_>>();
            // A book is not looked up for its own formulas.
            (self.rules.book_near)(note, &books).filter(|book| book != note)
        };
        let Some(book) = near(&self.before, path) else {
            return Ok(());
        };
        let path_after = after_moves(&self.moves, path);
        let now = near(&self.after, &path_after);
        if now == Some(after_moves(&self.moves, &book)) {
            return Ok(());
        }
        let had = (self.rules.finds_formulas)(text, &book);
        // The texts of the notes are known by the paths they have now.
        let gets = now.as_ref().is_some_and(|other| {
            let before = self.moves.iter().find_map(|moved| {
                let rest = other.strip_prefix(&moved.to).ok()?;
                Some(moved.from.components().chain(rest.components()).collect())
            });
            let before: PathBuf = before.unwrap_or_else(|| other.clone());
            (self.rules.finds_formulas)(text, &before)
        });
        let is_renamed = path_after != path;
        match now {
            Some(other) if is_renamed && (had || gets) => self.ask(path, book, Some(other)),
            Some(other) if had && gets => return Err(Refusal::OtherBook(book, other)),
            _ if had => self.ask(path, book, None),
            _ => {}
        }
        Ok(())
    }

    fn ask(&self, note: &Path, book: PathBuf, other: Option<PathBuf>) {
        let change = (book, other, note.to_path_buf());
        self.asked.borrow_mut().insert(change);
    }

    /// The notes whose formulas would be looked up elsewhere or nowhere, by the book they are
    /// found in now and the one that would take over.
    pub fn book_changes(&self) -> BTreeMap<(PathBuf, Option<PathBuf>), Vec<PathBuf>> {
        let mut changes = BTreeMap::<_, Vec<PathBuf>>::new();
        for (book, other, note) in self.asked.borrow().iter() {
            let change = (book.clone(), other.clone());
            changes.entry(change).or_default().push(note.clone());
        }
        changes
    }

    /// The edits that keep every link of the note at `path` (as it is now) leading where it led.
    pub fn note(&self, text: &str, path: &Path) -> Result<Edits, Refusal> {
        let path_after = after_moves(&self.moves, path);
        let found = destinations(text);
        let mut edits = Edits::new();
        let mut expected = Vec::new();
        let mut below_properties = None;
        for destination in &found {
            let target = destination.target(text);
            // The properties stand first. What they say afterwards is what the Line goes by.
            if destination.written != Written::Property {
                below_properties.get_or_insert_with(|| edited(text, &edits));
            }
            let text_after = below_properties.as_deref().unwrap_or(text);
            let texts = (text, text_after);
            let new = self.respelled(texts, destination, &target, path, &path_after)?;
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
            return Err(Refusal::Link(expected.join(", ")));
        }
        Ok(edits)
    }

    /// The new name that a link needs, and how to write it. None if it can stay.
    fn respelled(
        &self,
        (text, text_after): (&str, &str),
        destination: &Destination,
        target: &str,
        path: &Path,
        path_after: &Path,
    ) -> Result<Option<(String, String)>, Refusal> {
        let before_it = text[..destination.range.start].trim_end_matches([' ', '"', '\'', '[']);
        let is_book = destination.written == Written::Property
            && before_it
                .rsplit(['\n', '\r'])
                .next()
                .is_some_and(|line| line.trim_start().to_lowercase().starts_with("book"));
        let has_part = text[destination.range.end..]
            .strip_prefix('#')
            .is_some_and(|part| !part.starts_with([']', '|', ')', '>']));
        let followed = is_book || has_part && (self.rules.names_a_book)(text, target);
        let answers = |world: &World, note: &Path, target: &str, for_line: bool| {
            let link = Link {
                written: destination.written,
                for_line,
                only_line: is_book,
                target,
            };
            world.answers(&link, note, &(self.searched)(note), self.on_disk)
        };
        let before = answers(&self.before, path, target, followed);
        let real = |file: &Option<PathBuf>| {
            let real = self.before.real(file.clone()?);
            Some(after_moves(&self.moves, &real))
        };
        let (click, line) = (real(&before.click), real(&before.line));
        let is_followed_after =
            |target: &str| is_book || has_part && (self.rules.names_a_book)(text_after, target);
        // What led nowhere may lead anywhere.
        let keeps = |target: &str| {
            let followed_after = is_followed_after(target);
            let after = answers(&self.after, path_after, target, followed_after);
            let after_click = after.click.map(|file| self.after.real(file));
            let after_line = after.line.map(|file| self.after.real(file));
            let line_keeps = match &line {
                Some(line) => followed_after && after_line.as_ref() == Some(line),
                // A book the Line did not know before is to be the one a click opens.
                None => {
                    followed || !followed_after || after_line.is_none() || after_line == after_click
                }
            };
            (click.is_none() || after_click == click) && line_keeps
        };
        // The path that was found is spelled, though the file behind it is what counts.
        let found = before.click.as_ref().or(before.line.as_ref());
        // The Line finds an explicit book path by the end of its path, not by a click. A spelling
        // that still leads to the same book stays as it is, so its folder parts stay.
        let explicit_book = is_book && target.contains('/');
        // A folder in a link says where the file is. Found by its name alone afterwards, the file
        // would lose the link to the next one of that name.
        let way_before = found
            .filter(|_| !explicit_book && target.contains('/'))
            .and_then(|file| self.way(target, destination.written, path, file));
        let is_as_sure = |spelling: &str, file: &Path| {
            way_before.is_none_or(|before| {
                let after = self.way(spelling, destination.written, path_after, file);
                after.is_some_and(|after| after <= before)
            })
        };
        let after = found.map(|file| self.after(file));
        let goes_astray = after.as_ref().is_some_and(|file| !is_as_sure(target, file));
        // A path from an opened folder can still be a suffix search for the reader.
        // Moving the file or crossing roots can let a closer copy take that suffix.
        let prefer_direct = target.contains('/')
            && !Path::new(target).is_absolute()
            && !followed
            && match destination.written {
                Written::Address => true,
                Written::Embed => Path::new(target)
                    .extension()
                    .and_then(|ending| ending.to_str())
                    .is_some_and(is_picture_ending),
                _ => false,
            }
            && found.zip(after.as_ref()).is_some_and(|(file, moved)| {
                let crossed_root = path != path_after
                    && self
                        .roots
                        .iter()
                        .any(|root| path.starts_with(root) != path_after.starts_with(root));
                (file != moved || crossed_root)
                    && self.way(target, destination.written, path_after, moved)
                        != Some(Way::FromNote)
            });
        let is_led = keeps(target);
        let can_stay = is_led && !goes_astray;
        if can_stay && !prefer_direct {
            return Ok(None);
        }
        let no_way = || Refusal::Link(target.to_string());
        let found = after.ok_or_else(no_way)?;
        let angled = text[..destination.range.start].ends_with('<');
        let as_written = |spelling: &str| match destination.written {
            Written::Address if !angled => encoded(spelling),
            _ => spelling.to_string(),
        };
        // A link does not hold every sign: `[[C#/Note]]` reads as `C`.
        let holds = |spelling: &str| {
            let new = vec![(destination.range.clone(), as_written(spelling))];
            let new = edited(text, &new);
            destinations(&new).iter().any(|link| {
                link.range.start == destination.range.start && link.target(&new) == spelling
            })
        };
        let mut spellings = self.spellings(target, destination.written, &found, path_after);
        if prefer_direct {
            let direct = |spelling: &str| {
                self.way(spelling, destination.written, path_after, &found) == Some(Way::FromNote)
            };
            // A working suffix like Flow/pic.png is safer than a bare fallback
            // when the embed cannot carry the full path through a folder like C#.
            if can_stay {
                spellings.retain(|spelling| direct(spelling));
            } else {
                spellings.sort_by_key(|spelling| !direct(spelling));
            }
        }
        // Where the old words still lead there, only a spelling that says the new place is worth
        // writing, and without one they are left rather than the rename refused.
        let spelling = if explicit_book {
            // Now that the old words no longer lead there, write the spelling with the most
            // folder parts so a later file of the same name cannot take it.
            let mut best: Option<&String> = None;
            for candidate in &spellings {
                if holds(candidate)
                    && keeps(candidate)
                    && best.is_none_or(|chosen| folder_parts(candidate) > folder_parts(chosen))
                {
                    best = Some(candidate);
                }
            }
            best
        } else {
            spellings.iter().find(|spelling| {
                (!is_led || is_as_sure(spelling, &found)) && holds(spelling) && keeps(spelling)
            })
        };
        let Some(spelling) = spelling.cloned() else {
            if is_led {
                return Ok(None);
            }
            // The Line knows no book by any name that the link can have now. The link that a
            // click follows is still written, and the reader is asked about the rest.
            let knows_none = !spellings.iter().any(|spelling| is_followed_after(spelling));
            let book = before.line.clone().filter(|_| knows_none);
            let book = book.ok_or_else(no_way)?;
            let keeps_click = |spelling: &str| {
                let after = answers(&self.after, path_after, spelling, false).click;
                click.is_none() || after.map(|file| self.after.real(file)) == click
            };
            let spelling = if keeps_click(target) && !goes_astray {
                None
            } else {
                let spelling = spellings.iter().find(|spelling| {
                    is_as_sure(spelling, &found) && holds(spelling) && keeps_click(spelling)
                });
                Some(spelling.ok_or_else(no_way)?)
            };
            self.ask(path, book, None);
            return Ok(spelling.map(|spelling| (spelling.clone(), as_written(spelling))));
        };
        let written = as_written(&spelling);
        Ok(Some((spelling, written)))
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
        let name = file
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        let inside = |folder: &Path| Some(slashed(file.strip_prefix(folder).ok()?));
        let in_root = self.roots.iter().find_map(|root| inside(root));
        let in_searched = inside(&(self.searched)(note));
        let from_note = note.parent().map(|folder| {
            let way = way_from(folder, file);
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
            _ if has_folder => vec![in_root, in_searched, name, from_note],
            _ => vec![name, in_root, in_searched, from_note],
        };
        let spellings = spellings.into_iter().flatten().collect::<Vec<_>>();
        // The ending of a note is left out where it was, and written where nothing else will do.
        let shorter = ending
            .filter(|ending| !spells_ending && is_note_ending(ending))
            .map(|ending| {
                let cut = ending.len() + 1;
                spellings
                    .iter()
                    .map(|path| path[..path.len() - cut].to_string())
                    .collect::<Vec<_>>()
            });
        shorter.into_iter().flatten().chain(spellings).collect()
    }

    /// The edits of a Canvas board: the files of its cards, which are named from the board's
    /// folder. The second value says that a link in the words of a card would stop leading there.
    pub fn board(&self, json: &str, path: &Path) -> Result<(Edits, bool), Refusal> {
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
        for value in board_strings(json) {
            if value.key == "file" {
                // As a board finds it: however the accents of the two are written.
                let card = normalize_path(&folder.join(&value.says));
                let composed = |path: &Path| path.to_string_lossy().nfc().collect::<String>();
                let wanted_name = composed(&card);
                let file = self.before.there(&card, self.on_disk).or_else(|| {
                    let mut present = self.before.present.iter();
                    present.find(|file| composed(file) == wanted_name).cloned()
                });
                let Some(file) = file else {
                    continue;
                };
                let wanted = after_moves(&self.moves, &file);
                if composed(&normalize_path(&folder_after.join(&value.says))) == composed(&wanted) {
                    continue;
                }
                let new = wanted
                    .strip_prefix(&folder_after)
                    .map_err(|_| Refusal::Link(value.says.clone()))?;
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
    ) -> Result<Edits, Refusal> {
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
                "at" | "question" => respelled_words(&value.says, note, edits),
                _ => continue,
            };
            if new != value.says {
                changes.push((value.range, json_string(&new)));
            }
        }
        Ok(changes)
    }
}

/// How a link is written: its kind, whether its address stands in `<>`, and its bytes.
fn as_written(text: &str, destination: &Destination) -> (Written, bool, String) {
    let angled = text[..destination.range.start].ends_with('<');
    let written = text[destination.range.clone()].to_string();
    (destination.written, angled, written)
}

/// The words by which a study list finds a line of `note`, with each of their links written as
/// the `edits` write the same link of the note. They may break off in the middle of one.
fn respelled_words(words: &str, note: &str, edits: &Edits) -> String {
    let changed = destinations(note)
        .iter()
        .filter_map(|destination| {
            let (_, new) = edits
                .iter()
                .find(|(range, _)| *range == destination.range)?;
            Some((as_written(note, destination), new.clone()))
        })
        .collect::<Vec<_>>();
    let closed = ["", "]]", ")", ">)"].map(|closing| format!("{words}{closing}"));
    let found = closed.iter().map(|text| {
        let links = destinations(text).into_iter();
        let inside = links.filter(|link| link.range.end <= words.len());
        inside.collect::<Vec<_>>()
    });
    let found = found.rev().max_by_key(Vec::len).unwrap_or_default();
    let new = found
        .iter()
        .filter_map(|link| {
            let link_as_written = as_written(words, link);
            let (_, new) = changed.iter().find(|(old, _)| *old == link_as_written)?;
            Some((link.range.clone(), new.clone()))
        })
        .collect();
    edited(words, &new)
}

/// An address as Markdown can hold it.
fn encoded(path: &str) -> String {
    let mut encoded = String::with_capacity(path.len());
    for character in path.chars() {
        match character {
            ' ' | '%' | '(' | ')' | '<' | '>' | '#' | ':' | '\\' => {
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

/// Borrow the original JSON so identical strings in other fields keep their own spelling.
fn board_strings(json: &str) -> Vec<JsonString> {
    use serde_json::value::RawValue;
    type Object<'a> = BTreeMap<String, &'a RawValue>;

    let source = json.strip_prefix('\u{feff}').unwrap_or(json);
    let Ok(root) = serde_json::from_str::<Object>(source) else {
        return Vec::new();
    };
    let Some(nodes) = root.get("nodes") else {
        return Vec::new();
    };
    let Ok(nodes) = serde_json::from_str::<Vec<&RawValue>>(nodes.get()) else {
        return Vec::new();
    };
    nodes
        .into_iter()
        .filter_map(|node| {
            let node = serde_json::from_str::<Object>(node.get()).ok()?;
            let key = serde_json::from_str::<String>(node.get("type")?.get()).ok()?;
            if !matches!(key.as_str(), "file" | "text") {
                return None;
            }
            let value = node.get(&key)?.get();
            Some(JsonString {
                key,
                range: json.substr_range(value)?.into(),
                says: serde_json::from_str(value).ok()?,
            })
        })
        .collect()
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
    let shares = crate::NOTE_ENDINGS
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

    /// As the Line knows a book, for these rows: by the words in its name, or by the property.
    /// Every book but a `Formulary` has the formula `$a = b$`, which is looked up in the one book
    /// of the nearest folder that has one.
    pub(crate) const RULES: LineRules<'static> = LineRules {
        names_a_book: BOOKS,
        is_book_file: &|path| BOOKS("", &path.to_string_lossy()),
        finds_formulas: &|note, book| note.contains("$a = b$") && !book.ends_with("Formulary.md"),
        book_near: &|here, notes| {
            here.ancestors().skip(1).find_map(|folder| {
                let mut books = notes.iter().filter(|note| {
                    note.parent() == Some(folder) && BOOKS("", &note.to_string_lossy())
                });
                let book = books.next()?;
                Some(books.next().is_none().then(|| book.to_path_buf()))
            })?
        },
    };

    const BOOKS: &dyn Fn(&str, &str) -> bool = &|note, link| {
        let name = |link: &str| {
            let link = link.split('#').next().unwrap_or(link);
            let name = link.rsplit('/').next().unwrap_or(link);
            name.trim_end_matches(".md").to_lowercase()
        };
        let link = name(link);
        link.starts_with("formula")
            || note.lines().any(|line| {
                line.strip_prefix("book: ")
                    .is_some_and(|own| name(own) == link)
            })
    };

    /// A disk with just these files of `/v`.
    fn disk(paths: &[&str]) -> &'static dyn Fn(&Path) -> bool {
        let files = paths.iter().map(|path| Path::new("/v").join(path));
        let files = files.collect::<HashSet<_>>();
        Box::leak(Box::new(move |path: &Path| files.contains(path)))
    }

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
        let hidden = |path: &&&str| {
            let folders = path.rsplit('/').skip(1);
            folders.into_iter().any(is_hidden_folder)
        };
        for path in paths.iter().filter(|path| !hidden(path)) {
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

    const VAULT: &dyn Fn(&Path) -> PathBuf = &|_| PathBuf::from("/v");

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
            opened(roots),
            disk(paths),
            RULES,
        )
    }

    /// A note looks its names up under the opened folder that holds it.
    fn opened(roots: &[&str]) -> &'static dyn Fn(&Path) -> PathBuf {
        let roots = roots.iter().map(PathBuf::from).collect::<Vec<_>>();
        Box::leak(Box::new(move |path: &Path| {
            let root = roots.iter().find(|root| path.starts_with(root));
            root.cloned().unwrap_or_else(|| "/v".into())
        }))
    }

    fn after(renaming: &Renaming, note: &str, text: &str) -> Result<String, Refusal> {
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
                "---\nbook: Book\n---\n[[Book#Heat]]\n",
                "---\nbook: Notes\n---\n[[Heat/Notes#Heat]]\n",
            ),
            // No book, so the Line, which would find none of two, is not asked.
            (
                &["a/Old.md", "b/New.md", "R.md"],
                "a/Old.md",
                "a/New.md",
                "R.md",
                "[[Old#Part]]",
                "[[New#Part]]",
            ),
            // A file in a hidden folder is reached by its path alone.
            (
                &["sub/R.md", "sub/.pics/x.png"],
                "sub/R.md",
                "R.md",
                "sub/R.md",
                "![x](.pics/x.png)",
                "![x](sub/.pics/x.png)",
            ),
            (
                &["R.md", ".pics/x.png"],
                ".pics",
                "pics",
                "R.md",
                "![x](.pics/x.png)",
                "![x](pics/x.png)",
            ),
            // A file that becomes a note by its new name draws `[[New]]` to itself.
            (
                &["Old.txt", "a/New.md", "R.md"],
                "Old.txt",
                "New.md",
                "R.md",
                "[[New]]",
                "[[a/New]]",
            ),
            // Where the name alone would mean another note, the ending says which.
            (
                &["Old.qmd", "New.md", "R.md"],
                "Old.qmd",
                "New.qmd",
                "R.md",
                "[[Old]] [[New]]",
                "[[New.qmd]] [[New]]",
            ),
            (
                &["Old.md", "R.md"],
                "Old.md",
                "Q: why.md",
                "R.md",
                "[t](Old.md)",
                "[t](Q%3A%20why.md)",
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
            // The Line follows no link of a note to itself, so a book may lose its name.
            (
                &["Formulas of heat.md"],
                "Formulas of heat.md",
                "Heat.md",
                "Formulas of heat.md",
                "[[Formulas of heat#Heat]]",
                "[[Heat#Heat]]",
            ),
            // A file near the note takes the name, and only the way from the note is left.
            (
                &["Ex.pdf", "a/b/Other.pdf", "a/b/R.md"],
                "a/b/Other.pdf",
                "a/b/Ex.pdf",
                "a/b/R.md",
                "[[Ex.pdf]] ![[Ex.pdf]]",
                "[[../../Ex.pdf]] ![[../../Ex.pdf]]",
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
    fn a_folder_in_a_link_goes_on_saying_where_the_file_is() {
        for (files, from, to, text, wanted) in [
            // Alone of its name, the file is still found by the old path. A bare name stays.
            (
                &["Flow/Notes.md", "R.md"][..],
                "Flow",
                "sub/Flow",
                "[[Flow/Notes]] [[Notes]]",
                "[[sub/Flow/Notes]] [[Notes]]",
            ),
            // And moved back, as by an undo, the words are what they were.
            (
                &["sub/One.md", "R.md"],
                "sub/One.md",
                "One.md",
                "[[sub/One]] [t](sub/One.md)",
                "[[One]] [t](One.md)",
            ),
            (
                &["sub/Flow/Notes.md", "R.md"],
                "sub/Flow",
                "Flow",
                "![[sub/Flow/Notes]]",
                "![[Flow/Notes]]",
            ),
            (
                &["Heat/Notes.md", "R.md"],
                "Heat",
                "Archive/Heat",
                "[h](Heat/Notes.md)",
                "[h](Archive/Heat/Notes.md)",
            ),
            // It did not say where the file was before.
            (
                &["sub/Flow/Notes.md", "R.md"],
                "sub/Flow",
                "Flow",
                "[[Old/Flow/Notes]]",
                "[[Old/Flow/Notes]]",
            ),
        ] {
            let renaming = renaming(files, &["/v"], from, to);
            assert_eq!(
                after(&renaming, "R.md", text),
                Ok(wanted.to_string()),
                "{from} to {to}: {text}"
            );
        }
    }

    /// Of two opened folders, a note looks a file up by its name only in its own.
    #[test]
    fn a_note_finds_no_name_in_another_opened_folder() {
        let paths = &[
            "one/R.md",
            "two/pic.png",
            "two/Flow/Notes.md",
            "one/x/R.md",
            "one/far/img/Plot.png",
            "two/img/Plot.png",
        ];
        for (from, to, note, text, wanted) in [
            // It opens nothing, so nothing is to be kept.
            (
                "two/pic.png",
                "two/new.png",
                "one/R.md",
                "![[pic.png]]",
                "![[pic.png]]",
            ),
            (
                "two/Flow",
                "two/Warm",
                "one/R.md",
                "[t](Flow/Notes.md)",
                "[t](Flow/Notes.md)",
            ),
            // A file that arrives would be the nearer one of the name.
            (
                "two/img/Plot.png",
                "one/x/sub/img/Plot.png",
                "one/x/R.md",
                "![[img/Plot.png]]",
                "![[far/img/Plot.png]]",
            ),
        ] {
            let renaming = renaming(paths, &["/v/one", "/v/two"], from, to);
            assert_eq!(
                after(&renaming, note, text),
                Ok(wanted.to_string()),
                "{from} to {to}: {text}"
            );
        }
    }

    /// The way a click takes the path in a link is what has to hold afterwards: a path in `[[…]]`
    /// is taken from the opened folder only, an address from the folder of the note first.
    #[test]
    fn a_path_holds_the_way_a_click_takes_it() {
        let paths = &[
            "Flow/Notes.md",
            "img/pic.png",
            "R.md",
            "sub/R.md",
            "deep/R.md",
        ];
        for (from, to, note, text, wanted) in [
            (
                "Flow",
                "sub/Flow",
                "sub/R.md",
                "[[Flow/Notes]]",
                "[[sub/Flow/Notes]]",
            ),
            // The note moves away from what it names beside itself.
            (
                "R.md",
                "sub/R.md",
                "R.md",
                "[t](Flow/Notes.md) ![[img/pic.png]]",
                "[t](../Flow/Notes.md) ![[../img/pic.png]]",
            ),
            // It named its file from the opened folder only, and still does.
            (
                "deep/R.md",
                "deep/er/R.md",
                "deep/R.md",
                "[t](Flow/Notes.md) [[Flow/Notes]]",
                "[t](Flow/Notes.md) [[Flow/Notes]]",
            ),
        ] {
            let renaming = renaming(paths, &["/v"], from, to);
            assert_eq!(
                after(&renaming, note, text),
                Ok(wanted.to_string()),
                "{from} to {to}: {text}"
            );
        }
    }

    #[test]
    fn a_moved_reader_or_file_keeps_the_target_beside_it() {
        let paths = &[
            "two/sub/R.md",
            "two/sub/Flow/Notes.md",
            "two/sub/Formula.md",
            "one/sub/Direct.md",
        ];
        for roots in [["/v/one", "/v/two"], ["/v/two", "/v/one"]] {
            let mut move_reader = renaming(paths, &roots, "two/sub/R.md", "one/sub/R.md");
            move_reader.searched = VAULT;
            let untouched = "[t](Notes.md) [[Flow/Notes]] [b](sub/Formula.md#Heat)";
            let direct = "[t](../../two/sub/Flow/Notes.md)";
            for (note, text, wanted) in [
                ("two/sub/R.md", "[t](sub/Flow/Notes.md)", direct),
                ("one/sub/Direct.md", direct, direct),
                ("two/sub/R.md", untouched, untouched),
            ] {
                assert_eq!(
                    after(&move_reader, note, text),
                    Ok(wanted.into()),
                    "{roots:?} {text}"
                );
            }
        }

        let paths = &[
            "sub/notes/R.md",
            "sub/R.md",
            "sub/Flow/pic.png",
            "sub/Flow/Notes.md",
        ];
        for roots in [&["/v"][..], &["/v/sub", "/v"], &["/v", "/v/sub"]] {
            let mut move_folder = renaming(paths, roots, "sub/Flow", "Flow");
            move_folder.searched = VAULT;
            for (note, text, wanted) in [
                (
                    "sub/notes/R.md",
                    "![[Flow/pic.png|300]]",
                    "![[../../Flow/pic.png|300]]",
                ),
                (
                    "sub/notes/R.md",
                    "![[sub/Flow/pic.png]]",
                    "![[../../Flow/pic.png]]",
                ),
                ("sub/R.md", "![[Flow/pic.png]]", "![[../Flow/pic.png]]"),
                (
                    "sub/notes/R.md",
                    "[t](Flow/Notes.md)",
                    "[t](../../Flow/Notes.md)",
                ),
            ] {
                assert_eq!(
                    after(&move_folder, note, text),
                    Ok(wanted.into()),
                    "{roots:?} {text}"
                );
            }
        }
        let move_reader = renaming(
            &["deep/R.md", "Flow/pic.png"],
            &["/v"],
            "deep/R.md",
            "deep/er/R.md",
        );
        let text = "![[Flow/pic.png]]";
        assert_eq!(after(&move_reader, "deep/R.md", text), Ok(text.into()));
    }

    /// A wikilink cannot hold `#`. Where no spelling says the new place, what still leads right is
    /// left as it is: nothing is refused, and no folder is dropped for nothing.
    #[test]
    fn a_folder_that_a_link_cannot_spell_holds_up_no_move() {
        let renaming = renaming(&["Flow/Notes.md", "R.md"], &["/v"], "Flow", "C#/Flow");
        assert_eq!(
            after(&renaming, "R.md", "[[Flow/Notes]] [t](Flow/Notes.md)"),
            Ok("[[Flow/Notes]] [t](C%23/Flow/Notes.md)".to_string())
        );
    }

    #[test]
    fn a_working_suffix_survives_an_unspellable_folder() {
        let paths = &["R.md", "old/Flow/pic.png", "old/Flow/Notes.md"];
        let moved = renaming(paths, &["/v"], "old", "C#");
        let text = "![[Flow/pic.png|300]] [t](<Flow/Notes.md#Part>) [t](Flow/Notes.md)";
        assert_eq!(
            after(&moved, "R.md", text),
            Ok("![[Flow/pic.png|300]] [t](<Flow/Notes.md#Part>) [t](C%23/Flow/Notes.md)".into())
        );
        let bar = renaming(paths, &["/v"], "old", "A|B");
        let embed = "![[Flow/pic.png]]";
        assert_eq!(after(&bar, "R.md", embed), Ok(embed.into()));
    }

    #[test]
    fn a_broken_picture_path_can_still_use_its_name() {
        let moved = renaming(&["R.md", "old/Flow/pic.png"], &["/v"], "old", "C#");
        assert_eq!(
            after(&moved, "R.md", "![[old/Flow/pic.png]]"),
            Ok("![[pic.png]]".into())
        );
    }

    #[test]
    fn a_picture_moved_back_can_keep_its_direct_spelling() {
        let there = renaming(
            &["sub/notes/R.md", "sub/Flow/pic.png"],
            &["/v"],
            "sub/Flow",
            "Flow",
        );
        let back = renaming(
            &["sub/notes/R.md", "Flow/pic.png"],
            &["/v"],
            "Flow",
            "sub/Flow",
        );
        let link = after(&there, "sub/notes/R.md", "![[Flow/pic.png]]").unwrap();
        assert_eq!(link, "![[../../Flow/pic.png]]");
        assert_eq!(
            after(&back, "sub/notes/R.md", &link),
            Ok("![[../Flow/pic.png]]".into())
        );
    }

    /// The harm of a link that leads right by its name alone: the next note of that name takes it.
    #[test]
    fn a_later_note_of_the_name_takes_no_link_that_was_moved_and_moved_back() {
        let start = "[[Flow/Notes]]";
        let there = renaming(
            &["Flow/Notes.md", "Heat/Notes.md", "R.md"],
            &["/v"],
            "Flow",
            "sub/Flow",
        );
        let there = after(&there, "R.md", start).unwrap();
        let back = renaming(
            &["sub/Flow/Notes.md", "Heat/Notes.md", "R.md"],
            &["/v"],
            "sub/Flow",
            "Flow",
        );
        let back = after(&back, "R.md", &there).unwrap();
        let later = files(
            &["Algebra/Notes.md", "Flow/Notes.md", "Heat/Notes.md", "R.md"],
            &["/v"],
        );
        for text in [start, &back] {
            let target = destinations(text)[0].target(text);
            let meant = later.note(&target, Some(Path::new("/v")), &|_| None);
            assert_eq!(meant, Some("/v/Flow/Notes.md".into()), "{text}");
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
        assert_eq!(
            after(&two, "a/R.md", "[[Old]]"),
            Err(Refusal::Link("Old".into()))
        );

        // A note that stops being one by its name cannot be linked to.
        for to in ["Old", "New"] {
            let ending_lost = renaming(&["Old.md", "R.md"], &["/v"], "Old.md", to);
            let refused = Err(Refusal::Link("Old".into()));
            assert_eq!(after(&ending_lost, "R.md", "[[Old]]"), refused);
        }

        // A click opens the book at the top, the Line the one beside, which gets another name.
        let books = &["Formula book.md", "Heat/Formula book.md", "Heat/R.md"];
        let renaming = renaming(books, &["/v"], "Heat/Formula book.md", "Heat/Formulas.md");
        assert_eq!(
            after(&renaming, "Heat/R.md", "[[Formula book#Heat]]"),
            Err(Refusal::Link("Formula book".into()))
        );
    }

    #[test]
    fn a_book_that_is_in_use_stays_one() {
        let files = &["Formula book.md", "sub/Notes.md", "sub/R.md", "Heat/R.md"];
        let in_use = PathBuf::from("/v/Formula book.md");
        let asked = |renaming: &Renaming| {
            let changes = renaming.book_changes().into_keys();
            changes.map(|(book, _)| book).collect::<Vec<_>>()
        };
        for (from, to, text, wanted, is_asked) in [
            // By its new name the Line does not know it. The link follows, and the reader is asked.
            (
                "Formula book.md",
                "Heat.md",
                "[[Formula book#Heat]]",
                "[[Heat#Heat]]",
                true,
            ),
            // Nothing looks into it.
            ("Formula book.md", "Heat.md", "none", "none", false),
            // Named by the note itself, it is followed by any name.
            (
                "Formula book.md",
                "Laws.md",
                "---\nbook: Formula book\n---\n[[Formula book#Heat]]",
                "---\nbook: Laws\n---\n[[Laws#Heat]]",
                false,
            ),
        ] {
            let renaming = renaming(files, &["/v"], from, to);
            let written = after(&renaming, "Heat/R.md", text);
            assert_eq!(written, Ok(wanted.to_string()), "{to}: {text}");
            let lost = is_asked.then(|| in_use.clone());
            let lost = lost.into_iter().collect::<Vec<_>>();
            assert_eq!(asked(&renaming), lost, "{to}: {text}");
        }
        let note = Path::new("/v/sub/R.md");
        // A book that two opened folders both list is one book, not two that tie.
        let twice = &["Formula book.md", "Formula book.md", "sub/R.md"];
        let gone = renaming(twice, &["/v"], "Formula book.md", "Heat.md");
        assert_eq!(gone.near_book("$a = b$", note), Ok(()));
        assert_eq!(asked(&gone), std::slice::from_ref(&in_use));
        // No other book answers for the one that is one no longer.
        let gone = renaming(files, &["/v"], "Formula book.md", "Heat.md");
        assert_eq!(gone.near_book("$a = b$", note), Ok(()));
        assert_eq!(asked(&gone), std::slice::from_ref(&in_use));
        // A nearer book would take over the formulas of a note without a word.
        let nearer = renaming(files, &["/v"], "sub/Notes.md", "sub/Formulas.md");
        let other = Refusal::OtherBook(in_use.clone(), "/v/sub/Formulas.md".into());
        assert_eq!(nearer.near_book("$a = b$", note), Err(other));
        // A note that is moved itself may take the other book, once the reader says so.
        let files = &["Formula book.md", "Heat/Formulas.md", "sub/R.md"];
        let moved = renaming(files, &["/v"], "sub/R.md", "Heat/R.md");
        assert_eq!(moved.near_book("$x = y$", note), Ok(()));
        assert!(moved.book_changes().is_empty());
        assert_eq!(moved.near_book("$a = b$", note), Ok(()));
        let change = (in_use, Some("/v/Heat/Formulas.md".into()));
        let changes = BTreeMap::from([(change, vec![note.to_path_buf()])]);
        assert_eq!(moved.book_changes(), changes);
        // The book has none of the formulas of this one.
        assert_eq!(nearer.near_book("$x = y$", note), Ok(()));
        assert_eq!(
            nearer.near_book("$a = b$", Path::new("/v/Heat/R.md")),
            Ok(())
        );
        // The one near it gets another name of a book.
        let renamed = renaming(files, &["/v"], "Formula book.md", "Formulas.md");
        assert_eq!(renamed.near_book("$a = b$", note), Ok(()));
        // The book that was near has none of them, and the one that comes nearer has.
        let gains = &["Formulary.md", "sub/Laws.md", "sub/R.md"];
        let gained = renaming(gains, &["/v"], "sub/Laws.md", "sub/Formulas.md");
        assert_eq!(gained.near_book("$a = b$", note), Ok(()));
        // A second book beside a book takes nothing from the book itself.
        let second = renaming(files, &["/v"], "Heat/R.md", "Formulas.md");
        let book = Path::new("/v/Formula book.md");
        assert_eq!(second.near_book("$a = b$", book), Ok(()));
    }

    /// A folder and one that lies in it are both opened, so that a file is listed twice.
    #[test]
    fn a_file_that_is_listed_twice_is_one_file() {
        let files = &["sub/Flow/Notes.md", "sub/R.md"];
        let note = Path::new("/v/sub/R.md");
        let book = [PathBuf::from("/v/sub/Thermal/Notes.md")];
        for roots in [["/v/sub", "/v"], ["/v", "/v/sub"]] {
            let renaming = renaming(files, &roots, "sub/Flow", "sub/Thermal");
            let written = after(&renaming, "sub/R.md", "---\nbook: Flow/Notes\n---\n").unwrap();
            // However it is spelled, the line names the book in its new place.
            let named = written.lines().find_map(|line| line.strip_prefix("book: "));
            let found = named_by_line(named.unwrap(), note, &book, |book| book.as_path());
            assert_eq!(found, Some(&book[0]), "{roots:?}: {written}");
        }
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
                VAULT,
                NOTHING_ELSEWHERE,
                RULES,
            )
        };
        // Its target goes: what is written `[[L]]` would open nothing.
        let target_moves = renaming("Old.md", "New.md");
        let refused = Err(Refusal::Link("L".into()));
        assert_eq!(after(&target_moves, "R.md", "[[L]]"), refused);
        // The link itself goes, and its target stays.
        let link_moves = renaming("L.md", "M.md");
        assert_eq!(
            after(&link_moves, "R.md", "[[L]] [[Old]]"),
            Ok("[[M]] [[Old]]".into())
        );
    }

    /// `L.pdf` and `L.md` are links to files out of the folders: their own names are spelled.
    #[test]
    fn a_link_in_the_file_system_is_spelled_by_its_own_name() {
        for ending in ["pdf", "md"] {
            let link = format!("L.{ending}");
            let real = PathBuf::from(format!("/ext/Real.{ending}"));
            let links = HashMap::from([(Path::new("/v").join(&link), real)]);
            let moves = vec![Move {
                from: Path::new("/v").join(&link),
                to: Path::new("/v").join(format!("M.{ending}")),
            }];
            let files = files(&[&link, "R.md"], &["/v"]);
            let roots = vec!["/v".into()];
            let renaming =
                Renaming::new(files, links, moves, roots, VAULT, NOTHING_ELSEWHERE, RULES);
            assert_eq!(
                after(&renaming, "R.md", &format!("[t]({link})")),
                Ok(format!("[t](M.{ending})"))
            );
        }
    }

    #[test]
    fn study_words_change_link_by_link() {
        for (files, from, to, note, words, wanted) in [
            // One new name is another link's old one, in either order.
            (
                &["topic/Reader.md", "Old.md", "topic/New.md"][..],
                "Old.md",
                "New.md",
                "See [[Old]] and [[New]]",
                "See [[Old]] and",
                "See [[New]] and",
            ),
            (
                &["topic/Reader.md", "Old.md", "topic/New.md"],
                "Old.md",
                "New.md",
                "See [[New]] and [[Old]]",
                "See [[New]] and [[Old]]",
                "See [[topic/New]] and [[New]]",
            ),
            // The same name written in two ways.
            (
                &["topic/Reader.md", "a b.md"],
                "a b.md",
                "c d.md",
                "[[a b.md]] [t](a%20b.md)",
                "[[a b.md]] [t](a%20b.md)",
                "[[c d.md]] [t](c%20d.md)",
            ),
            // Cut short after a link's name, and inside it.
            (
                &["topic/Reader.md", "Old.md"],
                "Old.md",
                "New.md",
                "Use [[Old]] here",
                "Use [[Old",
                "Use [[New",
            ),
            (
                &["topic/Reader.md", "Old.md"],
                "Old.md",
                "New.md",
                "Use [[Old]] here",
                "Use [[Ol",
                "Use [[Ol",
            ),
        ] {
            let renaming = renaming(files, &["/v"], from, to);
            let path = Path::new("/v/topic/Reader.md");
            let edits = renaming.note(note, path).unwrap();
            let list = serde_json::json!({ "at": words }).to_string();
            let changes = renaming.study_list(&list, path, note, &edits).unwrap();
            let wanted = serde_json::json!({ "at": wanted }).to_string();
            assert_eq!(edited(&list, &changes), wanted, "{note:?} {words:?}");
        }
    }

    fn renaming_of_accented() -> Renaming<'static> {
        renaming(&["e\u{301}.md", "B.canvas"], &["/v"], "e\u{301}.md", "z.md")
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
        for board in [board, &format!("\u{feff}{board}")] {
            let (edits, breaks_words) = renaming.board(board, Path::new("/v/B.canvas")).unwrap();
            assert_eq!(
                edited(board, &edits),
                board.replace("\"a/Old.md\"", "\"a/New.md\"")
            );
            assert!(breaks_words);
        }

        // A card finds its file however the accents of the two are written.
        let accented = renaming_of_accented();
        let board = "{\"nodes\":[{\"type\":\"file\",\"file\":\"\u{e9}.md\"}]}";
        let (edits, _) = accented.board(board, Path::new("/v/B.canvas")).unwrap();
        assert_eq!(edited(board, &edits), board.replace("\u{e9}", "z"));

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
    fn a_board_rewrites_only_direct_file_fields_of_file_nodes() {
        let rename = renaming(&["A.md", "B.canvas"], &["/v"], "A.md", "New.md");
        let board = r#"{
  "file": "A.md",
  "metadata": {"nodes":[{"type":"file","file":"A.md"}]},
  "n\u006fdes": [
    {"f\u0069le": "\u0041.md", "extra":{"file":"A.md"}, "type":"f\u0069le"},
    {"type":"text", "file":"A.md", "text":"plain", "extra":{"text":"[[A]]"}},
    {"type":"group", "file":"A.md"},
    {"type":"file", "file":"\u0041.md", "text":"[[A]]"}
  ],
  "edges": [{"file":"A.md","text":"[[A]]"}]
}"#;
        let (edits, warned) = rename.board(board, Path::new("/v/B.canvas")).unwrap();
        let wanted = board.replace(r#""\u0041.md""#, r#""New.md""#);
        assert_eq!(edited(board, &edits), wanted);
        assert!(!warned);
    }

    #[test]
    fn a_board_with_broken_json_or_no_nodes_array_stays_untouched() {
        let rename = renaming(&["A.md", "B.canvas"], &["/v"], "A.md", "New.md");
        for board in [
            r#"{"nodes":[{"type":"file","file":"A.md"}],"edges":[}"#,
            r#"{"nodes":{"type":"file","file":"A.md"}}"#,
            r#"[{"type":"file","file":"A.md"}]"#,
        ] {
            let (edits, warned) = rename.board(board, Path::new("/v/B.canvas")).unwrap();
            assert!(edits.is_empty(), "{board}");
            assert!(!warned, "{board}");
        }
    }

    #[test]
    fn explicit_book_keeps_its_folders_when_the_note_moves() {
        let book = "---\nbook: sub/Flow/Notes\n---\n$a = b$\n";
        let renaming = renaming(&["sub/Flow/Notes.md", "R.md"], &["/v"], "R.md", "sub/R.md");
        let moved = after(&renaming, "R.md", book).unwrap();
        assert_eq!(moved, book);
        // A later note of the short name does not take the specific book path.
        let later = files(&["sub/Flow/Notes.md", "Flow/Notes.md", "R.md"], &["/v"]);
        let target = destinations(&moved)[0].target(&moved);
        let notes = later.notes.iter().map(|(_, full)| full);
        let found = named_by_line(&target, Path::new("/v/sub/R.md"), notes, |full| {
            full.as_path()
        });
        assert_eq!(found, Some(&PathBuf::from("/v/sub/Flow/Notes.md")));
    }

    #[test]
    fn explicit_book_leaves_unrelated_and_bare_books_alone() {
        let other = "---\nbook: Flow/Notes\n---\n$a = b$\n";
        let with_other = renaming(
            &["sub/Flow/Notes.md", "R.md", "Other.md"],
            &["/v"],
            "R.md",
            "sub/R.md",
        );
        assert_eq!(after(&with_other, "Other.md", other), Ok(other.to_string()));
        let bare = "---\nbook: Notes\n---\n$a = b$\n";
        let with_bare = renaming(&["sub/Flow/Notes.md", "R.md"], &["/v"], "R.md", "sub/R.md");
        assert_eq!(after(&with_bare, "R.md", bare), Ok(bare.to_string()));
    }

    #[test]
    fn explicit_book_rewrite_keeps_the_most_folders() {
        let book = "---\nbook: sub/in/Flow/Notes\n---\n$a = b$\n";
        let wanted = "---\nbook: sub/Flow/Notes\n---\n$a = b$\n";
        let renaming = renaming(
            &["sub/in/Flow/Notes.md", "sub/R.md"],
            &["/v"],
            "sub/in/Flow",
            "sub/Flow",
        );
        assert_eq!(
            after(&renaming, "sub/R.md", book),
            Ok(wanted.to_string()),
            "one root"
        );

        // The opened folder is narrower than the vault around the note, as in a folder opened
        // inside a vault. The vault path is more specific than the opened folder's path.
        let paths = &["sub/in/Flow/Notes.md", "sub/R.md"];
        let renaming = Renaming::new(
            files(paths, &["/v/sub"]),
            HashMap::new(),
            vec![Move {
                from: PathBuf::from("/v/sub/in/Flow"),
                to: PathBuf::from("/v/sub/Flow"),
            }],
            vec![PathBuf::from("/v/sub")],
            VAULT,
            disk(paths),
            RULES,
        );
        assert_eq!(
            after(&renaming, "sub/R.md", book),
            Ok(wanted.to_string()),
            "narrow root"
        );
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
