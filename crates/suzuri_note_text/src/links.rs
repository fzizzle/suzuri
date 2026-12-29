//! The links of a note: where their addresses stand, and which file each of them leads to.

use std::{
    borrow::Cow,
    collections::HashMap,
    ops::Range,
    path::{Component, Path, PathBuf},
};

use pulldown_cmark::{Event, LinkType, Options, Parser, Tag, TagEnd};
use unicode_normalization::UnicodeNormalization as _;

use crate::{PropertyBlock, is_note_ending, property_block};

/// The address of one link, as the note writes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Destination {
    /// Its bytes in the note, without `#…`, `|…`, brackets, quotes or a title.
    pub range: Range<usize>,
    pub written: Written,
    /// The bytes of the link that holds it. For `[words][label]` they are those, and `range` is
    /// in the definition of the label.
    pub link: Range<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Written {
    /// `[[name]]`.
    Wiki,
    /// `![[name]]`.
    Embed,
    /// `[words](path)` or `[label]: path`, where `%20` stands for a space.
    Address,
    /// `sheet:` or `book:` among the properties, which the Line follows.
    Property,
}

impl Destination {
    /// The name or path of the file that is meant.
    pub fn target(&self, note: &str) -> String {
        let written = &note[self.range.clone()];
        if self.written != Written::Address {
            return written.to_string();
        }
        let mut plain = String::with_capacity(written.len());
        let mut characters = written.chars().peekable();
        while let Some(character) = characters.next() {
            let escapes = character == '\\'
                && characters
                    .peek()
                    .is_some_and(|next| next.is_ascii_punctuation());
            if !escapes {
                plain.push(character);
            }
        }
        match urlencoding::decode(&plain) {
            Ok(decoded) => decoded.into_owned(),
            Err(_) => plain,
        }
    }

    /// Whether it is nothing but a `#` part, or an address of the web.
    fn names_no_file(&self, note: &str) -> bool {
        let written = &note[self.range.clone()];
        written.is_empty() || self.written == Written::Address && has_scheme(written)
    }
}

/// What stands where a link is.
#[derive(Debug, PartialEq)]
pub enum LinkAt {
    /// A file, by the name or path that the link gives it.
    File(String, Written),
    /// A heading or a block of a note, or an address that is no file.
    Part,
}

/// What the innermost link that holds the byte `offset` leads to. `None` where no link stands.
pub fn link_at(note: &str, offset: usize) -> Option<LinkAt> {
    let found = every_link(note)
        .into_iter()
        .filter(|destination| destination.link.contains(&offset))
        .min_by_key(|destination| destination.link.len())?;
    // On the `#` part itself, and not on the words that `|` or `[…]` show for the link.
    let on_part = found.link.contains(&found.range.end)
        && note
            .get(found.range.end..offset)
            .and_then(|since| since.rsplit_once('#'))
            .is_some_and(|(_, part)| !part.contains('|'));
    if on_part || found.names_no_file(note) {
        return Some(LinkAt::Part);
    }
    Some(LinkAt::File(found.target(note), found.written))
}

/// Every link of a note that can lead to a file, in the order in which they stand. Code and math
/// hold none. Links in comments count, as the Line follows them.
pub fn destinations(note: &str) -> Vec<Destination> {
    let mut found = every_link(note);
    found.retain(|destination| !destination.names_no_file(note));
    found.sort_by_key(|destination| destination.range.start);
    // One definition can serve many links.
    found.dedup_by_key(|destination| destination.range.clone());
    found
}

fn every_link(note: &str) -> Vec<Destination> {
    let mut found = Vec::new();
    let body = match property_block(note) {
        Some(block) => {
            followed_properties(note, &block, &mut found);
            block.range.end
        }
        None => 0,
    };
    in_markdown(&note[body..], body, &mut found);
    found
}

