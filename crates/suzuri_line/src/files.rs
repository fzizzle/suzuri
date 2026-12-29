//! Files by their names. Nothing of what stands in them is read, and the names are those that the
//! project knows already. A diagram has a picture for each setting, and thousands of them are one
//! name here: files of a folder that differ only in their numbers.

use std::{cmp::Reverse, collections::BTreeMap, ffi::OsStr, path::Path, sync::Arc};

use collections::HashMap;

use crate::words::{is_empty, words_of};

const MOST_FILES: usize = 24;
/// Fewer that differ only in their numbers stand by themselves.
const LEAST_SERIES: usize = 10;
/// Sheets with numbers are as many different things, however many there are.
const SHEET: &str = "pdf";
/// Fewer letters are in the middle of too many words.
const LEAST_INSIDE: usize = 3;
/// Of a study file, which stands beside its note and is found only by somebody who types it.
const STUDY: &str = "study";

/// Cheap to clone.
#[derive(Clone, Default)]
pub struct Files {
    folders: Arc<[Folder]>,
}

struct Folder {
    path: Arc<Path>,
    /// From the folder that is open.
    shown: String,
    /// The words of each folder on the way here, that of the folder that is open first.
    steps: Vec<Vec<String>>,
    names: Vec<Name>,
}

/// One file, or a series whose names differ only in their numbers.
#[derive(Clone)]
struct Name {
    is_note: bool,
    /// In the order of their numbers.
    files: Vec<String>,
    /// Without the numbers, and without the ending.
    words: Vec<String>,
    /// `mp4` is two words, as it is where it is typed.
    ending: Vec<String>,
}

/// A file as the project has it.
pub struct Entry<'a> {
    /// The folder that is open.
    pub root: &'a Path,
    /// The way from there.
    pub folder: &'a str,
    pub name: &'a str,
    /// Whether the course has it, by what stands in it.
    pub is_note: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FoundFile {
    pub path: Arc<Path>,
    /// Of a note without the ending.
    pub name: String,
    pub folder: String,
    /// How many others have this name with other numbers.
    pub more: usize,
    pub is_note: bool,
    /// Whether what was typed is only in the middle of its words.
    pub is_inside: bool,
}

/// What was typed, read as a name: `kiln 12`, `heat/kiln.pdf`, `kiln:40`.
#[derive(Debug, Default)]
pub struct Named {
    /// The words of each folder that was typed. None without a slash.
    steps: Option<Vec<Vec<String>>>,
    words: Vec<String>,
    /// Without the zeros in front.
    numbers: Vec<String>,
    /// Whether the last number may go on.
    is_number_begun: bool,
    /// `pdf`, if it was typed with its dot.
    ending: Option<String>,
    pub place: Option<TypedPlace>,
}

/// `:40` or `:40:3`, counted from one as people do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TypedPlace {
    pub line: u32,
    pub letter: u32,
}

impl Named {
    pub fn new(typed: &str) -> Self {
        let (typed, place) = without_place(typed.trim());
        let mut steps = typed.split('/').collect::<Vec<_>>();
        let name = steps.pop().unwrap_or_default();
        let is_path = !steps.is_empty();
        let steps = steps
            .into_iter()
            .map(plain_words)
            .filter(|step| !step.is_empty())
            .collect();
        let (numbers, words) = telling_words(name)
            .into_iter()
            .partition::<Vec<_>, _>(|word| is_number(word));
        Self {
            steps: is_path.then_some(steps),
            words,
            numbers: numbers.iter().map(|number| bare(number).into()).collect(),
            is_number_begun: name.ends_with(|letter: char| letter.is_ascii_digit()),
            ending: name
                .rsplit_once('.')
                .map(|(_, ending)| ending.to_lowercase())
                .filter(|ending| !ending.is_empty()),
            place,
        }
    }

    pub fn is_path(&self) -> bool {
        self.steps.is_some()
    }

    fn is_nothing(&self) -> bool {
        self.words.is_empty()
            && self.numbers.is_empty()
            && self.steps.as_ref().is_none_or(|steps| steps.is_empty())
    }