fn followed_properties(note: &str, block: &PropertyBlock, found: &mut Vec<Destination>) {
    for name in ["sheet", "book"] {
        let mut at = block.body.start;
        for line in note[block.body.clone()].split_inclusive(['\n', '\r']) {
            let property = line
                .split_once(':')
                .filter(|(key, _)| key.trim().eq_ignore_ascii_case(name));
            if let Some((key, value)) = property {
                let inner = value.trim_start_matches([' ', '\t', '"', '\'', '[']);
                let skipped = value.len() - inner.len();
                let quote = value.trim_start().chars().next();
                let end = inner
                    .find(|character| {
                        matches!(character, '#' | '|' | ']' | '\r' | '\n')
                            || matches!(character, '"' | '\'') && quote == Some(character)
                    })
                    .unwrap_or(inner.len());
                let target = inner[..end].trim_end();
                if !target.is_empty() {
                    let start = at + key.len() + 1 + skipped;
                    found.push(Destination {
                        range: start..start + target.len(),
                        written: Written::Property,
                        link: start..start + target.len(),
                    });
                    break;
                }
            }
            at += line.len();
        }
    }
}

/// The Markdown with every `$` blanked that opens no formula, by [`loose_dollars`], so that a link
/// between two prices is not taken for math. The closing sign may then open the next formula.
fn without_prices(text: &str, options: Options) -> Cow<'_, str> {
    let mut plain = Cow::Borrowed(text);
    loop {
        let prices = Parser::new_ext(&plain, options)
            .into_offset_iter()
            .filter_map(|(event, range)| match event {
                Event::InlineMath(source) if loose_dollars(&plain, &source, range.end) => {
                    Some(range.start)
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        if prices.is_empty() {
            return plain;
        }
        for price in prices {
            // A sign that means nothing in Markdown.
            plain.to_mut().replace_range(price..price + 1, "%");
        }
    }
}

/// Pandoc's rule for single-`$` math: a closing `$` followed by a digit is a price, not a
/// delimiter, so "$0.20 / $0.80 ≈ **$1.00**" stays prose even though `$0.80 ≈ **$` has no space
/// inside either delimiter.
pub fn loose_dollars(text: &str, source: &str, end: usize) -> bool {
    source.starts_with(char::is_whitespace)
        || source.ends_with(char::is_whitespace)
        || text
            .get(end..)
            .and_then(|rest| rest.chars().next())
            .is_some_and(|character| character.is_ascii_digit())
}

/// Whether an address starts with something like `https:`, and so names no file.
pub fn has_scheme(address: &str) -> bool {
    address.split_once(':').is_some_and(|(scheme, _)| {
        !scheme.is_empty()
            && scheme
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || "+-.".contains(character))
    })
}

/// Whether `![[name]]` shows a file of this ending as a picture.
pub fn is_picture_ending(ending: &str) -> bool {
    matches!(
        ending.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp"
    )
}

/// Whether `![[name]]` shows a file of this ending as a page with sliders.
pub fn is_page_ending(ending: &str) -> bool {
    ending.eq_ignore_ascii_case("html") || ending.eq_ignore_ascii_case("htm")
}

/// The links of Markdown that stands at the byte `at` of its note.
fn in_markdown(text: &str, at: usize, found: &mut Vec<Destination>) {
    let options = Options::ENABLE_WIKILINKS
        | Options::ENABLE_TABLES
        | Options::ENABLE_MATH
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS;
    let plain = without_prices(text, options);
    let mut events = Parser::new_ext(&plain, options).into_offset_iter();
    for (_, definition) in events.reference_definitions().iter() {
        defined(
            text,
            definition.span.clone(),
            at,
            definition.span.clone(),
            found,
        );
    }
    // The links and pictures that are open: whether the address follows the words, and where the
    // words end.
    let mut open: Vec<(bool, usize)> = Vec::new();
    while let Some((event, range)) = events.next() {
        match event {
            Event::Start(Tag::Link { link_type, id, .. } | Tag::Image { link_type, id, .. }) => {
                if matches!(
                    link_type,
                    LinkType::Reference | LinkType::Collapsed | LinkType::Shortcut
                ) && let Some(definition) = events.reference_definitions().get(&id)
                {
                    defined(text, definition.span.clone(), at, range.clone(), found);
                }
                if matches!(link_type, LinkType::WikiLink { .. }) {
                    wiki(text, range.clone(), at, found);
                }
                let marks = if text[range.clone()].starts_with('!') {
                    2
                } else {
                    1
                };
                open.push((link_type == LinkType::Inline, range.start + marks));
                continue;
            }
            Event::End(TagEnd::Link | TagEnd::Image) => {
                if let Some((true, words_end)) = open.pop()
                    && let Some(close) = text[words_end..range.end].find("](")
                {
                    let written = words_end + close + 2..range.end;
                    address(text, written, at, range.clone(), found);
                }
            }
            Event::Start(Tag::HtmlBlock) | Event::InlineHtml(_) => {
                in_comments(text, range.clone(), at, found);
            }
            _ => {}
        }
        if let Some((_, words_end)) = open.last_mut() {
            *words_end = (*words_end).max(range.end);
        }
    }
}

fn in_comments(text: &str, html: Range<usize>, at: usize, found: &mut Vec<Destination>) {
    let mut from = html.start;
    while let Some(open) = text[from..html.end].find("<!--") {
        let start = from + open + "<!--".len();
        let end = text[start..html.end]
            .find("-->")
            .map_or(html.end, |close| start + close);
        let mut line_start = start;
        // Line by line, as an indented line of a comment is no code.
        for line in text[start..end].split_inclusive('\n') {
            let words = line.trim_start();
            in_markdown(words, at + line_start + line.len() - words.len(), found);
            line_start += line.len();
        }
        from = end;
    }
}

fn wiki(text: &str, link: Range<usize>, at: usize, found: &mut Vec<Destination>) {
    let embedded = text[link.clone()].starts_with('!');
    let inner = link.start + if embedded { 3 } else { 2 };
    let rest = &text[inner..link.end];
    let rest = rest.strip_suffix("]]").unwrap_or(rest);
    let mut end = rest.find(['|', '#']).unwrap_or(rest.len());
    // What follows a `?` is what the note asks of a page with sliders.
    if let Some((path, _)) = rest[..end].split_once('?')
        && Path::new(path.trim_end())
            .extension()
            .and_then(|ending| ending.to_str())
            .is_some_and(is_page_ending)
    {
        end = path.len();
    }
    // In a table the bar is written `\|`.
    let name = rest[..end].trim_end_matches('\\');
    let start = inner + name.len() - name.trim_start().len();
    let name = name.trim();
    found.push(Destination {
        range: at + start..at + start + name.len(),
        written: if embedded {
            Written::Embed
        } else {
            Written::Wiki
        },
        link: at + link.start..at + link.end,
    });
}

/// The address in the definition of a label that stands at `span`, for the link at `link`.
fn defined(
    text: &str,
    span: Range<usize>,
    at: usize,
    link: Range<usize>,
    found: &mut Vec<Destination>,
) {
    if let Some(label_end) = text[span.clone()].find("]:") {
        address(text, span.start + label_end + 2..span.end, at, link, found);
    }
}

/// The path that begins an address, as in `(<my note.md#part> "title")`.
fn address(
    text: &str,
    within: Range<usize>,
    at: usize,
    link: Range<usize>,
    found: &mut Vec<Destination>,
) {
    let rest = &text[within.clone()];
    let mut start = within.end - rest.trim_start().len();
    let angled = text[start..within.end].starts_with('<');
    if angled {
        start += 1;
    }
    let mut depth = 0;
    let mut end = within.end;
    let mut characters = text[start..within.end].char_indices();
    while let Some((index, character)) = characters.next() {
        let is_end = match character {
            '\\' => {
                characters.next();
                false
            }
            '>' => angled,
            '\n' | '\r' => true,
            '(' => {
                depth += 1;
                false
            }
            ')' if !angled => {
                depth -= 1;
                depth < 0
            }
            character => !angled && character.is_whitespace(),
        };
        if is_end {
            end = start + index;
            break;
        }
    }
    if let Some(fragment) = text[start..end].find('#') {
        end = start + fragment;
    }
    found.push(Destination {
        range: at + start..at + end,
        written: Written::Address,
        link: at + link.start..at + link.end,
    });
}

/// A wikilink's note name, prepared for matching against the project's
/// notes. The note graph resolves links through this too, so the note a
/// link opens and the note the graph draws it to are always the same one.
pub struct WikilinkTarget {
    path: String,
    stem: String,
}

impl WikilinkTarget {
    /// `target` is what precedes any `#heading` or `|alias`.
    pub fn new(target: &str) -> Option<Self> {
        let path = Self::key(target.trim());
        Some(Self {
            stem: Path::new(&path).file_stem()?.to_str()?.to_string(),
            path,
        })
    }

    /// A link or the path of a note, in small letters and without `.md`, to be compared.
    pub fn key(path: &str) -> String {
        path.to_lowercase().trim_end_matches(".md").to_string()
    }

    /// The lowercase path a note must have, without `.md`, to match in full.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The lowercase file stem a note must have to match by name.
    pub fn stem(&self) -> &str {
        &self.stem
    }

    /// How well the note at `relative_path` (a note's path in its
    /// worktree, with `/` separators) answers to this target; lower is
    /// better and `None` is no match. Among equal ranks the note fewest
    /// folders deep wins, then the first one found.
    pub fn rank(
        &self,
        relative_path: &str,
        stem: Option<&str>,
        beside: impl FnOnce() -> bool,
    ) -> Option<u32> {
        if Self::key(relative_path) == self.path {
            Some(0)
        } else if stem.map(str::to_lowercase).as_deref() == Some(self.stem.as_str()) {
            Some(if beside() { 1 } else { 2 })
        } else {
            None
        }
    }

    /// Whether this target can lead to the note at this path from the root of the disk.
    pub fn can_lead_to(&self, absolute: &Path) -> bool {
        let path = absolute.to_string_lossy();
        let stem = absolute.file_stem().and_then(|stem| stem.to_str());
        self.rank(&path, stem, || false).is_some()
            || Path::new(&Self::key(&path)).ends_with(&self.path)
    }

    /// The note that answers best, of `notes` with the path of each in its folder, `/` between.
    pub fn best<P: AsRef<str>, T>(
        &self,
        notes: impl IntoIterator<Item = (P, T)>,
        beside: impl Fn(&T) -> bool,
    ) -> Option<T> {
        let mut best: Option<(u32, usize, T)> = None;
        for (path, note) in notes {
            let path = path.as_ref();
            let stem = Path::new(path).file_stem().and_then(|stem| stem.to_str());
            let Some(rank) = self.rank(path, stem, || beside(&note)) else {
                continue;
            };
            let depth = path.split('/').count();
            if best
                .as_ref()
                .is_none_or(|(best_rank, best_depth, _)| (rank, depth) < (*best_rank, *best_depth))
            {
                best = Some((rank, depth, note));
            }
        }
        best.map(|(.., note)| note)
    }
}

/// Whether a search by name passes over the folder of this name.
pub fn is_hidden_folder(name: &str) -> bool {
    name.starts_with('.')
}

/// The notes of [`Files`] by the names a link can call them, for work that asks about very many
/// links. A lookup among [`NoteNames::answering`] finds what a lookup among all notes finds.
#[derive(Default)]
pub struct NoteNames(HashMap<String, Vec<usize>>);

impl NoteNames {
    pub fn new(notes: &[(String, PathBuf)]) -> Self {
        let mut names = Self::default();
        for (index, (_, path)) in notes.iter().enumerate() {
            let part = |part: Option<&std::ffi::OsStr>| part?.to_str().map(str::to_lowercase);
            let file = part(path.file_name());
            let short = file.as_deref().map(WikilinkTarget::key);
            for name in [part(path.file_stem()), short, file].into_iter().flatten() {
                let named = names.0.entry(name).or_default();
                if named.last() != Some(&index) {
                    named.push(index);
                }
            }
        }
        names
    }

    /// Where in the list every note stands that `target` could mean, in the order of the list.
    pub fn answering(&self, target: &str) -> Vec<usize> {
        let target = target.trim().to_lowercase();
        let file = Path::new(&target)
            .file_name()
            .and_then(|name| name.to_str());
        let short = WikilinkTarget::new(&target).map(|target| target.stem);
        let key = file.map(WikilinkTarget::key);
        let names = [file, short.as_deref(), key.as_deref()];
        let mut found = names
            .into_iter()
            .flatten()
            .filter_map(|name| self.0.get(name))
            .flatten()
            .copied()
            .collect::<Vec<_>>();
        found.sort_unstable();
        found.dedup();
        found
    }
}

/// The files that links can lead to.
#[derive(Default)]
pub struct Files {
    /// The notes of the open folders, in their order: the path in the folder, `/` between, and the
    /// full path.
    pub notes: Vec<(String, PathBuf)>,
    /// The files under the folder in which a name is looked up, by the [`name_key`] of each.
    pub named: HashMap<String, Vec<PathBuf>>,
}

impl Files {
    /// The file that a link means to the page: the note that a click opens, or the file that a
    /// click opens or an embed shows.
    pub fn follow(
        &self,
        target: &str,
        written: Written,
        folder: Option<&Path>,
        there: &dyn Fn(&Path) -> Option<PathBuf>,
    ) -> Option<PathBuf> {
        self.follow_among(&self.notes, target, written, folder, there)
    }

    /// [`Self::follow`] with only `notes` to choose from among the notes.
    pub fn follow_among<'a>(
        &self,
        notes: impl IntoIterator<Item = &'a (String, PathBuf)>,
        target: &str,
        written: Written,
        folder: Option<&Path>,
        there: &dyn Fn(&Path) -> Option<PathBuf>,
    ) -> Option<PathBuf> {
        if is_looked_up_as_a_file(target, written) {
            self.file(target.trim(), folder, there)
        } else {
            self.note_among(notes, target, folder, there)
        }
    }

    /// Where a click on `[[name]]` leads from a note in `folder`. `there` says which file, if any,
    /// is at a path.
    pub fn note(
        &self,
        name: &str,
        folder: Option<&Path>,
        there: &dyn Fn(&Path) -> Option<PathBuf>,
    ) -> Option<PathBuf> {
        self.note_among(&self.notes, name, folder, there)
    }

    fn note_among<'a>(
        &self,
        notes: impl IntoIterator<Item = &'a (String, PathBuf)>,
        name: &str,
        folder: Option<&Path>,
        there: &dyn Fn(&Path) -> Option<PathBuf>,
    ) -> Option<PathBuf> {
        let name = name.trim();
        let notes = notes.into_iter().map(|(path, full)| (path, full));
        let beside = |full: &&PathBuf| folder.is_some() && full.parent() == folder;
        if let Some(found) = WikilinkTarget::new(name).and_then(|name| name.best(notes, beside)) {
            return Some(found.clone());
        }
        note_names(name)
            .iter()
            .find_map(|name| self.file(name, folder, there))
    }

    /// Where the path of a link or a figure leads: as an absolute path, from the note's folder, or
    /// by its name.
    pub fn file(
        &self,
        target: &str,
        folder: Option<&Path>,
        there: &dyn Fn(&Path) -> Option<PathBuf>,
    ) -> Option<PathBuf> {
        let path = Path::new(target);
        let name = name_key(&path.file_name()?.to_string_lossy());
        file_directly(path, folder, there).or_else(|| {
            if path.is_absolute() {
                return None;
            }
            there(best_match(self.named.get(&name)?, target, folder)?)
        })
    }
}