    /// Whether a word of a name was asked for.
    pub fn lights_word(&self, word: &str) -> bool {
        if is_number(word) {
            return self.numbers.iter().any(|number| bare(word) == number);
        }
        self.words
            .iter()
            .any(|typed| word.starts_with(typed.as_str()))
    }

    /// Whether it is this kind of file that was asked for, and no page about it.
    pub fn is_name_of(&self, found: &FoundFile) -> bool {
        let ending = found.path.extension().and_then(OsStr::to_str);
        ending.is_some_and(|ending| self.ending.as_deref() == Some(&ending.to_lowercase()))
    }

    /// Whether the ending of the file was typed too.
    pub fn has_ending_of(&self, found: &FoundFile) -> bool {
        let ending = plain_words(stem_and_ending(&found.name).1);
        ending.iter().any(|word| self.words.contains(word))
    }

    /// Whether the folder is on the way that was typed.
    fn leads_through(&self, folder: &Folder) -> bool {
        let mut way = folder.steps.iter();
        self.steps.iter().flatten().all(|typed| {
            way.any(|step| {
                typed
                    .iter()
                    .all(|word| step.iter().any(|known| known.starts_with(word.as_str())))
            })
        })
    }

    /// Those of the files that answer. `is_inside` is for words that are only a part of another
    /// word: `plan` in `floorplan`. Tells too whether a number only begins as it was typed.
    fn files_of<'a>(
        &self,
        name: &'a Name,
        folder: &Folder,
        is_inside: bool,
    ) -> (Vec<&'a String>, bool) {
        let is_in_folder = |word: &str| {
            !self.is_path()
                && folder
                    .steps
                    .iter()
                    .flatten()
                    .any(|known| known.starts_with(word))
        };
        // In a folder that was typed everything answers.
        let mut has_own = self.is_path() && self.words.is_empty() && self.numbers.is_empty();
        for word in &self.words {
            let mut words = name.words.iter();
            let is_in_name = name.ending.contains(word)
                || if is_inside && word.len() >= LEAST_INSIDE {
                    words.any(|known| known.contains(word.as_str()))
                } else {
                    words.any(|known| known.starts_with(word.as_str()))
                };
            if !is_in_name && !is_in_folder(word) {
                return (Vec::new(), false);
            }
            has_own |= is_in_name;
        }
        let mut files = name.files.iter().collect::<Vec<_>>();
        let mut is_begun = false;
        for (index, number) in self.numbers.iter().enumerate() {
            let with = |has: &dyn Fn(&str) -> bool| {
                let files = files.iter().copied();
                files
                    .filter(|file| numbers_of(file).any(has))
                    .collect::<Vec<_>>()
            };
            let mut fitting = with(&|known| known == number);
            if fitting.is_empty() && self.is_number_begun && index + 1 == self.numbers.len() {
                fitting = with(&|known| known.starts_with(number.as_str()));
                is_begun = !fitting.is_empty();
            }
            if !fitting.is_empty() {
                files = fitting;
                has_own = true;
            } else if !name.ending.contains(number) && !is_in_folder(number) {
                return (Vec::new(), false);
            }
        }
        if !has_own {
            files.clear();
        }
        (files, is_begun)
    }
}

/// The words of a name without those that say nothing, unless there are no others.
fn telling_words(text: &str) -> Vec<String> {
    let words = plain_words(text);
    if words.iter().all(|word| is_empty(word)) {
        return words;
    }
    words.into_iter().filter(|word| !is_empty(word)).collect()
}

fn plain_words(text: &str) -> Vec<String> {
    words_of(text).into_iter().map(|(_, word)| word).collect()
}

fn is_number(word: &str) -> bool {
    word.bytes().all(|letter| letter.is_ascii_digit())
}

/// `007` is 7.
fn bare(number: &str) -> &str {
    match number.trim_start_matches('0') {
        "" => "0",
        bare => bare,
    }
}

/// The numbers in the name of a file, without its ending.
fn numbers_of(file: &str) -> impl Iterator<Item = &str> {
    stem_and_ending(file)
        .0
        .split(|letter: char| !letter.is_ascii_digit())
        .filter(|number| !number.is_empty())
        .map(bare)
}

fn stem_and_ending(file: &str) -> (&str, &str) {
    match file.rsplit_once('.') {
        Some((stem, ending)) if !stem.is_empty() => (stem, ending),
        _ => (file, ""),
    }
}