/// Whether a click looks the target of a link up as a file, and not among the notes first.
pub(crate) fn is_looked_up_as_a_file(target: &str, written: Written) -> bool {
    let ending = Path::new(target.trim())
        .extension()
        .and_then(|ending| ending.to_str())
        .unwrap_or_default();
    let is_pdf = ending.eq_ignore_ascii_case("pdf");
    match written {
        Written::Wiki => is_pdf,
        Written::Embed => is_pdf || is_picture_ending(ending) || is_page_ending(ending),
        Written::Address | Written::Property => true,
    }
}

/// Where a path leads without a search by name: as an absolute path, or from the note's folder.
pub fn file_directly(
    path: &Path,
    folder: Option<&Path>,
    there: &dyn Fn(&Path) -> Option<PathBuf>,
) -> Option<PathBuf> {
    if path.is_absolute() {
        there(path)
    } else {
        there(&folder?.join(path))
    }
}

/// The files that `[[target]]` can mean when no note of an open folder answers to it.
pub fn note_names(target: &str) -> Vec<String> {
    let target = target.trim();
    let has_ending = Path::new(target)
        .extension()
        .and_then(|ending| ending.to_str())
        .is_some_and(is_note_ending);
    if has_ending {
        vec![target.to_string()]
    } else {
        crate::NOTE_ENDINGS
            .iter()
            .map(|ending| format!("{target}.{ending}"))
            .collect()
    }
}

/// The note that the Line takes a link in the note at `here` to mean: the only one whose path ends
/// in it, or of several the only one beside.
pub fn named_by_line<T>(
    link: &str,
    here: &Path,
    notes: impl IntoIterator<Item = T>,
    path: impl Fn(&T) -> &Path,
) -> Option<T> {
    let key = link.trim().to_lowercase();
    let explicit = crate::is_markdown(Path::new(&key));
    let mut named = notes
        .into_iter()
        .filter(|note| {
            let path = if explicit {
                path(note).to_path_buf()
            } else {
                path(note).with_extension("")
            };
            let path = path.to_string_lossy().replace('\\', "/").to_lowercase();
            !key.is_empty() && (path == key || path.ends_with(&format!("/{key}")))
        })
        .collect::<Vec<_>>();
    if named.len() > 1 {
        named.retain(|note| path(note).parent() == here.parent());
    }
    let only = named.pop();
    only.filter(|_| named.is_empty())
}

/// Pure ranking over an index: exact path beside the note, then nearest to the
/// note's folder, then fewest components, then written as in the target, then
/// alphabetical.
pub fn best_match<'a>(
    candidates: &'a [PathBuf],
    target: &str,
    note_directory: Option<&Path>,
) -> Option<&'a Path> {
    let target = Path::new(target);
    let wanted = name_keys(target);
    if wanted.is_empty() {
        return None;
    }
    let as_written = target
        .components()
        .filter(|component| matches!(component, Component::Normal(_)))
        .collect::<PathBuf>();
    let beside = note_directory
        .map(|directory| name_keys(&util::paths::normalize_path(&directory.join(target))));
    candidates
        .iter()
        .map(PathBuf::as_path)
        .filter_map(|candidate| {
            let names = name_keys(candidate);
            names.ends_with(&wanted).then(|| {
                let is_beside = beside.as_ref() == Some(&names);
                let distance =
                    note_directory.map_or(0, |directory| folder_distance(candidate, directory));
                // Two files can differ in nothing but the spelling of an accent.
                let is_respelled = !candidate.ends_with(&as_written);
                (!is_beside, distance, names.len(), is_respelled, candidate)
            })
        })
        .min()
        .map(|(.., candidate)| candidate)
}