/// Takes `:40` or `:40:3` from the end. Something has to stand before it that may be a name.
fn without_place(typed: &str) -> (&str, Option<TypedPlace>) {
    let typed = typed.trim_end_matches(':');
    let number_after = |text: &str| {
        let (before, number) = text.rsplit_once(':')?;
        let number = number.parse::<u32>().ok().filter(|number| *number > 0)?;
        Some((before.len(), number))
    };
    let Some((end, last)) = number_after(typed) else {
        return (typed, None);
    };
    let (end, place) = match number_after(&typed[..end]) {
        Some((end, line)) => (end, TypedPlace { line, letter: last }),
        None => (
            end,
            TypedPlace {
                line: last,
                letter: 1,
            },
        ),
    };
    let name = &typed[..end];
    if name.contains(char::is_alphabetic) {
        (name, Some(place))
    } else {
        (typed, None)
    }
}

impl Files {
    pub fn new<'a>(entries: impl IntoIterator<Item = Entry<'a>>) -> Self {
        let mut folders = BTreeMap::<(&Path, &str), Vec<Entry>>::new();
        for entry in entries {
            folders
                .entry((entry.root, entry.folder))
                .or_default()
                .push(entry);
        }
        let folders = folders.into_iter();
        Self {
            folders: folders
                .map(|((root, folder), entries)| Folder::new(root, folder, entries))
                .collect(),
        }
    }

    pub fn get(&self, path: &Path) -> Option<FoundFile> {
        let name = path.file_name()?.to_str()?;
        let folder = path.parent()?;
        let mut folders = self.folders.iter();
        let folder = folders.find(|known| *known.path == *folder)?;
        let mut names = folder.names.iter();
        let known = names.find(|known| known.files.iter().any(|file| file == name))?;
        Some(folder.found(known, name, 0))
    }

    /// Whether some word of a name begins like this.
    pub fn has_word_beginning(&self, start: &str) -> bool {
        let names = self.folders.iter().flat_map(|folder| &folder.names);
        names
            .flat_map(|name| &name.words)
            .any(|word| word.starts_with(start))
    }

    /// What has the name that was typed: the notes, but for those that `skips` names, and then the
    /// others. Among these `recent`, which were open lately, come first.
    pub fn find(
        &self,
        named: &Named,
        skips: impl Fn(&Path) -> bool,
        recent: &[Arc<Path>],
    ) -> Vec<FoundFile> {
        if named.is_nothing() {
            return Vec::new();
        }
        let recent = recent
            .iter()
            .filter_map(|path| Some((path.parent()?.as_os_str(), path.file_name()?)))
            .collect::<Vec<_>>();
        let ways = self.folders.iter();
        let folders = ways
            .filter(|folder| named.leads_through(folder))
            .collect::<Vec<_>>();
        for is_inside in [false, true] {
            let mut found = Vec::new();
            for folder in &folders {
                folder.find(named, &skips, is_inside, &recent, &mut found);
            }
            if found.is_empty() {
                continue;
            }
            // Equals stay in the order of the folders.
            found.sort_by_key(|(order, _)| *order);
            found.truncate(MOST_FILES);
            return found.into_iter().map(|(_, found)| found).collect();
        }
        Vec::new()
    }
}

/// Notes, the number that was typed before others that begin like it, what was open lately, one file
/// before many of a kind, and what has fewer words that were not typed.
type Order = (Reverse<bool>, bool, usize, bool, usize);

impl Folder {
    fn new(root: &Path, folder: &str, entries: Vec<Entry>) -> Self {
        let mut names = Vec::<Name>::new();
        let mut kinds = HashMap::<(bool, String), usize>::default();
        for entry in entries {
            let (stem, ending) = stem_and_ending(entry.name);
            let kind = (entry.is_note, without_numbers(entry.name));
            let known = kinds.get(&kind).and_then(|place| names.get_mut(*place));
            if let Some(known) = known {
                known.files.push(entry.name.to_string());
                continue;
            }
            kinds.insert(kind, names.len());
            names.push(Name {
                is_note: entry.is_note,
                files: vec![entry.name.to_string()],
                words: plain_words(stem)
                    .into_iter()
                    .filter(|word| !is_number(word))
                    .collect(),
                ending: plain_words(ending),
            });
        }
        let names = names.into_iter().flat_map(|mut name| {
            if name.files.len() > 1 {
                name.files.sort_by_cached_key(|file| {
                    let numbers = numbers_of(file);
                    numbers
                        .map(|number| (number.len(), number.to_string()))
                        .collect::<Vec<_>>()
                });
            }
            if name.is_series() {
                return vec![name];
            }
            let files = std::mem::take(&mut name.files);
            let by_itself = |file| Name {
                files: vec![file],
                ..name.clone()
            };
            files.into_iter().map(by_itself).collect()
        });
        let steps = root.file_name().and_then(OsStr::to_str).into_iter();
        let steps = steps.chain(folder.split('/').filter(|step| !step.is_empty()));
        Self {
            path: if folder.is_empty() {
                root.into()
            } else {
                root.join(folder).into()
            },
            shown: folder.to_string(),
            steps: steps.map(plain_words).collect(),
            names: names.collect(),
        }
    }

    fn find(
        &self,
        named: &Named,
        skips: &impl Fn(&Path) -> bool,
        is_inside: bool,
        recent: &[(&OsStr, &OsStr)],
        found: &mut Vec<(Order, FoundFile)>,
    ) {
        let recent = recent
            .iter()
            .enumerate()
            .filter(|(_, (folder, _))| *folder == self.path.as_os_str())
            .map(|(place, (_, file))| (place, *file))
            .collect::<Vec<_>>();
        for name in &self.names {
            let is_study = matches!(&name.ending[..], [ending] if ending == STUDY);
            if is_study && named.ending.as_deref() != Some(STUDY) {
                continue;
            }
            let (mut files, is_begun) = named.files_of(name, self, is_inside);
            files.retain(|file| !name.is_note || !skips(&self.path.join(file)));
            let others = name.words.len().saturating_sub(named.words.len());
            let mut add = |place, file: &str, more| {
                let order = (Reverse(name.is_note), is_begun, place, more > 0, others);
                let file = FoundFile {
                    is_inside,
                    ..self.found(name, file, more)
                };
                found.push((order, file));
            };
            if files.len() >= LEAST_SERIES {
                let last = recent.iter().find_map(|(place, recent)| {
                    let mut files = files.iter();
                    Some((*place, *files.find(|file| file.as_str() == *recent)?))
                });
                let first = files.first().map(|first| (usize::MAX, *first));
                if let Some((place, file)) = last.or(first) {
                    add(place, file, files.len() - 1);
                }
                continue;
            }
            for file in files {
                let mut recent = recent.iter();
                let last = recent.find(|(_, recent)| file.as_str() == *recent);
                add(last.map_or(usize::MAX, |(place, _)| *place), file, 0);
            }
        }
    }

    fn found(&self, name: &Name, file: &str, more: usize) -> FoundFile {
        let shown = if name.is_note {
            stem_and_ending(file).0
        } else {
            file
        };
        FoundFile {
            path: self.path.join(file).into(),
            name: shown.to_string(),
            folder: self.shown.clone(),
            more,
            is_note: name.is_note,
            is_inside: false,
        }
    }
}

impl Name {
    fn is_series(&self) -> bool {
        let is_sheet = matches!(&self.ending[..], [ending] if ending == SHEET);
        !self.is_note && !is_sheet && self.files.len() >= LEAST_SERIES
    }
}

/// The same for all names that differ only in their numbers. The ending has none that counts:
/// `mp3` and `mp4` are two kinds.
fn without_numbers(name: &str) -> String {
    let (stem, ending) = stem_and_ending(name);
    let mut kind = String::with_capacity(name.len());
    let mut was_digit = false;
    for letter in stem.chars() {
        let is_digit = letter.is_ascii_digit();
        if !is_digit {
            kind.push(letter);
        } else if !was_digit {
            // It stands in no name.
            kind.push('/');
        }
        was_digit = is_digit;
    }
    kind.push('.');
    kind.push_str(ending);
    kind
}

#[cfg(test)]
#[path = "files_tests.rs"]
mod tests;