/// What two spellings of one name have in common. macOS writes an accent as a
/// character of its own after the letter, and notes hold the two as one.
pub fn name_key(name: &str) -> String {
    name.nfc().collect::<String>().to_lowercase()
}

/// The keys of the named parts of a path, leaving out its root and any `.` or
/// `..`.
fn name_keys(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|component| match component {
            Component::Normal(name) => Some(name_key(&name.to_string_lossy())),
            _ => None,
        })
        .collect()
}

/// How many folders lie on the way from `directory` to the folder of `file`.
fn folder_distance(file: &Path, directory: &Path) -> usize {
    let folder = file.parent().unwrap_or(file);
    let shared = folder
        .components()
        .zip(directory.components())
        .take_while(|(left, right)| left == right)
        .count();
    folder.components().count() + directory.components().count() - 2 * shared
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each note with what a change of every address would leave of it.
    #[test]
    fn only_the_address_of_a_link_is_one() {
        for (note, addresses_changed) in [
            (r#"[Old](<Old.md> "Old")"#, r#"[Old](<X> "Old")"#),
            (r#"[Old](Old.md "Old.md")"#, r#"[Old](X "Old.md")"#),
            (
                "[Old][ref] and [Old][ref]\n\n[ref]: Old.md 'Old'\n",
                "[Old][ref] and [Old][ref]\n\n[ref]: X 'Old'\n",
            ),
            (
                "| a | b |\n|---|---|\n| [[Old\\|shown]] | [c](Old.md) |\n",
                "| a | b |\n|---|---|\n| [[X\\|shown]] | [c](X) |\n",
            ),
            (
                "[[Old]] ![[pic.png|300]] [[ Old #Part|as *Old*]] [[#Part]] [[Old#^b1]]",
                "[[X]] ![[X|300]] [[ X #Part|as *Old*]] [[#Part]] [[X#^b1]]",
            ),
            (
                "[[a [b] c]] [[a [b] c|d]] ![[sliders.html?n=2]]",
                "[[X]] [[X|d]] ![[X?n=2]]",
            ),
            (
                "[a [b] `](c)` d](Old.md) [![pic](pic.png)](Old.md) [](Old.md)",
                "[a [b] `](c)` d](X) [![pic](X)](X) [](X)",
            ),
            (
                "[t](my%20note.md#a%20part) [t](a(1).md) [t](a\\).md) [t](\nOld.md\n)",
                "[t](X#a%20part) [t](X) [t](X) [t](\nX\n)",
            ),
            (
                "`[[Old]]` ``[t](Old.md)`` $[[Old]]$\n\n```\n[[Old]]\n```\n\n    [[Old]]\n\n> ```\n> [t](Old.md)\n> ```\n",
                "`[[Old]]` ``[t](Old.md)`` $[[Old]]$\n\n```\n[[Old]]\n```\n\n    [[Old]]\n\n> ```\n> [t](Old.md)\n> ```\n",
            ),
            (
                "[w](https://example.org/Old.md) [m](mailto:a@b.org) [h](#Old) <https://x.org>",
                "[w](https://example.org/Old.md) [m](mailto:a@b.org) [h](#Old) <https://x.org>",
            ),
            (
                "%% [[Old]] %% <!-- [[Old]] -->\n\n<!--\n    book: [[Old#Heat]]\n-->\n\n<b>[[Old]]</b>",
                "%% [[X]] %% <!-- [[X]] -->\n\n<!--\n    book: [[X#Heat]]\n-->\n\n<b>[[X]]</b>",
            ),
            (
                "---\nup: \"[[Old]]\"\ntitle: Old.md\nsheet: \"[[Old.pdf#page=2]]\"\nBook: Old\n---\n[[Old]]",
                "---\nup: \"[[Old]]\"\ntitle: Old.md\nsheet: \"[[X#page=2]]\"\nBook: X\n---\n[[X]]",
            ),
            (
                "---\r\nsheet: John's sheet.pdf\r\nbook: 'Old'\r\n---\r\n",
                "---\r\nsheet: X\r\nbook: 'X'\r\n---\r\n",
            ),
        ] {
            let mut changed = note.to_string();
            for destination in destinations(note).into_iter().rev() {
                changed.replace_range(destination.range, "X");
            }
            assert_eq!(changed, addresses_changed, "{note:?}");
        }
    }

    #[test]
    fn a_price_hides_no_link() {
        for (note, links) in [
            (
                "The room ($5 in [[Old]]) and ($10 in [[New]]).",
                &["Old", "New"][..],
            ),
            ("From $5 for [[Old]] to **$10**.", &["Old"]),
            ("| a |\n|---|\n| $5 ([[Old]])/$6 |\n", &["Old"]),
            ("cost $5 then $[[Old]]$", &[]),
            ("$[[Old]]$", &[]),
        ] {
            let found = destinations(note)
                .iter()
                .map(|destination| destination.target(note))
                .collect::<Vec<_>>();
            assert_eq!(found, links, "{note:?}");
        }
    }

    #[test]
    fn an_address_means_the_name_that_it_spells() {
        let note = "[[my%20note]] [t](<a b.md>) [t](my%20note.md) [t](a\\(1\\).md)";
        let targets = destinations(note)
            .iter()
            .map(|destination| destination.target(note))
            .collect::<Vec<_>>();
        assert_eq!(targets, ["my%20note", "a b.md", "my note.md", "a(1).md"]);
    }

    fn click<'a>(
        notes: impl Iterator<Item = &'a (String, PathBuf)>,
        target: &str,
        here: &Path,
    ) -> Option<&'a PathBuf> {
        let notes = notes.map(|(path, full)| (path, full));
        let beside = |full: &&PathBuf| full.parent() == here.parent();
        WikilinkTarget::new(target.trim()).and_then(|target| target.best(notes, beside))
    }

    fn line<'a>(
        notes: impl Iterator<Item = &'a (String, PathBuf)>,
        target: &str,
        here: &Path,
    ) -> Option<&'a (String, PathBuf)> {
        named_by_line(target, here, notes, |(_, full)| full.as_path())
    }

    #[test]
    fn the_notes_that_could_answer_hold_every_one_that_would() {
        let paths = [
            "Old.md",
            "sub/Old.md",
            "sub/old.qmd",
            "Old.b.md",
            "v1.2.md",
            "a/b.c.md",
            "Notes.MD",
            "a/b/Old.md",
        ];
        let notes = paths.map(|path| (path.to_string(), Path::new("/v").join(path)));
        let names = NoteNames::new(&notes);
        let here = Path::new("/v/sub/R.md");
        for target in [
            "Old", "old.md", "sub/Old", "b/Old", "Old.qmd", "Old.b", "v1.2", "v1.2.md", "b.c",
            "a/b.c.md", "Notes", "notes.md", "b/Old.md", " Old ", "Old/", "New", "",
        ] {
            let among = names.answering(target);
            let among = || among.iter().map(|index| &notes[*index]);
            let (some, all) = (
                click(among(), target, here),
                click(notes.iter(), target, here),
            );
            assert_eq!(some, all, "{target:?}");
            let (some, all) = (
                line(among(), target, here),
                line(notes.iter(), target, here),
            );
            assert_eq!(some, all, "{target:?}");
        }
    }

    #[test]
    fn the_link_under_the_cursor() {
        let file = |name: &str, written| Some(LinkAt::File(name.to_string(), written));
        let note = "[[Old#Part|shown]] ![[pic.png]] [t](my%20note.md#a) [w](https://x.org) [[#Own]]\n\n`[[code]]` plain\n\n![[sliders.html?n=2]] [by label][def]\n\n[def]: Defined.md\n\n%% <!-- [[In comment|comment]] --> %%\n";
        for (at, wanted) in [
            ("Old", file("Old", Written::Wiki)),
            ("shown", file("Old", Written::Wiki)),
            ("Part", Some(LinkAt::Part)),
            ("pic", file("pic.png", Written::Embed)),
            ("t](", file("my note.md", Written::Address)),
            ("note.md", file("my note.md", Written::Address)),
            ("a) [w", Some(LinkAt::Part)),
            ("x.org", Some(LinkAt::Part)),
            ("Own", Some(LinkAt::Part)),
            ("code", None),
            ("plain", None),
            ("sliders", file("sliders.html", Written::Embed)),
            ("by label", file("Defined.md", Written::Address)),
            ("[def]:", file("Defined.md", Written::Address)),
            ("comment", file("In comment", Written::Wiki)),
        ] {
            let offset = note.find(at).unwrap_or_default();
            assert_eq!(link_at(note, offset), wanted, "{at}");
        }
    }
}
